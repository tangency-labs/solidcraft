//! The tap drills against the database: every row of `all/tap-drills-iso.csv` and `all/tap-drills-unified.csv`,
//! the tap drill columns of `catalogue/threads.csv`, the ties and the kept cells by name, the source checks, and
//! hostile input to every public function.

use super::common;

use crate::threads::oracle::{Cell, Row};
use crate::threads::tap_drills::{
    self, find, iso_metric_drill, oracle, percent_of_thread, probable_hole, probable_oversize,
    Class, Editions, Of, Quantity, Series, Thread, Unit, HANDBOOK, KEPT_AS_PRINTED,
};
use crate::threads::{metric, pipe, unified, Side, ThreadFailure};
use common::{compare, failure, read_csv, Comparison, Covered, Table, HOSTILE_F64, HOSTILE_TEXT};

/// Every record and every column of `all/tap-drills-iso.csv`: the numbers exactly, the system, designation,
/// nominal size, table and source exactly, and the note (the standard's mark of a drill not in ISO/R 235, and the
/// database's two notes on cells printed oddly) exactly.
#[test]
fn iso_file_every_row() {
    let table = read_csv("all/tap-drills-iso.csv");
    let rows = oracle::iso_file_rows().unwrap();
    let covered = compare(
        &table,
        &rows,
        &Comparison {
            selects: &|_, _| true,
            key_columns: &["thread_system", "designation"],
            not_compared: &[],
            in_order: true,
        },
    );
    assert_eq!(
        covered,
        Covered {
            rows: 198,
            cells: 198 * 11
        }
    );
}

/// Every record and every column of `all/tap-drills-unified.csv`: the numbers exactly, the label, series, classes,
/// fraction, the readings and the notes exactly.
#[test]
fn unified_file_every_row() {
    let table = read_csv("all/tap-drills-unified.csv");
    let rows = oracle::unified_file_rows().unwrap();
    let covered = compare(
        &table,
        &rows,
        &Comparison {
            selects: &|_, _| true,
            key_columns: &["thread", "classes", "drill_in"],
            not_compared: &[],
            in_order: true,
        },
    );
    assert_eq!(
        covered,
        Covered {
            rows: 719,
            cells: 719 * 15
        }
    );
}

/// The catalogue's columns other than the three tap drill columns: every other family's output.
const OTHER_COLUMNS: [&str; 26] = [
    "group",
    "item",
    "designation",
    "nominal",
    "major_diameter_mm",
    "pitch_mm",
    "tpi",
    "pitch_diameter_mm",
    "minor_diameter_internal_mm",
    "root_diameter_external_mm",
    "minor_diameter_mm",
    "major_diameter_internal_mm",
    "thread_depth_mm",
    "crest_clearance_mm",
    "root_radius_external_min_mm",
    "root_radius_external_max_mm",
    "pitch_diameter_at_small_end_E0_mm",
    "effective_thread_length_L2_mm",
    "thread_height_mm",
    "dimensions_from",
    "grade",
    "evidence",
    "class_limits_in",
    "publishers",
    "source_family",
    "series",
];

fn others_not_compared() -> Vec<(&'static str, &'static str)> {
    OTHER_COLUMNS
        .iter()
        .map(|c| {
            (
                *c,
                "the thread's own family generates and compares this column",
            )
        })
        .collect()
}

/// Whether the row's drill is a publisher's figure the collection holds and the library does not give: it says
/// `collected`, and its item is not one whose drill a family's rule gives (Pg, which the database labels
/// `collected` too).
fn collected(t: &Table, r: &[String]) -> bool {
    t.cell(r, "tap_drill_from") == oracle::FROM_COLLECTED
        && !oracle::ITEMS_WITH_A_RULE_DRILL.contains(&t.cell(r, "item"))
}

/// The three tap drill columns of every catalogue row whose drill is not a collected publisher's figure, pinned:
/// 1844 rows. They are the 1329 rows of the families written first (the ISO 2306 drill on the metric and G rows
/// exactly, `ISO 2306:1972` beside it, the drill files that list the thread, and empty cells elsewhere), and the
/// 515 rows of the buttress, hose (NPSH), knuckle, Pg and square families: on the 505 rows of buttress, NPSH,
/// knuckle and square the collection holds no drill and neither drill file lists the thread, so all three cells
/// are empty; on the 10 Pg rows the drill is the Pg rule's (d1 rounded half up to 0.1 mm, `rule_noformula.t_pg_sizes`)
/// and `tap_drill_from` is the database's label `collected`.
#[test]
fn catalogue_tap_drill_columns() {
    let table = read_csv("catalogue/threads.csv");
    let rows = oracle::catalogue_rows().unwrap();
    let not_compared = others_not_compared();
    let ours: Vec<Row> = {
        let keys: std::collections::HashSet<String> = table
            .records
            .iter()
            .filter(|r| !collected(&table, r))
            .map(|r| format!("{}|{}", table.cell(r, "item"), table.cell(r, "designation")))
            .collect();
        rows.iter()
            .filter(|r| keys.contains(&r.key))
            .cloned()
            .collect()
    };
    let covered = compare(
        &table,
        &ours,
        &Comparison {
            selects: &|t, r| !collected(t, r),
            key_columns: &["item", "designation"],
            not_compared: &not_compared,
            in_order: true,
        },
    );
    assert_eq!(
        covered,
        Covered {
            rows: 1844,
            cells: 1844 * 3
        }
    );
}

