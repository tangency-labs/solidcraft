//! The hose coupling threads against the database: every row of `all/limits-hose.csv`, the NPSH rows of
//! `catalogue/threads.csv`, the handbook's table as `all/tables-all.csv` holds it (a cross-check), the kept cell by
//! name, the series and designations, and hostile input to every public function.

use super::common::{
    self, compare, failure, read_csv, Comparison, Covered, Table, HOSTILE_F64, HOSTILE_TEXT,
    HOSTILE_U64,
};
use crate::threads::hose::{
    self, oracle, Angle, Class, HoseSize, Series, Service, Thread, NIPPLE_MINOR_MAX_KEPT, TABLE_X2,
};
use crate::threads::pipe::{Size, Spelling};
use crate::threads::{Provenance, Side, ThreadFailure};

fn hs(text: &str) -> HoseSize {
    HoseSize::parse(text).unwrap()
}

/// Every record and every column of `all/limits-hose.csv`: the numbers exactly (inches and millimetres), the ids,
/// designation, class and side exactly, and the columns `hose_sizes` and `note` exactly as text (the first is the
/// handbook's column 1 and 3 by a rule, the second one fixed sentence).
#[test]
fn limits_file_every_row() {
    let table = read_csv("all/limits-hose.csv");
    let rows = oracle::limits_file_rows().unwrap();
    let covered = compare(
        &table,
        &rows,
        &Comparison {
            selects: &|_, _| true,
            key_columns: &["designation", "side"],
            not_compared: &[],
            in_order: true,
        },
    );
    assert_eq!(table.header.len(), 21);
    assert_eq!(
        covered,
        Covered {
            rows: 36,
            cells: 36 * 21
        }
    );
}

fn is_npsh(t: &Table, r: &[String]) -> bool {
    t.cell(r, "item") == oracle::CATALOGUE_ITEM
}

/// The catalogue's NPSH item is exactly the records of `source_family` `hose` (the NH threads are not in the
/// catalogue), all in the pipe group.
#[test]
fn catalogue_selection_is_the_hose_family() {
    let table = read_csv("catalogue/threads.csv");
    let mut n = 0;
    for r in &table.records {
        assert_eq!(
            table.cell(r, "source_family") == "hose",
            is_npsh(&table, r),
            "{}",
            table.cell(r, "designation")
        );
        if is_npsh(&table, r) {
            n += 1;
            assert_eq!(table.cell(r, "group"), oracle::CATALOGUE_GROUP);
        }
    }
    assert_eq!(n, 10);
}

/// The NPSH rows of `catalogue/threads.csv`, by nominal size.
#[test]
fn catalogue_npsh_rows() {
    let table = read_csv("catalogue/threads.csv");
    let rows = oracle::catalogue_rows().unwrap();
    let covered = compare(
        &table,
        &rows,
        &Comparison {
            selects: &is_npsh,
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
            rows: 10,
            cells: 10 * 23
        }
    );
}

/// The grades of the NPSH rows (not generated; pinned): A for the six sizes of the handbook's tables, B and C for
/// the four above 2 in that rest on publishers, exactly the threads without limits.
#[test]
fn catalogue_grades_follow_the_table() {
    let table = read_csv("catalogue/threads.csv");
    let mut seen = 0;
    for r in table.records.iter().filter(|r| is_npsh(&table, r)) {
        let t = Thread::from_designation(table.cell(r, "designation")).unwrap();
        let grade = table.cell(r, "grade");
        if t.classes().is_empty() {
            assert!(grade == "B" || grade == "C", "{t}");
            assert!(t.hose_size().in_sixteenths() > 32);
            assert_eq!(table.cell(r, "class_limits_in"), "");
        } else {
            assert_eq!(grade, "A", "{t}");
        }
        seen += 1;
    }
    assert_eq!(seen, 10);
}

fn parse_row(text: &str) -> Vec<(String, String)> {
    text.split(" | ")
        .map(|kv| {
            let (k, v) = kv.split_once(": ").unwrap();
            (k.to_string(), v.to_string())
        })
        .collect()
}

