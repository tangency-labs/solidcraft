//! The knuckle family (Rd, DIN 405) against the database: every Knuckle row and column of `catalogue/threads.csv`,
//! the chart's 64 sizes in `all/threads-all.csv` as a cross-check, the two sizes the catalogue holds out, the
//! difference between RULES.md's two size rules, and hostile input to every public function.

use super::common::{
    compare, read_csv, Comparison, Covered, Table, HOSTILE_F64, HOSTILE_TEXT, HOSTILE_U64,
};
use crate::threads::knuckle::{self, oracle, Basis, Class, Series, Thread};
use crate::threads::ThreadFailure;

fn is_knuckle(t: &Table, r: &[String]) -> bool {
    t.cell(r, "source_family") == oracle::FAMILY_ID && t.cell(r, "series").starts_with("din405")
}

/// The records selected by family and series are exactly the catalogue's item `Knuckle (Rd, DIN 405)`.
#[test]
fn catalogue_selection_is_the_knuckle_item() {
    let table = read_csv("catalogue/threads.csv");
    for r in &table.records {
        assert_eq!(
            table.cell(r, "item") == oracle::CATALOGUE_ITEM,
            is_knuckle(&table, r),
            "{}",
            table.cell(r, "designation")
        );
    }
}

/// The 62 knuckle rows of `catalogue/threads.csv`, in order, 26 of 29 columns: the numbers exactly (the diameters
/// from the stored four-place pitch, as `build_all.round_din405` computes them), the text columns exactly.
#[test]
fn catalogue_knuckle_rows() {
    let table = read_csv("catalogue/threads.csv");
    let rows = oracle::catalogue_rows().unwrap();
    let covered = compare(
        &table,
        &rows,
        &Comparison {
            selects: &is_knuckle,
            key_columns: &["item", "designation"],
            not_compared: &[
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
            rows: 62,
            cells: 62 * 26
        }
    );
}

/// Every row is graded B on one gauge maker's chart. (Not generated; pinned so that a change in the collection
/// shows here.)
#[test]
fn catalogue_knuckle_rows_rest_on_one_chart() {
    let table = read_csv("catalogue/threads.csv");
    let rows: Vec<&Vec<String>> = table
        .records
        .iter()
        .filter(|r| is_knuckle(&table, r))
        .collect();
    assert_eq!(rows.len(), 62);
    assert!(rows.iter().all(|r| table.cell(r, "grade") == "B"));
    assert!(rows
        .iter()
        .all(|r| table.cell(r, "evidence") == "a printed table agrees with the formula"));
    assert!(rows
        .iter()
        .all(|r| table.cell(r, "publishers") == "ring-plug-thread-gages.com"));
}

/// The chart's 64 sizes as `all/threads-all.csv` holds them: the same diameters, series and threads per inch as the
/// library's size rule, and the same formula pitch diameter for every one of them. The two rows whose printed pitch
/// diameter disagrees are exactly the sizes the catalogue holds out, with the printed values of
/// `oracle::HELD_OUT_OF_THE_CATALOGUE`.
#[test]
fn the_chart_has_the_rule_s_64_sizes() {
    let table = read_csv("all/threads-all.csv");
    let chart: Vec<&Vec<String>> = table
        .records
        .iter()
        .filter(|r| {
            table.cell(r, "family_id") == oracle::FAMILY_ID
                && table.cell(r, "series").starts_with("din405")
        })
        .collect();
    let mut got: Vec<(u16, String, u8)> = chart
        .iter()
        .map(|r| {
            let d: f64 = table.cell(r, "major_diameter_mm").parse().unwrap();
            let tpi: f64 = table.cell(r, "tpi").parse().unwrap();
            (d as u16, table.cell(r, "series").to_string(), tpi as u8)
        })
        .collect();
    got.sort();
    let want: Vec<(u16, String, u8)> = knuckle::all_threads()
        .iter()
        .map(|t| {
            (
                t.diameter(),
                oracle::series_id(t.series()).to_string(),
                t.tpi(),
            )
        })
        .collect();
    assert_eq!(got, want);

    let mut disagree = Vec::new();
    for r in &chart {
        let t = Thread::from_designation(table.cell(r, "designation")).unwrap();
        let c = oracle::catalogue_dimensions(t).unwrap();
        assert_eq!(
            table.cell(r, "pitch_diameter_mm").parse::<f64>().unwrap(),
            c.pitch_diameter_mm,
            "{t}"
        );
        let check = table.cell(r, "pitch_diameter_check");
        if check != "a publisher's table agrees" {
            disagree.push((t.diameter(), check.to_string()));
        }
    }
    disagree.sort();
    let held: Vec<(u16, String)> = oracle::HELD_OUT_OF_THE_CATALOGUE
        .iter()
        .map(|&(d, p)| (d, format!("a publisher's table says {p}")))
        .collect();
    assert_eq!(disagree, held);
}

/// RULES.md `series_knuckle` states its rule from the catalogue's 62 rows: "8 to 12 by 1, 16 to 52 by 2, the values
/// from 55 to 100 mm that end in 0, 2, 5 or 8, and 105 to 200 by 5 mm. Threads per inch: 10 from 8, 8 from 16, 6 from
/// 40, 4 from 105 mm", naming Rd 135 as its one exception. The library follows the chart's rule
/// (`noformula_din405_sizes`). The two differ in exactly one size, Rd 14, which `series_knuckle` leaves out without
/// naming it, although the chart lists it in series 1 (whose 40 sizes the spec page counts) and only one cell of it
/// is misprinted.
#[test]
fn series_knuckle_leaves_out_rd_14_unnamed() {
    let mut stated: Vec<u16> = (8..=12).collect();
    stated.extend((16..=52).step_by(2));
    stated.extend((55..=100).filter(|d| [0, 2, 5, 8].contains(&(d % 10))));
    stated.extend((105..=200).step_by(5));
    let stated_tpi = |d: u16| {
        if d >= 105 {
            4
        } else if d >= 40 {
            6
        } else if d >= 16 {
            8
        } else {
            10
        }
    };
    let library: Vec<u16> = knuckle::all_threads()
        .iter()
        .map(|t| t.diameter())
        .collect();
    let only_library: Vec<u16> = library
        .iter()
        .copied()
        .filter(|d| !stated.contains(d))
        .collect();
    let only_stated: Vec<u16> = stated
        .iter()
        .copied()
        .filter(|d| !library.contains(d))
        .collect();
    assert_eq!(only_library, vec![14]);
    assert!(only_stated.is_empty());
    for t in knuckle::all_threads()
        .into_iter()
        .filter(|t| t.diameter() != 14)
    {
        assert_eq!(t.tpi(), stated_tpi(t.diameter()), "{t}");
    }
    // With Rd 14 the chart has 64 sizes, 40 and 24; the spec page says 63, 40 and 23.
    assert_eq!(library.len(), 64);
}

/// The size rule and the threads per inch by name, at every band edge.
#[test]
fn sizes_and_bands_by_name() {
    let des = |d: u16| Thread::new(d).map(Thread::designation);
    assert_eq!(des(8).as_deref(), Some("Rd 8 x 1/10"));
    assert_eq!(des(12).as_deref(), Some("Rd 12 x 1/10"));
    assert_eq!(des(13), None);
    assert_eq!(des(14).as_deref(), Some("Rd 14 x 1/8"));
    assert_eq!(des(38).as_deref(), Some("Rd 38 x 1/8"));
    assert_eq!(des(40).as_deref(), Some("Rd 40 x 1/6"));
    assert_eq!(des(56), None);
    assert_eq!(des(58).as_deref(), Some("Rd 58 x 1/6"));
    assert_eq!(des(100).as_deref(), Some("Rd 100 x 1/6"));
    assert_eq!(des(105).as_deref(), Some("Rd 105 x 1/4"));
    assert_eq!(des(135).as_deref(), Some("Rd 135 x 1/4"));
    assert_eq!(des(200).as_deref(), Some("Rd 200 x 1/4"));
    assert_eq!(des(205), None);
    assert_eq!(Thread::new(14).unwrap().series(), Series::One);
    assert_eq!(Thread::new(135).unwrap().series(), Series::Two);
    assert_eq!(Thread::new(34).unwrap().series(), Series::Two);
    assert_eq!(Thread::new(36).unwrap().series(), Series::One);
}

/// The held-out sizes have the rule's dimensions, not the chart's misprint.
#[test]
fn held_out_sizes_have_the_rule_s_dimensions() {
    let b = Thread::new(135).unwrap().basic().unwrap();
    assert!((b.pitch_diameter - 131.825).abs() < 1e-9);
    let b = Thread::new(14).unwrap().basic().unwrap();
    assert!((b.pitch_diameter - 12.4125).abs() < 1e-9);
    assert_eq!(
        oracle::catalogue_dimensions(Thread::new(135).unwrap())
            .unwrap()
            .pitch_diameter_mm,
        131.825
    );
}

/// The stored four-place pitch moves the catalogue's sixth-pitch diameters by a ten-thousandth from the exact
/// pitch: Rd 40's pitch diameter is 37.8834 in the catalogue and 37.88333... from 25.4 / 6.
#[test]
fn the_stored_pitch_and_the_exact_one() {
    let t = Thread::new(40).unwrap();
    let c = oracle::catalogue_dimensions(t).unwrap();
    let b = t.basic().unwrap();
    assert_eq!(c.pitch_mm, 4.2333);
    assert_eq!(c.pitch_diameter_mm, 37.8834);
    assert!((b.pitch_diameter - (40.0 - 25.4 / 12.0)).abs() < 1e-12);
    for t in knuckle::all_threads() {
        let c = oracle::catalogue_dimensions(t).unwrap();
        let b = t.basic().unwrap();
        for (x, y) in [
            (c.pitch_diameter_mm, b.pitch_diameter),
            (c.root_diameter_external_mm, b.root_diameter_external),
            (c.minor_diameter_internal_mm, b.minor_diameter_internal),
            (c.major_diameter_internal_mm, b.major_diameter_internal),
        ] {
            assert!((x - y).abs() < 1.1e-4, "{t}: {x} {y}");
        }
    }
}

/// No class, and the standing says every rule is inferred from the numbers.
#[test]
fn no_classes_and_the_standing() {
    assert!(Class::ALL.is_empty());
    assert_eq!(Class::from_name("6h"), None);
    for t in knuckle::all_threads() {
        assert!(t.classes().is_empty());
        let s = t.standing();
        assert_eq!(s.sizes, Basis::InferredFromTheNumbers);
        assert_eq!(s.dimensions, Some(Basis::InferredFromTheNumbers));
        assert_eq!(t.basic().unwrap().standing, s);
    }
    assert_eq!(
        Basis::InferredFromTheNumbers.to_string(),
        "inferred from the numbers"
    );
}

/// Designations: every thread round-trips, the usual spellings parse, a wrong pitch does not.
#[test]
fn designations() {
    for t in knuckle::all_threads() {
        assert_eq!(Thread::from_designation(&t.designation()), Ok(t));
        assert_eq!(t.to_string(), t.designation());
        assert_eq!(knuckle::find(t.diameter_mm(), f64::from(t.tpi())), Ok(t));
    }
    let rd40 = Thread::new(40).unwrap();
    for s in [
        "Rd 40 x 1/6",
        "RD40X1/6",
        "rd 40 × 1/6",
        "Rd 40",
        " Rd  40 x 1 / 6 ",
    ] {
        assert_eq!(Thread::from_designation(s), Ok(rd40), "{s}");
    }
    for s in [
        "Rd 40 x 1/8",
        "Rd 40 x 6",
        "Rd 41",
        "M40",
        "Rd 40 x 1/",
        "Rd x 1/6",
        "Rd 0040 x 1/6",
    ] {
        assert!(Thread::from_designation(s).is_err(), "{s}");
    }
    assert!(knuckle::find(40.0, 8.0).is_err());
    assert!(knuckle::find(40.5, 6.0).is_err());
    assert_eq!(Series::from_name("Series 2"), Some(Series::Two));
    assert_eq!(Series::from_name("1"), Some(Series::One));
    assert_eq!(Series::from_name("3"), None);
    for s in Series::ALL {
        assert_eq!(Series::from_name(s.name()), Some(s));
        assert_eq!(s.to_string(), s.name());
    }
}

/// Hostile input to every public function: an `Err`, `None` or a finite answer, never a panic.
#[test]
fn hostile_input_never_panics() {
    let finite = |b: &knuckle::Basic| {
        [
            b.major,
            b.pitch,
            b.pitch_diameter,
            b.root_diameter_external,
            b.minor_diameter_internal,
            b.major_diameter_internal,
        ]
        .iter()
        .all(|x| x.is_finite())
    };
    for &a in &HOSTILE_F64 {
        for &b in &HOSTILE_F64 {
            if let Ok(t) = knuckle::find(a, b) {
                assert!(t.basic().is_ok());
            }
        }
        for tpi in 0..=u8::MAX {
            if let Ok(b) = knuckle::basic(a, tpi) {
                assert!(finite(&b) && b.root_diameter_external > 0.0, "{a} {tpi}");
            }
        }
    }
    for &n in &HOSTILE_U64 {
        if let Ok(d) = u16::try_from(n) {
            if let Some(t) = Thread::new(d) {
                assert!(finite(&t.basic().unwrap()));
            }
            let _ = knuckle::series_of(d);
            let _ = knuckle::band_tpi(d);
        }
        if let Ok(tpi) = u8::try_from(n) {
            let _ = knuckle::basic(10.0, tpi);
        }
    }
    for d in 0..=u16::MAX {
        if let Some(t) = Thread::new(d) {
            assert!(finite(&t.basic().unwrap()));
        }
    }
    for s in HOSTILE_TEXT {
        let _ = Thread::from_designation(s);
        let _ = Thread::from_designation(&format!("Rd {s}"));
        let _ = Thread::from_designation(&format!("Rd 40 x {s}"));
        let _ = Thread::from_designation(&format!("Rd {s} x 1/6"));
        let _ = Series::from_name(s);
        let _ = Class::from_name(s);
    }
    // A sweep of ordinary and odd sizes through the free function.
    let mut d = 0.5;
    while d < 400.0 {
        for tpi in [1, 2, 4, 6, 8, 10, 20, 40] {
            match knuckle::basic(d, tpi) {
                Ok(b) => assert!(finite(&b) && b.minor_diameter_internal < b.pitch_diameter),
                Err(e) if matches!(e.thread_failure(), Some(ThreadFailure::Invalid { .. })) => {
                    assert!(d <= 25.4 / f64::from(tpi));
                }
                Err(e) => panic!("{d} {tpi}: {e}"),
            }
        }
        d += 0.7;
    }
}