/// The rows whose drill the collection holds (`tap_drill_from` is `collected`): a publisher's figure copied
/// unchanged by `build_catalogue.py` ("a figure collected from a publisher's chart, not checked against either
/// table"), not a rule and not a standard's value, so the drill and its `collected` are not compared. The library
/// gives no drill for any of them (so it would not have put one there), and `tap_drills_in` is compared. Pinned:
/// 332 rows, all of the families written first; none of the buttress, hose, knuckle, Pg or square rows is one.
#[test]
fn catalogue_collected_rows() {
    let table = read_csv("catalogue/threads.csv");
    let rows = oracle::catalogue_rows().unwrap();
    let keys: std::collections::HashSet<String> = table
        .records
        .iter()
        .filter(|r| collected(&table, r))
        .map(|r| format!("{}|{}", table.cell(r, "item"), table.cell(r, "designation")))
        .collect();
    let mut ours: Vec<Row> = Vec::new();
    for r in rows.iter().filter(|r| keys.contains(&r.key)) {
        assert_eq!(r.get("tap_drill_mm"), Some(&Cell::Empty), "{}", r.key);
        let mut x = Row::new(r.key.clone());
        x.push("tap_drills_in", r.get("tap_drills_in").unwrap().clone());
        ours.push(x);
    }
    let mut not_compared = others_not_compared();
    not_compared.push((
        "tap_drill_mm",
        "a publisher's figure the collection holds, copied unchanged: not a rule and not a standard's value",
    ));
    not_compared.push((
        "tap_drill_from",
        "says `collected`: it follows the collected figure",
    ));
    let covered = compare(
        &table,
        &ours,
        &Comparison {
            selects: &|t, r| collected(t, r),
            key_columns: &["item", "designation"],
            not_compared: &not_compared,
            in_order: true,
        },
    );
    assert_eq!(
        covered,
        Covered {
            rows: 332,
            cells: 332
        }
    );
}

/// No catalogue row is left out: every one is compared (1844) or has its collected drill named (332), 2176 in all.
/// The 515 rows of the buttress, hose, knuckle, Pg and square families, which the tap drill columns were once not
/// generated for, are all among the compared ones: none names a tap drill file, and the only drills among them
/// are Pg's 10, which the database labels `collected` and the Pg rule gives. The library generates a row for every
/// row of the catalogue, and no more.
#[test]
fn catalogue_rows_none_left_out() {
    let table = read_csv("catalogue/threads.csv");
    let compared = table
        .records
        .iter()
        .filter(|r| !collected(&table, r))
        .count();
    let named = table
        .records
        .iter()
        .filter(|r| collected(&table, r))
        .count();
    assert_eq!(
        (compared, named, table.records.len() - compared - named),
        (1844, 332, 0)
    );
    assert_eq!(table.records.len(), 1844 + 332);
    let late: Vec<&Vec<String>> = table
        .records
        .iter()
        .filter(|r| {
            [
                "NPSH",
                "Pg",
                "Square",
                "Buttress, metric (DIN 513)",
                "Buttress, inch (ANSI B1.9)",
                "Knuckle (Rd, DIN 405)",
            ]
            .contains(&table.cell(r, "item"))
        })
        .collect();
    assert_eq!(late.len(), 515);
    assert!(late
        .iter()
        .all(|r| table.cell(r, "tap_drills_in").is_empty()));
    assert_eq!(
        late.iter()
            .filter(|r| table.cell(r, "tap_drill_from") == oracle::FROM_COLLECTED)
            .count(),
        10
    );
    assert!(late.iter().all(|r| !collected(&table, r)));
    assert_eq!(oracle::catalogue_rows().unwrap().len(), table.records.len());
}

// ---------------------------------------------------------------------------------------------------------------
// The tables' threads are the other families' series, by the rules of the module
// ---------------------------------------------------------------------------------------------------------------

/// Tables 1 and 2 are every coarse thread from 1 to 56 mm and every fine thread from a pitch of 0.35 mm up to
/// 52 mm; tables 3 and 4 every UNC thread to 2 in and every UNF thread; the drill lists of tables 3 to 6 name
/// exactly the threads of their tables, and table 5 leaves out G 1 1/8.
#[test]
fn the_iso_tables_hold_these_threads() {
    assert_eq!(Series::MetricCoarse.threads().len(), 37);
    assert_eq!(Series::MetricFine.threads().len(), 91);
    let first_fine: Vec<String> = Series::MetricFine
        .threads()
        .iter()
        .take(4)
        .map(|t| t.designation())
        .collect();
    assert_eq!(first_fine, ["M2.5x0.35", "M3x0.35", "M3.5x0.35", "M4x0.5"]);
    assert_eq!(
        Series::MetricFine.threads().last().unwrap().designation(),
        "M52x4"
    );
    assert_eq!(
        Series::MetricCoarse.threads().last().unwrap().designation(),
        "M56"
    );
    let unc: Vec<u32> = Series::Unc
        .threads()
        .iter()
        .map(|t| inch_size(*t))
        .collect();
    assert_eq!(
        unc,
        tap_drills::ISO_UNC_DRILLS
            .iter()
            .map(|x| x.0)
            .collect::<Vec<_>>()
    );
    let unf: Vec<u32> = Series::Unf
        .threads()
        .iter()
        .map(|t| inch_size(*t))
        .collect();
    assert_eq!(
        unf,
        tap_drills::ISO_UNF_DRILLS
            .iter()
            .map(|x| x.0)
            .collect::<Vec<_>>()
    );
    assert_eq!(unf.len(), unified::Series::Unf.threads().len());
    let g: Vec<u32> = pipe::Series::G
        .sizes()
        .iter()
        .map(|s| s.in_sixteenths())
        .filter(|&n| (2..=32).contains(&n))
        .collect();
    let mut table5: Vec<u32> = tap_drills::ISO_G_DRILLS.iter().map(|x| x.0).collect();
    table5.push(tap_drills::G_SIZE_LEFT_OUT);
    table5.sort_unstable();
    assert_eq!(g, table5);
    let rp: Vec<u32> = pipe::Series::Rp
        .sizes()
        .iter()
        .map(|s| s.in_sixteenths())
        .filter(|&n| (2..=32).contains(&n))
        .collect();
    assert_eq!(
        rp,
        tap_drills::ISO_RP_DRILLS
            .iter()
            .map(|x| x.0)
            .collect::<Vec<_>>()
    );
    assert!(find(Series::G, 1.125, 11.0).is_err());
    assert!(pipe::find(pipe::Series::G, 1.125, 11.0).is_ok());
}