/// Cross-check: the handbook's tables X.2, X.3 and X.6 as `all/tables-all.csv` holds them (`hose /
/// hose_coupling_limits`, the reading of `h28_pipe.HOSE_COUPLING`), every one of the 17 rows and 18 columns from the
/// library: the inputs, the ten printed limits, the tolerance and the deviations in lead and half angle.
#[test]
fn the_handbooks_table_as_read() {
    let table = read_csv("all/tables-all.csv");
    let mut rows = 0;
    let mut cells = 0;
    let mut produced = TABLE_X2.iter();
    for r in table
        .records
        .iter()
        .filter(|r| table.cell(r, "table") == "hose_coupling_limits")
    {
        let row = produced.next().unwrap();
        let cols = parse_row(table.cell(r, "row"));
        let threads: Vec<(Thread, _)> = oracle::database_threads()
            .into_iter()
            .filter(|(_, x)| *x == row)
            .collect();
        let t = threads.first().unwrap().0;
        let n = t.limits(Class::Nipple).unwrap().limits;
        let c = t.limits(Class::Coupling).unwrap().limits;
        let tol = t.tolerances().unwrap();
        let names: Vec<String> = threads
            .iter()
            .map(|(t, _)| oracle::designation(*t))
            .collect();
        for (k, v) in &cols {
            let num = |x: f64| assert_eq!(v.parse::<f64>().unwrap(), x, "{t} {k}");
            match k.as_str() {
                "hose size and service" => assert_eq!(*v, oracle::hose_sizes_text(row)),
                "symbol" => assert_eq!(*v, t.series().name()),
                "threads per inch" => num(t.tpi()),
                "allowance" => num(tol.allowance),
                "pitch diameter tolerance" => num(tol.pitch_diameter),
                "deviation in lead" => num(tol.lead_deviation),
                "deviation in half angle" => {
                    let a = tol.half_angle_deviation;
                    assert_eq!(*v, format!("{} deg {} min", a.degrees, a.minutes), "{t}");
                }
                "nipple major max" => num(n.major_max.unwrap()),
                "nipple major min" => num(n.major_min.unwrap()),
                "nipple pitch max" => num(n.pitch_max.unwrap()),
                "nipple pitch min" => num(n.pitch_min.unwrap()),
                "nipple minor max" => num(n.minor_max.unwrap()),
                "coupling minor min" => num(c.minor_min.unwrap()),
                "coupling minor max" => num(c.minor_max.unwrap()),
                "coupling pitch min" => num(c.pitch_min.unwrap()),
                "coupling pitch max" => num(c.pitch_max.unwrap()),
                "coupling major min" => num(c.major_min.unwrap()),
                "threads of the list" => assert_eq!(*v, names.join("; ")),
                other => panic!("column {other} not checked"),
            }
            cells += 1;
        }
        rows += 1;
    }
    assert!(produced.next().is_none());
    assert_eq!((rows, cells), (17, 17 * 18));
}

/// The cell kept as printed, by name: 1 1/2-9NH nipple largest minor 1.8457 (the rule of the other rows gives
/// 1.8456), and the coupling's minor limits follow from it (1.8457 + 0.012 = 1.8577, + 0.0222 = 1.8799).
#[test]
fn the_kept_cell() {
    let t = Thread::from_designation("1 1/2-9NH").unwrap();
    let (_, _, kept) = NIPPLE_MINOR_MAX_KEPT;
    let n = t.limits(Class::Nipple).unwrap();
    assert_eq!(n.limits.minor_max, Some(1.8457));
    assert_eq!(kept.construction, 1.8456);
    assert_eq!(n.kept_as_printed, Some(kept));
    let c = t.limits(Class::Coupling).unwrap();
    assert_eq!(
        (c.limits.minor_min, c.limits.minor_max),
        (Some(1.8577), Some(1.8799))
    );
    assert_eq!(c.kept_as_printed, Some(kept));
    assert_eq!(t.basic().unwrap().minor, 1.8457);
    // No other thread keeps a cell.
    let others = hose::all_threads()
        .into_iter()
        .filter(|x| *x != t && !x.classes().is_empty());
    for x in others {
        assert_eq!(
            x.limits(Class::Nipple).unwrap().kept_as_printed,
            None,
            "{x}"
        );
    }
    // The free construction gives the rule's value for the same inputs.
    let free = hose::limits(1.99, 9.0, 0.012, Class::Nipple).unwrap();
    assert_eq!(free.limits.minor_max, Some(1.8456));
    assert_eq!(free.provenance, Provenance::HandbookConstruction);
    assert_eq!(n.provenance, Provenance::HandbookTable);
}

