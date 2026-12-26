//! The square family against the database: every Square row and column of `catalogue/threads.csv`, the
//! encyclopedia table as `add_gap_families.py` transcribed it, the plan lines it takes its pitches from, and
//! hostile input to every public function.

use super::common::{
    compare, read_csv, Comparison, Covered, Table, HOSTILE_F64, HOSTILE_TEXT, HOSTILE_U64,
};
use crate::threads::square::{self, oracle, Basis, Class, Series, Thread};
use crate::threads::trapezoidal;

fn is_square(t: &Table, r: &[String]) -> bool {
    t.cell(r, "source_family") == oracle::FAMILY_ID && t.cell(r, "series") == "square"
}

/// The records selected by family and series are exactly the catalogue's item `Square`.
#[test]
fn catalogue_selection_is_the_square_item() {
    let table = read_csv("catalogue/threads.csv");
    for r in &table.records {
        assert_eq!(
            table.cell(r, "item") == oracle::CATALOGUE_ITEM,
            is_square(&table, r),
            "{}",
            table.cell(r, "designation")
        );
    }
}

/// The 22 Square rows of `catalogue/threads.csv`, in order, 26 of 29 columns (diameter and pitch; every dimension
/// column empty, as the database has no formula for the family).
#[test]
fn catalogue_square_rows() {
    let table = read_csv("catalogue/threads.csv");
    let rows = oracle::catalogue_rows().unwrap();
    let covered = compare(
        &table,
        &rows,
        &Comparison {
            selects: &is_square,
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
            rows: 22,
            cells: 22 * 26
        }
    );
}

/// Every row is graded C on one encyclopedia table. (Not generated; pinned.)
#[test]
fn catalogue_square_rows_rest_on_one_table() {
    let table = read_csv("catalogue/threads.csv");
    let rows: Vec<&Vec<String>> = table
        .records
        .iter()
        .filter(|r| is_square(&table, r))
        .collect();
    assert_eq!(rows.len(), 22);
    assert!(rows.iter().all(|r| table.cell(r, "grade") == "C"));
    assert!(rows
        .iter()
        .all(|r| table.cell(r, "evidence") == "one publisher"));
    assert!(rows
        .iter()
        .all(|r| table.cell(r, "publishers") == "en.wikipedia.org"));
}

/// The table as `add_gap_families.py` transcribed it (`square`: pitch to diameters), which the rule reproduces.
#[test]
fn the_transcribed_table() {
    let table: [(u16, &[u16]); 7] = [
        (5, &[22, 24, 26, 28]),
        (6, &[30, 32, 36]),
        (7, &[40, 44]),
        (8, &[48, 50, 52]),
        (9, &[55, 60]),
        (10, &[65, 70, 75, 80]),
        (12, &[85, 90, 95, 100]),
    ];
    let mut want: Vec<(u16, u32)> = table
        .iter()
        .flat_map(|&(p, ds)| ds.iter().map(move |&d| (d, u32::from(p) * 1000)))
        .collect();
    want.sort_unstable();
    let got: Vec<(u16, u32)> = Series::Square
        .threads()
        .iter()
        .map(|t| (t.diameter(), t.pitch().um()))
        .collect();
    assert_eq!(got, want);
}

/// RULES.md `series_square` and `noformula_square_pitches`: the plan's diameters from 22 to 100 mm (22 to 52 by 2,
/// 55 to 100 by 5) less 34, 38, 42 and 46, each with the middle of its line's three pitches, which is the line's
/// preferred pitch.
#[test]
fn the_rule_against_the_plan() {
    let mut stated: Vec<u16> = (22..=52).step_by(2).collect();
    stated.extend((55..=100).step_by(5));
    stated.retain(|d| !square::LEFT_OUT_MM.contains(d));
    let got: Vec<u16> = Series::Square
        .threads()
        .iter()
        .map(|t| t.diameter())
        .collect();
    assert_eq!(got, stated);
    let in_range: Vec<trapezoidal::PlanLine> = trapezoidal::plan()
        .into_iter()
        .filter(|l| (22..=100).contains(&l.diameter_mm))
        .collect();
    assert_eq!(in_range.len(), 26);
    for line in in_range {
        assert_eq!(line.pitches().len(), 3, "{}", line.diameter_mm);
        if let Some(t) = Thread::new(line.diameter_mm) {
            assert_eq!(Some(t.pitch()), line.middle);
            assert_eq!(t.pitch(), line.preferred());
        } else {
            assert!(square::LEFT_OUT_MM.contains(&line.diameter_mm));
        }
    }
}

/// No class and no dimensions; the sizes are inferred from the numbers; the usual depth is half the pitch.
#[test]
fn no_classes_and_the_standing() {
    assert!(Class::ALL.is_empty());
    for t in Series::Square.threads() {
        assert!(t.classes().is_empty());
        assert_eq!(t.standing().sizes, Basis::InferredFromTheNumbers);
        assert_eq!(t.standing().dimensions, None);
        assert_eq!(t.usual_depth_mm(), t.pitch_mm() / 2.0);
    }
}

/// Designations: every thread round-trips and the usual spellings parse.
#[test]
fn designations() {
    for t in Series::Square.threads() {
        assert_eq!(Thread::from_designation(&t.designation()), Ok(t));
        assert_eq!(t.to_string(), t.designation());
        assert_eq!(square::find(t.diameter_mm(), t.pitch_mm()), Ok(t));
    }
    let sq40 = Thread::new(40).unwrap();
    for s in ["Sq 40x7", "SQ40X7", "sq 40 × 7", "Sq 40"] {
        assert_eq!(Thread::from_designation(s), Ok(sq40), "{s}");
    }
    for s in [
        "Sq 40x10", "Sq 34x6", "Sq 20x4", "Tr 40x7", "Sq 40x", "Sq x7",
    ] {
        assert!(Thread::from_designation(s).is_err(), "{s}");
    }
    assert!(square::find(40.0, 10.0).is_err());
    assert_eq!(Series::from_name("square"), Some(Series::Square));
}

/// Hostile input to every public function: an `Err`, `None` or a finite answer, never a panic.
#[test]
fn hostile_input_never_panics() {
    for &a in &HOSTILE_F64 {
        for &b in &HOSTILE_F64 {
            if let Ok(t) = square::find(a, b) {
                assert!(t.basic().unwrap().pitch.is_finite());
            }
        }
    }
    for &n in &HOSTILE_U64 {
        if let Ok(v) = u16::try_from(n) {
            let _ = Thread::new(v);
        }
    }
    let mut n = 0;
    for v in 0..=u16::MAX {
        if let Some(t) = Thread::new(v) {
            assert!(t.basic().unwrap().major.is_finite());
            n += 1;
        }
    }
    assert_eq!(n, 22);
    for s in HOSTILE_TEXT {
        let _ = Thread::from_designation(s);
        let _ = Thread::from_designation(&format!("Sq {s}"));
        let _ = Thread::from_designation(&format!("Sq 40x{s}"));
        let _ = Series::from_name(s);
        let _ = Class::from_name(s);
    }
}