fn inch_size(t: Thread) -> u32 {
    match t.of() {
        Of::Unified(u) => u.size().ten_thousandths(),
        _ => panic!("not a unified thread"),
    }
}

/// Every thread of the handbook's tables is a thread of the unified family; 12 are in one table only; the lines
/// add up to the counts of the two readings (689 in the 1969 handbook's, 487 in the 1991 standard's, 719 in all).
#[test]
fn the_handbook_lines() {
    let threads = Series::Handbook.threads();
    assert_eq!(threads.len(), 247);
    assert_eq!(
        threads.iter().filter(|t| t.classes().len() == 1).count(),
        12
    );
    let all: Vec<Editions> = HANDBOOK
        .iter()
        .flat_map(|h| h.table_a3_1.iter().chain(h.table_a3_2).map(|x| x.1))
        .collect();
    assert_eq!(all.len(), 719);
    assert_eq!(all.iter().filter(|e| e.in_1969()).count(), 689);
    assert_eq!(all.iter().filter(|e| e.in_1991()).count(), 487);
    assert_eq!(all.iter().filter(|e| **e == Editions::Only1991).count(), 30);
    for h in &HANDBOOK {
        for list in [h.table_a3_1, h.table_a3_2] {
            assert!(list.windows(2).all(|w| w[0].0 < w[1].0), "drills in order");
        }
    }
    let largest = threads.last().unwrap();
    assert_eq!(largest.designation(), "3 3/4-4 UNC");
    let specials: Vec<String> = threads
        .iter()
        .filter(|t| matches!(t.of(), Of::Unified(u) if u.series() == unified::Series::Uns))
        .map(|t| t.designation())
        .collect();
    assert_eq!(
        specials,
        [
            "1/2-12 UNS",
            "1-14 UNS",
            "2 1/16-16 UNS",
            "2 3/16-16 UNS",
            "2 5/16-16 UNS",
            "2 7/16-16 UNS"
        ]
    );
}

// ---------------------------------------------------------------------------------------------------------------
// The rules by name
// ---------------------------------------------------------------------------------------------------------------

fn iso(series: Series, d: f64, p: f64) -> f64 {
    find(series, d, p).unwrap().drills(Class::Iso).unwrap()[0].diameter
}

/// The ISO metric drill: D - P below a pitch of 0.5 mm, D minus the pitch rounded to 0.1 mm from there, a pitch
/// ending in 5 going to the even tenth. M4.5 (pitch 0.75, printed 3.70) is the one row that tells "the even tenth
/// of the pitch" from "the even tenth of D - P" (which would give 3.8).
#[test]
fn the_metric_drill_and_its_ties() {
    assert_eq!(iso(Series::MetricCoarse, 4.5, 0.75), 3.7);
    assert_eq!(iso(Series::MetricCoarse, 8.0, 1.25), 6.8);
    assert_eq!(iso(Series::MetricCoarse, 12.0, 1.75), 10.2);
    assert_eq!(iso(Series::MetricFine, 10.0, 0.75), 9.2);
    assert_eq!(iso(Series::MetricCoarse, 2.2, 0.45), 1.75);
    assert_eq!(iso(Series::MetricCoarse, 1.6, 0.35), 1.25);
    assert_eq!(iso(Series::MetricCoarse, 3.0, 0.5), 2.5);
    assert_eq!(iso(Series::MetricCoarse, 3.5, 0.6), 2.9);
    assert_eq!(iso(Series::MetricCoarse, 56.0, 5.5), 50.5);
    assert_eq!(iso_metric_drill(4.5, 0.75).unwrap(), 3.7);
    assert_eq!(iso_metric_drill(64.0, 6.0).unwrap(), 58.0);
    assert_eq!(iso_metric_drill(1.0, 0.2).unwrap(), 0.8);
    assert_eq!(iso_metric_drill(10.0, 1.35).unwrap(), 8.6);
    assert_eq!(iso_metric_drill(10.0, 1.45).unwrap(), 8.6);
    assert!(matches!(
        failure(&iso_metric_drill(1.0, 1.0)),
        Some(ThreadFailure::Invalid { .. })
    ));
    assert!(matches!(
        failure(&iso_metric_drill(1.001, 0.25)),
        Some(ThreadFailure::Invalid { .. })
    ));
    // The marked drill of table 2.
    let d = &find(Series::MetricFine, 3.5, 0.35)
        .unwrap()
        .drills(Class::Iso)
        .unwrap()[0];
    assert!(d.not_in_iso_r_235);
    assert_eq!(d.diameter, 3.15);
}