/// The NPSH rows hang on the NPT E1: 1 in, E1 = 1.23863 (table VII.2, five places) gives 1.2386, D = 1.2386 +
/// 0.05648 = 1.2951 (the collection had another figure and `apply_primary.py` corrected it to E1).
#[test]
fn npsh_takes_the_npt_e1() {
    let t = Thread::from_designation("1-11 1/2NPSH").unwrap();
    let b = t.basic().unwrap();
    assert_eq!(
        (b.pitch_diameter, b.major, b.minor),
        (1.2386, 1.2951, 1.1821)
    );
    assert_eq!(b.allowance, Some(0.01));
    assert_eq!(b.coupling_basic, Some((1.1921, 1.2486, 1.3051)));
    // Above 2 in: basic diameters by the same rule, no allowance, no limits.
    let big = Thread::from_designation("4-8NPSH").unwrap();
    let b = big.basic().unwrap();
    assert_eq!((b.pitch_diameter, b.major), (4.3871, 4.4683));
    assert_eq!((b.allowance, b.coupling_basic), (None, None));
    assert!(matches!(
        failure(&big.limits(Class::Nipple)),
        Some(ThreadFailure::NotFound { .. })
    ));
    assert!(big.classes().is_empty());
    // An allowance of one's own gives limits by the construction.
    let l = hose::npsh_limits(Size::parse("4").unwrap(), 0.015, Class::Coupling).unwrap();
    assert_eq!(l.limits.pitch_min, Some(4.4021));
    assert_eq!(l.pitch_tolerance, 0.0111);
    assert!(matches!(
        failure(&hose::npsh_limits(
            Size::parse("1/8").unwrap(),
            0.01,
            Class::Nipple
        )),
        Some(ThreadFailure::NotFound { .. })
    ));
}