/// The drills of tables 3 to 6 are the printed ones, the four marked drills among them; the database's
/// percentage of thread is (D - drill) / (1.299038 P), and empty for the pipe threads.
#[test]
fn the_inch_and_pipe_drills() {
    let t = Thread::from_designation("1/4-20 UNC").unwrap();
    assert_eq!(t.series(), Series::Unc);
    let d = &t.drills(Class::Iso).unwrap()[0];
    assert_eq!(
        (d.diameter, d.unit, d.percent_of_thread, d.not_in_iso_r_235),
        (5.1, Unit::Millimetre, Some(76), false)
    );
    assert!(
        Thread::from_designation("7/8-14 UNF")
            .unwrap()
            .drills(Class::Iso)
            .unwrap()[0]
            .not_in_iso_r_235
    );
    assert!(
        Thread::from_designation("1 3/8-12 UNF")
            .unwrap()
            .drills(Class::Iso)
            .unwrap()[0]
            .not_in_iso_r_235
    );
    let rp2 = Thread::from_designation("Rp 2").unwrap();
    let d = &rp2.drills(Class::Iso).unwrap()[0];
    assert_eq!(
        (d.diameter, d.percent_of_thread, d.not_in_iso_r_235),
        (56.5, None, true)
    );
    let g = Thread::from_designation("G 3/8").unwrap();
    assert_eq!(g.drills(Class::Iso).unwrap()[0].diameter, 15.25);
    assert_eq!(g.basic().unwrap().major, 16.662);
    let marked = Series::ALL
        .iter()
        .flat_map(|s| s.threads())
        .filter(|t| {
            t.series() != Series::Handbook && t.drills(Class::Iso).unwrap()[0].not_in_iso_r_235
        })
        .count();
    assert_eq!(marked, 4);
    assert_eq!(
        Thread::from_designation("2-4 1/2 UNC")
            .unwrap()
            .basic()
            .unwrap()
            .major,
        50.8
    );
    assert_eq!(
        Thread::from_designation("#1-64 UNC")
            .unwrap()
            .drills(Class::Iso)
            .unwrap()[0]
            .percent_of_thread,
        Some(59)
    );
}

fn handbook(d: f64, tpi: f64) -> Thread {
    find(Series::Handbook, d, tpi).unwrap()
}

fn line(t: Thread, class: Class, drill: f64) -> tap_drills::Drill {
    t.drills(class)
        .unwrap()
        .into_iter()
        .find(|x| x.diameter == drill)
        .unwrap()
}

/// The cells kept as printed, each with the rule's value beside it, in both tables.
#[test]
fn kept_cells_by_name() {
    for class in [Class::B1And2B, Class::B3] {
        let d = line(handbook(0.19, 24.0), class, 0.154);
        assert_eq!(d.percent_of_thread, Some(66));
        assert_eq!(d.kept_as_printed[0].rule, 67.0);
        let d = line(handbook(0.216, 24.0), class, 0.1719);
        assert_eq!(d.percent_of_thread, Some(82));
        assert_eq!(d.kept_as_printed[0].rule, 81.0);
        assert_eq!(d.fraction.as_deref(), Some("11/64"));
        let d = line(handbook(0.099, 48.0), class, 0.081);
        assert_eq!(
            (d.probable_hole, d.percent_at_probable_hole),
            (Some(0.0829), Some(60))
        );
        assert_eq!(
            d.kept_as_printed[0].quantity,
            Quantity::PercentAtProbableHole
        );
        assert_eq!(d.kept_as_printed[0].rule, 59.0);
        let d = line(handbook(0.875, 16.0), class, 0.8125);
        assert_eq!(
            (
                d.probable_oversize,
                d.probable_hole,
                d.percent_at_probable_hole
            ),
            (Some(0.0053), Some(0.8178), Some(70))
        );
        assert_eq!(d.kept_as_printed[0].rule, 0.0052);
        assert_eq!(probable_hole(0.8125).unwrap(), Some(0.8177));
        for drill in [0.8594, 0.875] {
            assert_eq!(
                line(handbook(1.0, 8.0), class, drill).probable_oversize,
                Some(0.0059)
            );
        }
        assert_eq!(
            line(handbook(1.125, 7.0), class, 0.9688).probable_oversize,
            Some(0.0062)
        );
    }
    assert_eq!(KEPT_AS_PRINTED.len(), 7);
    // Every kept cell is used, on both tables' lines of its thread and drill.
    let mut used = 0;
    for t in Series::Handbook.threads() {
        for c in t.classes() {
            used += t
                .drills(c)
                .unwrap()
                .iter()
                .map(|d| d.kept_as_printed.len())
                .sum::<usize>();
        }
    }
    assert_eq!(used, 14);
}

/// The oversize and the hole: by the step table, to 1-1/8-16 in the tables' order. The 1969 text layer, lines
/// 17961 to 17965: "16 UN ... 1.0625 77 .0074 1.0699 68", then "18 UNEF ... 1.0625 87" and "1.0781 65" with no
/// oversize or hole.
#[test]
fn the_hole_columns_end_at_one_and_an_eighth_16() {
    let d = line(handbook(1.125, 16.0), Class::B1And2B, 1.0625);
    assert_eq!(
        (
            d.percent_of_thread,
            d.probable_oversize,
            d.probable_hole,
            d.percent_at_probable_hole
        ),
        (Some(77), Some(0.0074), Some(1.0699), Some(68))
    );
    let d = line(handbook(1.125, 18.0), Class::B1And2B, 1.0625);
    assert_eq!(
        (d.percent_of_thread, d.probable_oversize, d.probable_hole),
        (Some(87), None, None)
    );
    let d = line(handbook(1.125, 18.0), Class::B1And2B, 1.0781);
    assert_eq!(
        (d.percent_of_thread, d.probable_hole, d.fraction.as_deref()),
        (Some(65), None, Some("1-5/64"))
    );
    // The 1969 text layer, the first line of table A3.1 (text line 17518): ".0465 83 0.0015 0.0480 74".
    let d = line(handbook(0.06, 80.0), Class::B1And2B, 0.0465);
    assert_eq!(
        (
            d.percent_of_thread,
            d.probable_oversize,
            d.probable_hole,
            d.percent_at_probable_hole
        ),
        (Some(83), Some(0.0015), Some(0.048), Some(74))
    );
    assert_eq!(d.diameter_mm, 1.1811);
    assert_eq!(d.fraction, None);
    // The three lines only the 1991 reading has, found without a hole.
    for (d, n, drill) in [
        (0.4375, 16.0, 0.375),
        (0.5, 12.0, 0.4219),
        (0.5625, 16.0, 0.5),
    ] {
        let x = line(handbook(d, n), Class::B3, drill);
        assert_eq!(
            (x.probable_hole, x.editions),
            (None, Some(Editions::Only1991))
        );
    }
    assert_eq!(probable_oversize(0.0625).unwrap(), Some(0.0015));
    assert_eq!(probable_oversize(0.0626).unwrap(), Some(0.0017));
    assert_eq!(probable_oversize(1.0625).unwrap(), Some(0.0074));
    assert_eq!(probable_oversize(1.0626).unwrap(), None);
    assert_eq!(probable_hole(0.081).unwrap(), Some(0.0829));
}

/// The percentage of thread: 100 per cent is 1.299038 p on the diameter, and the handbook rounds half up.
#[test]
fn percent_of_thread_arithmetic() {
    let v = percent_of_thread(0.19, 0.154, 1.0 / 24.0).unwrap();
    assert!((v - 66.51).abs() < 0.01);
    assert!(matches!(
        failure(&percent_of_thread(1.0, 1.0, 0.1)),
        Some(ThreadFailure::Invalid { .. })
    ));
    // 1/4-20, drill #7 (.201): (0.25 - 0.201) / 0.0649519 = 75.4
    assert_eq!(
        line(handbook(0.25, 20.0), Class::B1And2B, 0.201).percent_of_thread,
        Some(75)
    );
}

#[test]
fn names_and_api() {
    for s in Series::ALL {
        assert_eq!(Series::from_name(s.name()), Some(s));
        assert_eq!(s.to_string(), s.name());
    }
    for c in Class::ALL {
        assert_eq!(Class::from_name(c.name()), Some(c));
        assert_eq!(c.side(), Side::Internal);
        assert_eq!(c.to_string(), c.name());
    }
    assert_eq!(Class::from_name("2B"), Some(Class::B1And2B));
    assert_eq!(Series::Handbook.unit(), Unit::Inch);
    assert_eq!(Series::Rp.iso_table(), Some(6));
    let u = unified::find(0.25, 20.0).unwrap();
    let h = Thread::new(Series::Handbook, Of::Unified(u)).unwrap();
    assert_eq!(h.classes(), [Class::B1And2B, Class::B3]);
    assert!(matches!(
        failure(&h.drills(Class::Iso)),
        Some(ThreadFailure::NotFound { .. })
    ));
    let b = h.basic().unwrap();
    assert_eq!((b.unit, b.major, b.tpi), (Unit::Inch, 0.25, Some(20.0)));
    let iso_t = Thread::from_designation("M8x1").unwrap();
    assert_eq!(
        (iso_t.series(), iso_t.to_string()),
        (Series::MetricFine, "M8x1".to_string())
    );
    assert!(matches!(
        failure(&iso_t.drills(Class::B3)),
        Some(ThreadFailure::NotFound { .. })
    ));
    assert_eq!(
        Thread::from_designation("1-1/16-12 UN").unwrap().series(),
        Series::Handbook
    );
    assert!(Thread::from_designation("M60").is_err());
    assert!(Thread::from_designation("MJ6x1").is_err());
    assert!(Thread::from_designation("1/2 NPT").is_err());
    let m = metric::find_in(metric::Series::Coarse, 64.0, 6.0).unwrap();
    assert!(Thread::new(Series::MetricCoarse, Of::Metric(m)).is_none());
    assert!(Thread::new(Series::Unc, Of::Metric(m)).is_none());
    // A thread in only one table: the drills of the other are NotFound.
    let one = Series::Handbook
        .threads()
        .into_iter()
        .find(|t| t.classes().len() == 1)
        .unwrap();
    let other = if one.classes()[0] == Class::B3 {
        Class::B1And2B
    } else {
        Class::B3
    };
    assert!(matches!(
        failure(&one.drills(other)),
        Some(ThreadFailure::NotFound { .. })
    ));
}