/// The series and their threads: NPSH has the ten NPT sizes 1/2 to 4 in, NH the 13 hose sizes of its 10 rows
/// (the garden hose thread three, the booster thread two), NH(SPL) one.
#[test]
fn series_and_designations() {
    let npsh: Vec<String> = Series::Npsh
        .threads()
        .iter()
        .map(|t| t.designation())
        .collect();
    assert_eq!(npsh.len(), 10);
    assert_eq!(npsh.first().unwrap(), "1/2-14NPSH");
    assert_eq!(npsh.get(3).unwrap(), "1 1/4-11 1/2NPSH");
    assert_eq!(npsh.last().unwrap(), "4-8NPSH");
    assert_eq!(Series::Nh.threads().len(), 13);
    assert_eq!(Series::NhSpecial.threads().len(), 1);
    assert_eq!(hose::all_threads().len(), 24);
    for t in hose::all_threads() {
        assert_eq!(Thread::from_designation(&t.designation()), Ok(t));
        assert_eq!(
            Thread::from_designation(&oracle::designation(t)),
            Ok(t),
            "{}",
            oracle::designation(t)
        );
        assert_eq!(hose::find(t.hose_size().inches(), t.tpi()), Ok(t));
        assert_eq!(t.to_string(), t.designation());
    }
    for s in Series::ALL {
        assert_eq!(Series::from_name(s.name()), Some(s));
        assert_eq!(s.to_string(), s.name());
    }
    for c in Class::ALL {
        assert_eq!(Class::from_name(c.name()), Some(c));
    }
    assert_eq!(Class::Nipple.side(), Side::External);
    assert_eq!(Class::Coupling.side(), Side::Internal);
    // The hose size, not a diameter: three threads for 3/4 in hose.
    let three: Vec<Thread> = hose::all_threads()
        .into_iter()
        .filter(|t| t.hose_size() == hs("3/4"))
        .collect();
    assert_eq!(three.len(), 3);
    assert_eq!(
        hose::find(0.75, 11.5).unwrap().service(),
        Service::GardenHose
    );
    assert_eq!(
        hose::find(0.75, 8.0).unwrap().service(),
        Service::ChemicalEngineAndBoosterHose
    );
    assert_eq!(hose::find(0.75, 14.0).unwrap().series(), Series::Npsh);
    assert_eq!(
        hose::find(0.625, 11.5).unwrap().designation(),
        "5/8-11 1/2NH"
    );
    assert_eq!(hose::find(4.0, 6.0).unwrap().designation(), "4-6NH(SPL)");
    assert!(matches!(
        failure(&hose::find(1.0625, 11.5)),
        Some(ThreadFailure::NotFound { .. })
    ));
    // Usual spellings.
    for text in ["3/4-8NH", "3/4-8 NH", ".75-8NST", "0.75-8nh", "1-8NST"] {
        assert_eq!(Thread::from_designation(text).unwrap().tpi(), 8.0, "{text}");
    }
    for text in [
        "1-1/4-11-1/2 NPSH",
        "1 1/4-11 1/2NPSH",
        "1.25-11.5NPSH",
        "1 1/4--11 1/2NPSH",
    ] {
        assert_eq!(
            Thread::from_designation(text).unwrap().designation(),
            "1 1/4-11 1/2NPSH",
            "{text}"
        );
    }
    for text in [
        "4-6NH", "3/4-14NH", "2-11.5NH", "1/2-8NH", "1/2-14", "NPSH", "-14NPSH",
    ] {
        assert!(Thread::from_designation(text).is_err(), "{text}");
    }
    assert_eq!(hs("1-1/4").label(Spelling::Hyphenated), "1-1/4");
    assert_eq!(oracle::decimal_nominal(hs("4 1/2")), "4.5");
}

/// Table X.6's deviations in lead and half angle, by name: 4 threads per inch, T = 0.025, lead 0.0072, half angle
/// 1 deg 55 min; 7 1/2: 0.0046 and 2 deg 17 min (the largest minutes, 137.44).
#[test]
fn tolerances_by_name() {
    let t = hose::tolerances(4.0, 0.025).unwrap();
    assert_eq!(
        (
            t.pitch_diameter,
            t.lead_deviation,
            t.major_nipple_minor_coupling
        ),
        (0.025, 0.0072, 0.05)
    );
    assert_eq!(
        t.half_angle_deviation,
        Angle {
            degrees: 1,
            minutes: 55
        }
    );
    assert_eq!(t.half_angle_deviation.to_string(), "1\u{b0} 55'");
    let t = hose::tolerances(7.5, 0.015).unwrap();
    assert_eq!(
        (t.lead_deviation, t.half_angle_deviation),
        (
            0.0046,
            Angle {
                degrees: 2,
                minutes: 17
            }
        )
    );
    assert!(matches!(
        failure(&hose::tolerances(10.0, 0.01)),
        Some(ThreadFailure::NotFound { .. })
    ));
}

/// A sweep of ordinary and odd numbers through the free construction: every answer is ordered and finite.
#[test]
fn sweep_of_sizes() {
    let mut answered = 0;
    for d10 in 1..=120 {
        let d = f64::from(d10) / 10.0;
        for tpi in [4.0, 6.0, 7.5, 8.0, 9.0, 11.5, 14.0, 10.0, 27.0] {
            for a in [0.0, 0.0075, 0.025, 1.0] {
                for c in Class::ALL {
                    match hose::limits(d, tpi, a, c) {
                        Ok(l) => {
                            answered += 1;
                            let v = l.limits;
                            assert!(v.major_min.unwrap() < v.major_max.unwrap());
                            assert!(v.pitch_min.unwrap() < v.pitch_max.unwrap());
                            assert!(v.minor_min.unwrap() < v.minor_max.unwrap());
                            assert!(
                                v.minor_max.unwrap() < v.pitch_max.unwrap()
                                    && v.pitch_max.unwrap() < v.major_max.unwrap()
                            );
                        }
                        Err(e) => assert!(!e.to_string().is_empty()),
                    }
                }
            }
        }
    }
    assert!(answered > 5000);
    for t in hose::all_threads() {
        assert!(
            t.basic().unwrap().major > t.hose_size().inches() * 0.9,
            "{t}"
        );
    }
}