// ---------------------------------------------------------------------------------------------------------------
// Hostile input
// ---------------------------------------------------------------------------------------------------------------

fn finite_drill(d: &tap_drills::Drill) {
    assert!(d.diameter.is_finite() && d.diameter > 0.0);
    assert!(d.diameter_mm.is_finite());
    for v in [d.probable_oversize, d.probable_hole, d.probable_hole_mm]
        .into_iter()
        .flatten()
    {
        assert!(v.is_finite());
    }
}

#[test]
fn hostile_input_never_panics() {
    let mut answered = 0;
    for a in HOSTILE_F64 {
        if let Ok(v) = probable_oversize(a) {
            assert!(v.is_none_or(f64::is_finite));
        }
        if let Ok(v) = probable_hole(a) {
            assert!(v.is_none_or(f64::is_finite));
        }
        for b in HOSTILE_F64 {
            if let Ok(v) = iso_metric_drill(a, b) {
                assert!(v.is_finite());
                answered += 1;
            }
            for s in Series::ALL {
                if let Ok(t) = find(s, a, b) {
                    for c in Class::ALL {
                        if let Ok(ds) = t.drills(c) {
                            ds.iter().for_each(finite_drill);
                        }
                        if let Ok(ds) = t.drills_by_rule(c) {
                            ds.iter().for_each(finite_drill);
                        }
                    }
                }
            }
            for c in HOSTILE_F64 {
                if let Ok(v) = percent_of_thread(a, b, c) {
                    assert!(v.is_finite());
                }
            }
        }
    }
    assert!(answered > 0);
    assert!(matches!(
        failure(&iso_metric_drill(f64::NAN, 1.0)),
        Some(ThreadFailure::NotFinite { .. })
    ));
    assert!(matches!(
        failure(&find(Series::Handbook, -1.0, 20.0)),
        Some(ThreadFailure::OutOfRange { .. })
    ));
}

/// Every thread of every table through every class, and every thread of the other families offered to every
/// table.
#[test]
fn sweep_never_panics() {
    let mut drills = 0;
    for s in Series::ALL {
        for t in s.threads() {
            assert!(t.basic().unwrap().major.is_finite());
            for c in Class::ALL {
                match t.drills(c) {
                    Ok(ds) => {
                        drills += ds.len();
                        ds.iter().for_each(finite_drill);
                    }
                    Err(e) => assert!(matches!(
                        e.thread_failure(),
                        Some(ThreadFailure::NotFound { .. })
                    )),
                }
            }
        }
    }
    assert_eq!(drills, 198 + 719);
    let others: Vec<Of> = metric::all_threads()
        .into_iter()
        .map(Of::Metric)
        .chain(unified::all_threads().into_iter().map(Of::Unified))
        .chain(pipe::all_threads().into_iter().map(Of::Pipe))
        .collect();
    let mut tables = 0;
    for of in others {
        for s in Series::ALL {
            if let Some(t) = Thread::new(s, of) {
                tables += 1;
                assert!(!t.classes().is_empty());
            }
        }
    }
    assert_eq!(tables, 198 + 247);
    let mut d = 0.01;
    while d < 20000.0 {
        for p in [
            0.01, 0.2, 0.25, 0.5, 0.55, 0.75, 1.0, 1.25, 3.0, 7.95, 100.0,
        ] {
            let _ = iso_metric_drill(d, p);
            let _ = percent_of_thread(d, d * 0.8, p);
        }
        let _ = probable_hole(d);
        d *= 1.37;
    }
}

#[test]
fn hostile_text_never_panics() {
    for s in HOSTILE_TEXT {
        let _ = Series::from_name(s);
        let _ = Class::from_name(s);
        if let Ok(t) = Thread::from_designation(s) {
            assert!(!t.classes().is_empty(), "{s:?}");
        }
    }
    let long = "M".repeat(10_000);
    assert!(Thread::from_designation(&long).is_err());
}

/// The review's findings L1 and L2: a pitch below 1e-9 mm read as a pitch of 0, and absurd magnitudes were
/// answered with a confident number. Now refused, or no oversize where the handbook gives none.
#[test]
fn absurd_drill_input_is_refused() {
    assert!(matches!(
        failure(&iso_metric_drill(10.0, 1e-10)),
        Some(ThreadFailure::Invalid { .. })
    ));
    assert!(matches!(
        failure(&iso_metric_drill(10.0, 5e-10)),
        Some(ThreadFailure::Invalid { .. })
    ));
    assert!(matches!(
        failure(&iso_metric_drill(10.0, 1e-7)),
        Some(ThreadFailure::Invalid { .. })
    ));
    // no thread: 1 - 1.226869 x 0.82 < 0
    assert!(matches!(
        failure(&iso_metric_drill(1.0, 0.82)),
        Some(ThreadFailure::Invalid { .. })
    ));
    assert_eq!(iso_metric_drill(10.0, 1.5), Ok(8.5));
    assert!(matches!(
        failure(&percent_of_thread(10.0, 1e-9, 1.5)),
        Some(ThreadFailure::Invalid { .. })
    ));
    assert!(matches!(
        failure(&percent_of_thread(10.0, 9.0, 1e-9)),
        Some(ThreadFailure::Invalid { .. })
    ));
    assert!(matches!(
        failure(&percent_of_thread(1e-12, 5e-13, 1e-6)),
        Some(ThreadFailure::Invalid { .. })
    ));
    let full = 0.25 - tap_drills::FULL_THREAD / 20.0;
    assert!(percent_of_thread(0.25, full, 1.0 / 20.0).is_ok_and(|v| (v - 100.0).abs() < 1e-9));
    assert!(matches!(
        failure(&percent_of_thread(0.25, full - 1e-6, 1.0 / 20.0)),
        Some(ThreadFailure::Invalid { .. })
    ));
    assert_eq!(probable_oversize(1e-9), Ok(None));
    assert_eq!(probable_hole(1e-9), Ok(None));
    assert_eq!(probable_oversize(0.0465), Ok(Some(0.0015)));
    assert_eq!(probable_oversize(0.0464), Ok(None));
}

/// The values the database's rule gives for the three handbook lines that no edition prints with a hole
/// (`all/rule-predictions.csv`, module `rule_tapdrills`: the probable oversize, and the probable hole in inches and
/// millimetres with the percentage of thread at it, of each). `Thread::drills_by_rule` gives every one exactly;
/// `Thread::drills` leaves those lines without a hole, and every other line is the same through both.
#[test]
fn predictions_beyond_the_tables() {
    let table = read_csv("all/rule-predictions.csv");
    let mut n = 0;
    for r in table
        .records
        .iter()
        .filter(|r| table.cell(r, "module") == "rule_tapdrills")
    {
        let cell = table.cell(r, "cell");
        let value = table.cell(r, "value");
        let (name, rest) = cell.split_once(" class 3B drill ").unwrap();
        let (drill, what) = rest.split_once(" in: ").unwrap();
        let drill: f64 = drill.parse().unwrap();
        let (size, tpi) = name.rsplit_once('-').unwrap();
        let inches =
            f64::from(crate::threads::num::parse_fraction(size, 10_000).unwrap()) / 10_000.0;
        let t = handbook(inches, tpi.parse().unwrap());
        let as_read = line(t, Class::B3, drill);
        assert_eq!(
            (as_read.probable_oversize, as_read.probable_hole),
            (None, None),
            "{cell}"
        );
        let by_rule = t
            .drills_by_rule(Class::B3)
            .unwrap()
            .into_iter()
            .find(|x| x.diameter == drill)
            .unwrap();
        assert!(by_rule.kept_as_printed.is_empty(), "{cell}");
        match (table.cell(r, "table"), what) {
            ("tapdrills_h28_oversize", "probable oversize") => {
                assert_eq!(
                    by_rule.probable_oversize,
                    Some(value.parse().unwrap()),
                    "{cell}"
                );
                assert_eq!(
                    probable_oversize(drill).unwrap(),
                    by_rule.probable_oversize,
                    "{cell}"
                );
            }
            ("tapdrills_h28_hole", "probable hole") => {
                let (inches, rest) = value.split_once(" in (").unwrap();
                let (mm, pct) = rest
                    .split_once(" mm), percent of thread at the probable hole ")
                    .unwrap();
                assert_eq!(
                    by_rule.probable_hole,
                    Some(inches.parse().unwrap()),
                    "{cell}"
                );
                assert_eq!(
                    probable_hole(drill).unwrap(),
                    by_rule.probable_hole,
                    "{cell}"
                );
                assert_eq!(
                    by_rule.probable_hole_mm,
                    Some(mm.parse().unwrap()),
                    "{cell}"
                );
                assert_eq!(
                    by_rule.percent_at_probable_hole,
                    Some(pct.parse().unwrap()),
                    "{cell}"
                );
            }
            other => panic!("unknown prediction {other:?}"),
        }
        n += 1;
    }
    assert_eq!(n, 6);
    let mut same = 0;
    for t in Series::Handbook.threads() {
        for c in t.classes() {
            let (read, rule) = (t.drills(c).unwrap(), t.drills_by_rule(c).unwrap());
            assert_eq!(read.len(), rule.len());
            for (a, b) in read.iter().zip(&rule) {
                if a == b {
                    same += 1;
                } else {
                    assert!(
                        a.probable_hole.is_none() && b.probable_hole.is_some(),
                        "{t} {c}"
                    );
                }
            }
        }
    }
    assert_eq!(
        same,
        HANDBOOK
            .iter()
            .map(|h| h.table_a3_1.len() + h.table_a3_2.len())
            .sum::<usize>()
            - 3
    );
}

/// The basic numbers of every thread of every table: the handbook's in inches with the pitch 1/n, the ISO 2306
/// inch threads in millimetres with the pitch 25.4/n, the metric threads with their own pitch, the pipe threads
/// with 25.4/n.
#[test]
fn basic_numbers_of_every_table() {
    let mut n = 0;
    for s in Series::ALL {
        for t in s.threads() {
            let b = t.basic().unwrap();
            match (s, b.tpi) {
                (Series::Handbook, Some(tpi)) => {
                    assert_eq!((b.unit, b.pitch), (Unit::Inch, 1.0 / tpi), "{t}");
                }
                (Series::MetricCoarse | Series::MetricFine, None) => {
                    assert_eq!(b.unit, Unit::Millimetre, "{t}");
                    assert!(b.pitch > 0.0 && b.pitch < b.major, "{t}");
                }
                (_, Some(tpi)) => {
                    assert_eq!((b.unit, b.pitch), (Unit::Millimetre, 25.4 / tpi), "{t}");
                }
                _ => panic!("{t}: no threads per inch"),
            }
            n += 1;
        }
    }
    assert!(n > 300, "{n}");
    let b = handbook(0.25, 20.0).basic().unwrap();
    assert_eq!((b.major, b.pitch, b.tpi), (0.25, 0.05, Some(20.0)));
    let m = Thread::from_designation("M8x1").unwrap().basic().unwrap();
    assert_eq!((m.major, m.pitch, m.tpi), (8.0, 1.0, None));
}