#[test]
fn hostile_numbers_never_panic() {
    let mut answered = 0;
    for &a in &HOSTILE_F64 {
        for &b in &HOSTILE_F64 {
            let _ = hose::find(a, b);
            let _ = hose::tolerances(a, b);
            for c in Class::ALL {
                if let Ok(l) = hose::npsh_limits(Size::parse("1").unwrap(), a, c) {
                    assert!(l.limits.major_max.unwrap().is_finite());
                }
                for &x in &[0.0, 0.01, f64::NAN, 1.0, -0.0, 5e-324] {
                    match hose::limits(a, b, x, c) {
                        Ok(l) => {
                            answered += 1;
                            assert!(l
                                .limits
                                .named()
                                .iter()
                                .all(|(_, v)| v.unwrap().is_finite() && v.unwrap() > 0.0));
                        }
                        Err(e) => assert!(!e.to_string().is_empty()),
                    }
                    if let Ok(l) = hose::limits(a, 8.0, x, c) {
                        answered += 1;
                        assert!(l
                            .limits
                            .named()
                            .iter()
                            .all(|(_, v)| v.unwrap().is_finite() && v.unwrap() > 0.0));
                    }
                    let _ = hose::limits(2.0, a, b, c);
                }
            }
        }
    }
    assert!(answered > 0);
    assert!(matches!(
        failure(&hose::find(f64::NAN, 8.0)),
        Some(ThreadFailure::NotFinite { .. })
    ));
    assert!(matches!(
        failure(&hose::limits(1.0, 8.0, -0.01, Class::Nipple)),
        Some(ThreadFailure::Invalid { .. })
    ));
    assert!(matches!(
        failure(&hose::limits(0.1, 4.0, 0.0, Class::Nipple)),
        Some(ThreadFailure::Invalid { .. })
    ));
}

#[test]
fn hostile_integers_never_panic() {
    for n in HOSTILE_U64 {
        if let Ok(v) = u32::try_from(n) {
            if let Some(h) = HoseSize::sixteenths(v) {
                let _ = h.inches();
                let _ = h.label(Spelling::Spaced);
                for s in Series::ALL {
                    for halves in [0, 1, 8, 23, v, u32::MAX] {
                        if let Some(t) = Thread::new(s, h, halves) {
                            let _ = t.basic().unwrap();
                        }
                    }
                }
            }
            if let Some(t) = HoseSize::sixteenths(16).and_then(|h| Thread::new(Series::Nh, h, v)) {
                let _ = t.limits(Class::Nipple).unwrap();
            }
            let _ = hose::npsh_limits(Size::sixteenths(v), 0.01, Class::Nipple);
        }
    }
    assert_eq!(HoseSize::sixteenths(0), None);
}

#[test]
fn hostile_text_never_panics() {
    for text in HOSTILE_TEXT {
        for t in [
            text.to_string(),
            format!("{text}NH"),
            format!("{text}-8NH"),
            format!("3/4-{text}NH"),
            format!("{text} NPSH"),
        ] {
            if let Ok(th) = Thread::from_designation(&t) {
                assert!(th.limits(Class::Nipple).is_ok() || th.classes().is_empty());
            }
            let _ = HoseSize::parse(&t);
            let _ = Series::from_name(&t);
            let _ = Class::from_name(&t);
        }
    }
    assert!(Thread::from_designation(&"1-".repeat(10_000)).is_err());
}