/// The accepted ranges end at `MAX_DIAMETER`: at the bound a number is accepted, just beyond it is `OutOfRange`.
#[test]
fn the_accepted_ranges_end_at_their_bounds() {
    let max = 10_000.0; // the documented bound, as a number
    assert_eq!(tap_drills::MAX_DIAMETER, max);
    assert!(iso_metric_drill(max, 6.0).is_ok());
    assert!(matches!(
        failure(&iso_metric_drill(max + 1e-9, 6.0)),
        Some(ThreadFailure::OutOfRange { .. })
    ));
    assert!(matches!(
        failure(&iso_metric_drill(8.0, max + 1e-9)),
        Some(ThreadFailure::OutOfRange { .. })
    ));
    // (a handbook thread's diameter is refused above 1000 in by the unified family first)
    assert!(!matches!(
        failure(&find(Series::MetricCoarse, max, 6.0)),
        Some(ThreadFailure::OutOfRange { .. })
    ));
    assert!(matches!(
        failure(&find(Series::MetricCoarse, max + 1e-9, 6.0)),
        Some(ThreadFailure::OutOfRange { .. })
    ));
    assert!(matches!(
        failure(&find(Series::Handbook, 1000.0 + 1e-9, 4.0)),
        Some(ThreadFailure::OutOfRange { .. })
    ));
    assert!(percent_of_thread(max, max - 1.0, 1.0).is_ok());
    assert!(matches!(
        failure(&percent_of_thread(max + 1e-9, 1.0, 1.0)),
        Some(ThreadFailure::OutOfRange { .. })
    ));
    assert!(probable_oversize(max).unwrap().is_none());
    assert!(matches!(
        failure(&probable_oversize(max + 1e-9)),
        Some(ThreadFailure::OutOfRange { .. })
    ));
}

/// The one drill a tapped hole takes (`catalogue::Thread::default_tap_drill`), millimetres:
///
/// - the handbook's table A3.1 (classes 1B and 2B) drill that leaves nearest 75 per cent of thread: 1/4-20 UNC has
///   0.1960 (83), 0.1990 (79), No. 7 0.2010 (75), 0.2031 (72), 0.2040 (71) and 0.2055 (69), so No. 7, 5.1054 mm;
///   1/4-28 UNF has No. 3 0.2130 (80) and 7/32 0.2188 (67), so No. 3, 5.4102 mm;
/// - ISO 2306's drill from its tables: M8 6.8; Rp 1/2 18.5 (table 6), which an R 1/2 takes too;
/// - ISO 2306's rule, D less the pitch rounded to 0.1 mm, for another ISO metric size: M60 (beyond table 1's 56 mm)
///   60 - 5.5 = 54.5, M7x0.9 7 - 0.9 = 6.1, M8.5x1 7.5;
/// - the Pg rule's drill for a Pg thread;
/// - else the internal thread's minor diameter to 0.001 mm: Tr 40x7 D1 = 40 - 7 = 33; `MJ6x1` 6 - 0.974279 = 5.026; a
///   taper thread's at its small end, its thread length in from the gauge plane: 1/2 NPT E1 - h - L2/16 = 0.77843 -
///   0.8/14 - 0.5337/16 in = 17.4734 mm, 17.473; Rc 1/2 d1 - 13.2/16 = 18.631 - 0.825 = 17.806 (ISO 7-1's useful
///   thread).
#[test]
fn the_default_tap_drill() {
    use crate::threads::catalogue;
    let drill = |d: &str| {
        let t = catalogue::find(d).unwrap_or_else(|e| panic!("{d}: {e}"));
        t.default_tap_drill().unwrap_or_else(|e| panic!("{d}: {e}"))
    };
    for (d, want) in [
        ("1/4-20 UNC", 5.1054),
        ("1/4-28 UNF", 5.4102),
        ("M8", 6.8),
        ("Rp 1/2", 18.5),
        ("R 1/2", 18.5),
        ("M60", 54.5),
        ("M7x0.9", 6.1),
        ("M8.5x1", 7.5),
        ("Tr 40x7", 33.0),
        ("MJ6x1", 5.026),
        ("1/2 NPT", 17.473),
        ("Rc 1/2", 17.806),
    ] {
        assert_eq!(drill(d), want, "{d}");
    }
    let pg = catalogue::find("PG 7").unwrap().tap_drill().unwrap();
    assert_eq!(pg.len(), 1);
    assert_eq!(drill("PG 7"), pg[0].diameter_mm);
    // Every catalogue thread has one, above zero and below its major diameter.
    for t in catalogue::all() {
        let d = t.default_tap_drill().unwrap_or_else(|e| panic!("{t}: {e}"));
        let major = t.dimensions_mm().unwrap().major;
        assert!(d > 0.0 && d < major, "{t}: {d}");
    }
}
