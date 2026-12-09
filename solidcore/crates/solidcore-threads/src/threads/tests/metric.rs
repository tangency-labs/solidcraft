//! The metric family against the database: every row of `all/limits-metric.csv`, the ISO metric and MJ rows of
//! `catalogue/threads.csv`, every cell of the three ISO 965-1 tables of `all/tables-all.csv` and every exception
//! of `all/rule-exceptions.csv`, the places where the database was corrected to its sources, the standards' own
//! worked examples, and hostile input to every public function.

use std::collections::HashMap;

use super::common::{
    self, compare, failure, read_csv, Comparison, Covered, Table, HOSTILE_F64, HOSTILE_TEXT,
    HOSTILE_U64,
};
use crate::math::det;
use crate::threads::metric::iso965::{
    self, Position, Tolerance, CREST_STEP_OFFSETS, DEVIATIONS_KEPT_AS_PRINTED, PITCHES,
    PITCH_STEP_OFFSETS, PITCH_TOLERANCE_ROWS, RESTORED_BY_THE_STEP,
};
use crate::threads::metric::oracle;
use crate::threads::metric::{self, Class, Profile, Series, Thread, TolerancesFrom};
use crate::threads::num::{self, R40Tie};
use crate::threads::{Provenance, RestsOn, Side, ThreadFailure};

/// Every record and every column of `all/limits-metric.csv`: the numbers exactly, the text columns (family,
/// series, designation, class, side, note) exactly, and `tolerances_from` through `Provenance` (from the evidence
/// about the cells of the pitch diameter tables, `iso965::pitch_tolerance_standing`).
#[test]
fn limits_file_every_row() {
    let table = read_csv("all/limits-metric.csv");
    let rows = oracle::limits_file_rows().unwrap();
    let covered = compare(
        &table,
        &rows,
        &Comparison {
            selects: &|_, _| true,
            key_columns: &["family_id", "series", "designation", "class"],
            not_compared: &[],
            in_order: true,
        },
    );
    assert_eq!(
        covered,
        Covered {
            rows: 9298,
            cells: 9298 * 14
        }
    );
}

const ITEMS: [&str; 3] = ["ISO metric coarse (M)", "ISO metric fine (M)", "MJ"];

fn is_metric(t: &Table, r: &[String]) -> bool {
    ITEMS.contains(&t.cell(r, "item"))
}

/// The catalogue's metric items are exactly those of `oracle::CATALOGUE_ITEMS`, in the shared group.
#[test]
fn catalogue_selection_is_the_metric_items() {
    let table = read_csv("catalogue/threads.csv");
    let items: Vec<&str> = oracle::CATALOGUE_ITEMS.iter().map(|(i, _)| *i).collect();
    assert_eq!(items, ITEMS);
    let mut n = 0;
    for r in &table.records {
        if is_metric(&table, r) {
            n += 1;
            assert_eq!(table.cell(r, "group"), oracle::CATALOGUE_GROUP);
            assert!(matches!(
                table.cell(r, "source_family"),
                "iso_metric_small" | "iso_metric_large" | "controlled_root"
            ));
        }
    }
    assert_eq!(n, 431);
}

/// The ISO metric and MJ rows of `catalogue/threads.csv` (items `ISO metric coarse (M)`, `ISO metric fine (M)`
/// and `MJ`), in the catalogue's order.
#[test]
fn catalogue_metric_rows() {
    let table = read_csv("catalogue/threads.csv");
    let rows = oracle::catalogue_rows().unwrap();
    let covered = compare(
        &table,
        &rows,
        &Comparison {
            selects: &is_metric,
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
            rows: 431,
            cells: 431 * 23
        }
    );
    // 40 coarse, 312 fine, 48 + 31 MJ, as RULES.md counts them (series_iso_metric_coarse, _fine, series_mj_*).
    let counts: Vec<usize> = Series::ALL.iter().map(|s| s.threads().len()).collect();
    assert_eq!(counts, vec![40, 312, 48, 31]);
}

// ---------------------------------------------------------------------------------------------------------------
// The ISO 965-1 tables, cell by cell
// ---------------------------------------------------------------------------------------------------------------

/// The rows of one table of `all/tables-all.csv`, each as its columns.
fn table_rows(name: &str) -> Vec<HashMap<String, String>> {
    let t = read_csv("all/tables-all.csv");
    t.records
        .iter()
        .filter(|r| t.cell(r, "family_id") == "fit_classes" && t.cell(r, "table") == name)
        .map(|r| {
            t.cell(r, "row")
                .split(" | ")
                .map(|part| {
                    let (k, v) = part.split_once(':').unwrap();
                    (k.trim().to_string(), v.trim().to_string())
                })
                .collect()
        })
        .collect()
}

fn num(v: &str) -> Option<f64> {
    if v == "None" || v.is_empty() {
        None
    } else {
        Some(v.parse().unwrap())
    }
}

fn hundredths(v: &str) -> u32 {
    (v.parse::<f64>().unwrap() * 100.0).round() as u32
}

/// The evidence about the cells of tables 4 and 5 is the database's, cell by cell: a cell stands on the standard
/// when the table's column "values on a primary source" names it, on two publishers when "values two publishers
/// print alike" names it, and on one page otherwise (`build_limits.metric_rows`, `standing`). Every cell of every
/// row, and the deviations and crest tolerances all "confirmed" (so only the pitch diameter tolerance decides a
/// row's standing). Counts pinned: 135 cells on the standard, 338 on two publishers, 28 on one page (501 in all).
#[test]
fn where_each_pitch_tolerance_stands() {
    let named = |text: &str, t: Tolerance, g: u8| {
        text.split("; ").any(|w| w == format!("{} {g}", t.symbol()))
    };
    let (mut standard, mut two, mut one) = (0, 0, 0);
    for r in table_rows("iso965_pitch_diameter_tolerances") {
        let range = (
            hundredths(&r["diameter over mm"]),
            hundredths(&r["up to mm"]),
        );
        let p = hundredths(&r["pitch mm"]) as u16;
        let (primary, alike) = (
            &r["values on a primary source"],
            &r["values two publishers print alike"],
        );
        for (side, t) in [
            (Side::Internal, Tolerance::PitchInternal),
            (Side::External, Tolerance::PitchExternal),
        ] {
            for g in 3..=9 {
                let got = iso965::pitch_tolerance_standing(range, p, side, g);
                if iso965::row_pitch_tolerance(range, p, side, g).is_none() {
                    assert_eq!(got, None, "{range:?} {p} {t:?} {g}");
                    continue;
                }
                let want = if named(primary, t, g) {
                    standard += 1;
                    Provenance::Standard
                } else if named(alike, t, g) {
                    two += 1;
                    Provenance::TwoPublishers(RestsOn::PitchDiameterTolerance)
                } else {
                    one += 1;
                    Provenance::ReferencePage(RestsOn::PitchDiameterTolerance)
                };
                assert_eq!(
                    got,
                    Some(want),
                    "{range:?} pitch {p}: {} grade {g}",
                    t.symbol()
                );
            }
        }
    }
    assert_eq!((standard, two, one), (135, 338, 28));
    // a name in the evidence that is no cell of the tables would be dead weight
    for (cells, what) in [
        (&iso965::PITCH_TOLERANCES_ON_THE_STANDARD[..], "standard"),
        (
            &iso965::PITCH_TOLERANCES_ON_ONE_REFERENCE_PAGE[..],
            "one page",
        ),
    ] {
        for &(over, p, internal, external) in cells {
            let &(_, up_to, _) = PITCH_TOLERANCE_ROWS.iter().find(|r| r.0 == over).unwrap();
            for (side, grades) in [(Side::Internal, internal), (Side::External, external)] {
                for &g in grades {
                    assert!(
                        iso965::row_pitch_tolerance((over, up_to), p, side, g).is_some(),
                        "{what}: {over} {p} {g}"
                    );
                }
            }
        }
    }
    for r in table_rows("iso965_fundamental_deviations") {
        assert!(r["check"].starts_with("confirmed"), "{r:?}");
    }
    for r in table_rows("iso965_crest_tolerances") {
        assert!(r["check"].contains("Td confirmed"), "{r:?}");
    }
}

/// The standing of every row of the limits file, by value (`build_limits.main` prints the same three counts), and
/// through the catalogue: `catalogue::Thread::limits` passes the metric provenance on. A value the rule gives
/// stands on no page.
#[test]
fn standing_of_the_rows() {
    let table = read_csv("all/limits-metric.csv");
    let mut by_value: HashMap<String, usize> = HashMap::new();
    let mut seen: HashMap<String, Option<crate::threads::catalogue::Thread>> = HashMap::new();
    let mut through = 0;
    for r in &table.records {
        let v = table.cell(r, "tolerances_from");
        *by_value.entry(v.to_string()).or_default() += 1;
        let des = table.cell(r, "designation");
        let t = *seen
            .entry(des.to_string())
            .or_insert_with(|| crate::threads::catalogue::find(des).ok());
        let Some(t) = t else { continue };
        let Some(c) = t
            .classes()
            .into_iter()
            .find(|c| c.name() == table.cell(r, "class"))
        else {
            continue;
        };
        assert_eq!(
            t.limits(c).unwrap().provenance,
            Provenance::from_csv(v),
            "{des} {}",
            table.cell(r, "class")
        );
        through += 1;
    }
    assert_eq!(by_value["standard"], 1106);
    assert_eq!(by_value["two publishers: pitch diameter tolerance"], 7603);
    assert_eq!(by_value["reference page: pitch diameter tolerance"], 589);
    assert_eq!(by_value.len(), 3);
    assert_eq!(through, 9298);
    let off_the_tables =
        metric::limits(Profile::M, 10.0, 0.9, Class::from_name("6g").unwrap()).unwrap();
    assert_eq!(
        (off_the_tables.tolerances_from, off_the_tables.provenance),
        (TolerancesFrom::Rule, None)
    );
}

/// The rule and the stored exceptions regenerate every cell of the three ISO 965-1 tables as the database holds
/// them (`tables-all.csv`, family `fit_classes`): every value, and every empty cell, of every row, with no row
/// more or less.
#[test]
fn tables_are_regenerated_cell_by_cell() {
    let mut cells = 0;
    let mut empties = 0;
    let mut check = |what: String, stored: Option<f64>, made: Option<f64>| {
        assert_eq!(stored, made, "{what}");
        if stored.is_some() {
            cells += 1;
        } else {
            empties += 1;
        }
    };

    // Table 1.
    let dev = table_rows("iso965_fundamental_deviations");
    assert_eq!(
        dev.iter()
            .map(|r| hundredths(&r["pitch mm"]) as u16)
            .collect::<Vec<_>>(),
        PITCHES
    );
    for r in &dev {
        let p = num(&r["pitch mm"]).unwrap();
        for (col, pos) in [
            ("EI for G", Position::InternalG),
            ("EI for H", Position::InternalH),
            ("es for e", Position::ExternalE),
            ("es for f", Position::ExternalF),
            ("es for g", Position::ExternalG),
            ("es for h", Position::ExternalH),
        ] {
            check(
                format!("pitch {p}: {col}"),
                num(&r[col]),
                iso965::table_deviation(p, pos),
            );
        }
    }

    // Tables 2 and 3.
    let crest = table_rows("iso965_crest_tolerances");
    assert_eq!(
        crest
            .iter()
            .map(|r| hundredths(&r["pitch mm"]) as u16)
            .collect::<Vec<_>>(),
        PITCHES
    );
    for r in &crest {
        let p = num(&r["pitch mm"]).unwrap();
        for (side, t) in [
            (Side::External, Tolerance::MajorExternal),
            (Side::Internal, Tolerance::MinorInternal),
        ] {
            for g in 3..=9 {
                let col = oracle::column(t, g);
                let stored = r.get(&col).and_then(|v| num(v));
                if r.contains_key(&col) || stored.is_some() {
                    check(
                        format!("pitch {p}: {col}"),
                        stored,
                        iso965::table_crest_tolerance(p, side, g),
                    );
                } else {
                    assert_eq!(
                        iso965::table_crest_tolerance(p, side, g),
                        None,
                        "pitch {p}: {col}"
                    );
                }
            }
        }
    }

    // Tables 4 and 5.
    let pd = table_rows("iso965_pitch_diameter_tolerances");
    let rows: Vec<(u32, u32, u16)> = pd
        .iter()
        .map(|r| {
            (
                hundredths(&r["diameter over mm"]),
                hundredths(&r["up to mm"]),
                hundredths(&r["pitch mm"]) as u16,
            )
        })
        .collect();
    let ours: Vec<(u32, u32, u16)> = PITCH_TOLERANCE_ROWS
        .iter()
        .flat_map(|&(lo, hi, ps)| ps.iter().map(move |&p| (lo, hi, p)))
        .collect();
    assert_eq!(rows, ours);
    for (r, &(lo, hi, p)) in pd.iter().zip(&rows) {
        for (side, t) in [
            (Side::Internal, Tolerance::PitchInternal),
            (Side::External, Tolerance::PitchExternal),
        ] {
            for g in 3..=9 {
                let col = oracle::column(t, g);
                let made = iso965::row_pitch_tolerance((lo, hi), p, side, g);
                match r.get(&col) {
                    Some(v) => check(format!("{lo}-{hi} pitch {p}: {col}"), num(v), made),
                    None => assert_eq!(made, None, "{lo}-{hi} pitch {p}: {col}"),
                }
            }
        }
    }
    assert_eq!(
        cells,
        141 + 171 + 501,
        "cells (RULES.md: 141, 171 and 501 stored)"
    );
    assert_eq!(empties, 9 + 29 + 63);
}

fn exception_cell(cell: &str) -> (Option<(u32, u32)>, u16, String) {
    // "pitch 0.45 mm, es for f" or "2.8 to 5.6 mm, pitch 0.5 mm, TD2 grade 4"
    let parts: Vec<&str> = cell.split(", ").collect();
    let mm = |s: &str| (s.trim_end_matches(" mm").parse::<f64>().unwrap() * 100.0).round() as u32;
    if parts.len() == 3 {
        let (lo, hi) = parts[0].trim_end_matches(" mm").split_once(" to ").unwrap();
        (
            Some((mm(lo), mm(hi))),
            mm(parts[1].trim_start_matches("pitch ")) as u16,
            parts[2].to_string(),
        )
    } else {
        (
            None,
            mm(parts[0].trim_start_matches("pitch ")) as u16,
            parts[1].to_string(),
        )
    }
}

/// Every exception `all/rule-exceptions.csv` lists for `rule_iso965` (16 deviations, 17 crest cells, 33 pitch
/// diameter cells): the table gives the printed value and the rule, without the exceptions, the rule's value. The
/// exceptions are written as [`DEVIATIONS_KEPT_AS_PRINTED`], [`CREST_STEP_OFFSETS`] and [`PITCH_STEP_OFFSETS`].
#[test]
fn exceptions_are_those_of_rule_exceptions_csv() {
    let t = read_csv("all/rule-exceptions.csv");
    let mut n = [0; 3];
    for r in t
        .records
        .iter()
        .filter(|r| t.cell(r, "module") == "rule_iso965")
    {
        let (range, pitch, col) = exception_cell(t.cell(r, "cell"));
        let printed: f64 = t.cell(r, "printed").parse().unwrap();
        let rule: f64 = t.cell(r, "rule_gives").parse().unwrap();
        let p = f64::from(pitch) / 100.0;
        let (table, by_rule) = match t.cell(r, "table") {
            "iso965_fundamental_deviations" => {
                n[0] += 1;
                let pos = Position::from_letter(col.chars().last().unwrap()).unwrap();
                let e = DEVIATIONS_KEPT_AS_PRINTED
                    .iter()
                    .find(|e| e.pitch == pitch && e.position == pos)
                    .unwrap();
                assert_eq!((e.printed, e.rule), (printed, rule), "{col}");
                (
                    iso965::table_deviation(p, pos),
                    iso965::rule_deviation(p, pos).ok(),
                )
            }
            "iso965_crest_tolerances" => {
                n[1] += 1;
                let g: u8 = col[col.len() - 1..].parse().unwrap();
                let side = if col.starts_with("TD1") {
                    Side::Internal
                } else {
                    Side::External
                };
                (
                    iso965::table_crest_tolerance(p, side, g),
                    iso965::rule_crest_tolerance(p, side, g).ok(),
                )
            }
            _ => {
                n[2] += 1;
                let g: u8 = col[col.len() - 1..].parse().unwrap();
                let side = if col.starts_with("TD2") {
                    Side::Internal
                } else {
                    Side::External
                };
                let range = range.unwrap();
                let mid = (f64::from(range.0) + f64::from(range.1)) / 200.0;
                (
                    iso965::row_pitch_tolerance(range, pitch, side, g),
                    iso965::rule_pitch_tolerance(mid, p, side, g).ok(),
                )
            }
        };
        assert_eq!(
            (table, by_rule),
            (Some(printed), Some(rule)),
            "{}",
            t.cell(r, "cell")
        );
    }
    assert_eq!(n, [16, 17, 33]);
    assert_eq!(DEVIATIONS_KEPT_AS_PRINTED.len(), 16);
}

/// Away from the exceptions the table is the rule: every cell of every row equals the rule's value but the 66
/// cells of the exceptions.
#[test]
fn the_tables_are_the_rule_but_the_exceptions() {
    let mut differ = 0;
    for &q in &PITCHES {
        let p = f64::from(q) / 100.0;
        for pos in Position::ALL {
            if let Some(v) = iso965::table_deviation(p, pos) {
                differ += usize::from(iso965::rule_deviation(p, pos).unwrap() != v);
            }
        }
        for side in [Side::Internal, Side::External] {
            for g in 3..=9 {
                if let Some(v) = iso965::table_crest_tolerance(p, side, g) {
                    differ += usize::from(iso965::rule_crest_tolerance(p, side, g).unwrap() != v);
                }
            }
        }
    }
    for &(lo, hi, ps) in &PITCH_TOLERANCE_ROWS {
        for &q in ps {
            for side in [Side::Internal, Side::External] {
                for g in 3..=9 {
                    if let Some(v) = iso965::row_pitch_tolerance((lo, hi), q, side, g) {
                        let d = f64::from(hi) / 100.0;
                        differ += usize::from(
                            iso965::rule_pitch_tolerance(d, f64::from(q) / 100.0, side, g).unwrap()
                                != v,
                        );
                    }
                }
            }
        }
    }
    assert_eq!(differ, 66);
}

/// The values nearest a rounding boundary, by name: they decide the convention (RULES.md).
#[test]
fn boundary_cases_by_name() {
    // 180 to 355 mm pitch 3: T = 242.87 lies 0.014 per cent under the boundary 242.90 between 236 and 250; the rule
    // gives 236, the table prints 250 (a stored offset of one step).
    let raw = iso965::pitch_tolerance_grade_6(180.0, 355.0, 3.0).unwrap();
    let boundary = (236.0f64 * 250.0).sqrt();
    assert!(
        raw < boundary && (boundary - raw) / boundary < 0.0002,
        "{raw}"
    );
    assert_eq!(
        iso965::rule_pitch_tolerance(200.0, 3.0, Side::External, 6).unwrap(),
        236.0
    );
    assert_eq!(
        iso965::table_pitch_tolerance(200.0, 3.0, Side::External, 6),
        Some(250.0)
    );
    // Pitch 0.75 Td(6): 144.95, 0.025 per cent over the boundary 144.91 between 140 and 150; printed 140.
    let td = iso965::major_tolerance_grade_6(0.75).unwrap();
    assert!(td > (140.0f64 * 150.0).sqrt() && td < 145.0);
    assert_eq!(
        iso965::rule_crest_tolerance(0.75, Side::External, 6).unwrap(),
        150.0
    );
    assert_eq!(
        iso965::table_crest_tolerance(0.75, Side::External, 6),
        Some(140.0)
    );
    // Pitch 8, G: 15 + 88 = 103, just over the boundary 102.96 between 100 and 106; printed 100.
    assert_eq!(
        iso965::rule_deviation(8.0, Position::InternalG).unwrap(),
        106.0
    );
    assert_eq!(
        iso965::table_deviation(8.0, Position::InternalG),
        Some(100.0)
    );
    // The two cells the step between grades restores are the rule's values.
    for c in RESTORED_BY_THE_STEP {
        let side = if c.tolerance == Tolerance::PitchInternal {
            Side::Internal
        } else {
            Side::External
        };
        assert_eq!(
            iso965::row_pitch_tolerance(c.range, c.pitch, side, c.grade),
            Some(c.restored)
        );
    }
    assert_eq!(CREST_STEP_OFFSETS.len() + PITCH_STEP_OFFSETS.len(), 9);
}

/// Every value the rule rounds for a cell of the tables lies at least 0.014 per cent from an R40 boundary (the
/// row 180 to 355 mm pitch 3 is the nearest), so the last bit of `powf`, which may differ between platforms,
/// cannot move a cell.
#[test]
fn every_cell_is_far_from_a_boundary() {
    let margin = |x: f64| {
        let k = num::r40_step(x, R40Tie::Larger).unwrap();
        let v = |k: i32| num::r40_value(k).unwrap();
        let (lo, hi) = ((v(k - 1) * v(k)).sqrt(), (v(k) * v(k + 1)).sqrt());
        (x / lo - 1.0).min(1.0 - x / hi)
    };
    let mut least = f64::INFINITY;
    for &q in &PITCHES {
        let p = f64::from(q) / 100.0;
        for a in [15.0, 30.0, 50.0] {
            least = least.min(margin(a + 11.0 * p));
        }
        least = least.min(margin(iso965::major_tolerance_grade_6(p).unwrap()));
        least = least.min(margin(iso965::minor_tolerance_grade_6(p).unwrap()));
    }
    for &(lo, hi, ps) in &PITCH_TOLERANCE_ROWS {
        for &q in ps {
            least = least.min(margin(
                iso965::pitch_tolerance_grade_6(
                    f64::from(lo) / 100.0,
                    f64::from(hi) / 100.0,
                    f64::from(q) / 100.0,
                )
                .unwrap(),
            ));
        }
    }
    assert!(least > 1.3e-4 && least < 1.5e-4, "{least}");
}

// ---------------------------------------------------------------------------------------------------------------
// The sources' own numbers
// ---------------------------------------------------------------------------------------------------------------

/// FED-STD-H28/21B examples 1 and 2 (text lines 419 to 485): MJ 6.5 x 1, 4h6h and 4H5H.
#[test]
fn the_federal_worked_example() {
    let e = metric::limits(Profile::Mj, 6.5, 1.0, Class::from_name("4h6h").unwrap()).unwrap();
    let l = e.limits;
    assert_eq!(
        (l.major_max, l.major_min, l.pitch_max, l.pitch_min),
        (Some(6.5), Some(6.32), Some(5.85), Some(5.779))
    );
    assert_eq!((l.minor_max, l.minor_min), (Some(5.345), Some(5.214)));
    let i = metric::limits(Profile::Mj, 6.5, 1.0, Class::from_name("4H5H").unwrap()).unwrap();
    let l = i.limits;
    assert_eq!(
        (
            l.major_min,
            l.pitch_min,
            l.pitch_max,
            l.minor_min,
            l.minor_max
        ),
        (Some(6.5), Some(5.85), Some(5.945), Some(5.526), Some(5.716))
    );
    // 6.5 mm pitch 1 is a row of tables 4 and 5 (5.6 to 11.2 mm): the tolerances the example uses are the table's.
    assert_eq!(e.tolerances_from, TolerancesFrom::Tables);
    assert_eq!(
        (
            e.crest_tolerance,
            e.pitch_tolerance,
            i.pitch_tolerance,
            i.crest_tolerance
        ),
        (180.0, 71.0, 95.0, 190.0)
    );
}

/// ISO 965-2:1998's own limits (downloads/iso-previews/ISO-965-2-1998-sample-a.txt, tables 1 and 2): M10 6H
/// pitch 9.206 to 9.026, minor 8.676 to 8.376; M10 6g major 9.968 to 9.732, pitch 8.994 to 8.862 (the second
/// pitch column is read from table 2's line of M10).
#[test]
fn iso_965_2_limits() {
    let t = Thread::from_designation("M10").unwrap();
    let h = t.limits(Class::from_name("6H").unwrap()).unwrap().limits;
    assert_eq!(
        (h.pitch_max, h.pitch_min, h.minor_max, h.minor_min),
        (Some(9.206), Some(9.026), Some(8.676), Some(8.376))
    );
    let g = t.limits(Class::from_name("6g").unwrap()).unwrap().limits;
    assert_eq!(
        (g.major_max, g.major_min, g.pitch_max),
        (Some(9.968), Some(9.732), Some(8.994))
    );
    // M48 coarse, 6g: major 47.929 to 47.399, pitch max 44.681 (the 45 to 90 mm pitch 5 row, one step below the rule).
    let g = Thread::from_designation("M48")
        .unwrap()
        .limits(Class::from_name("6g").unwrap())
        .unwrap()
        .limits;
    assert_eq!(
        (g.major_max, g.major_min, g.pitch_max),
        (Some(47.929), Some(47.399), Some(44.681))
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Where the database was corrected to its sources
// ---------------------------------------------------------------------------------------------------------------

/// The classes the limits file lists for each designation, in its order.
fn file_classes_by_designation() -> Vec<(String, Vec<String>)> {
    let t = read_csv("all/limits-metric.csv");
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for r in &t.records {
        let (des, class) = (t.cell(r, "designation"), t.cell(r, "class"));
        match out.last_mut() {
            Some((d, classes)) if d == des => classes.push(class.to_string()),
            _ => out.push((des.to_string(), vec![class.to_string()])),
        }
    }
    out
}

/// The limits file lists the sizes of ISO 261:1998's general plan and no other: every designation of the file
/// is a thread of the library, each once, and every thread of every series is in the file. M35x2 and M75x6,
/// which the plan does not have (its line for 35 mm gives the pitch 1.5, for 75 mm 4, 3, 2, 1.5), are neither.
#[test]
fn sizes_are_those_of_iso_261() {
    let listed = file_classes_by_designation();
    let mut seen = Vec::new();
    for (des, _) in &listed {
        let t = Thread::from_designation(des).unwrap();
        assert!(!seen.contains(&t), "{des} twice");
        seen.push(t);
    }
    assert_eq!(seen, oracle::limits_file_sizes());
    let mut all = metric::all_threads();
    all.sort_by_key(|t| {
        (
            t.series().name(),
            t.diameter_hundredths(),
            t.pitch_hundredths(),
        )
    });
    seen.sort_by_key(|t| {
        (
            t.series().name(),
            t.diameter_hundredths(),
            t.pitch_hundredths(),
        )
    });
    assert_eq!(seen, all);
    for des in ["M35x2", "M75x6"] {
        assert!(listed.iter().all(|(d, _)| d != des), "{des}");
        assert!(Thread::from_designation(des).is_err(), "{des}");
    }
    assert_eq!(
        metric::find(Profile::M, 35.0, 1.5).unwrap().designation(),
        "M35x1.5"
    );
    assert!(metric::find(Profile::M, 75.0, 6.0).is_err());
}

/// FED-STD-H28/21B 5.2.1 gives the MJ internal threads 4H6H for sizes 1.6 through 5 mm and 4H5H from 5.5 mm, and
/// so does the file: the 7 MJ sizes up to 5 mm are 4H6H, the other 72 are 4H5H, each with 4h6h outside.
#[test]
fn mj_internal_class_up_to_5_mm() {
    let mut up_to_5 = Vec::new();
    let mut mj = 0;
    for (des, classes) in file_classes_by_designation() {
        let t = Thread::from_designation(&des).unwrap();
        if t.profile() != Profile::Mj {
            continue;
        }
        mj += 1;
        let ours: Vec<String> = t.classes().iter().map(|c| c.name()).collect();
        assert_eq!(classes, ours, "{des}");
        let internal = if t.diameter() <= 5.0 { "4H6H" } else { "4H5H" };
        assert_eq!(classes, ["4h6h", internal], "{des}");
        if internal == "4H6H" {
            up_to_5.push(t.designation());
        }
    }
    assert_eq!(mj, 79);
    assert_eq!(
        up_to_5,
        [
            "MJ1.6x0.35",
            "MJ2x0.4",
            "MJ2.5x0.45",
            "MJ3x0.5",
            "MJ3.5x0.6",
            "MJ4x0.7",
            "MJ5x0.8"
        ]
    );
}

/// ISO 965-3:2021 tabulates 18 external classes (its table 1; its foreword: "in Table 1 four tolerance classes
/// (4g, 5g4g, 8e and 9e8e) have been added"), and the file lists all 18: for every M thread its classes are the
/// library's ([`Thread::classes`]), the four added ones among them where the tables give them.
#[test]
fn the_eighteen_external_classes_of_iso_965_3() {
    let mut order = oracle::FILE_ORDER.to_vec();
    let mut recommended = Class::RECOMMENDED.to_vec();
    order.sort_by_key(|c| c.name());
    recommended.sort_by_key(|c| c.name());
    assert_eq!(order, recommended);
    assert_eq!(
        oracle::FILE_ORDER
            .iter()
            .filter(|c| c.side() == Side::External)
            .count(),
        18
    );

    let mut added: HashMap<String, usize> = HashMap::new();
    for (des, classes) in file_classes_by_designation() {
        let t = Thread::from_designation(&des).unwrap();
        if t.profile() != Profile::M {
            continue;
        }
        let ours: Vec<String> = oracle::file_classes(t).iter().map(|c| c.name()).collect();
        assert_eq!(classes, ours, "{des}");
        let mut set = t.classes();
        set.sort_by_key(|c| c.name());
        let mut theirs: Vec<Class> = classes
            .iter()
            .map(|c| Class::from_name(c).unwrap())
            .collect();
        theirs.sort_by_key(|c| c.name());
        assert_eq!(theirs, set, "{des}");
        for c in classes
            .iter()
            .filter(|c| ["4g", "5g4g", "8e", "9e8e"].contains(&c.as_str()))
        {
            *added.entry(c.clone()).or_default() += 1;
        }
    }
    let mut counts: Vec<(&str, usize)> = added.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    counts.sort_unstable();
    assert_eq!(
        counts,
        [("4g", 352), ("5g4g", 352), ("8e", 318), ("9e8e", 318)]
    );
}

// ---------------------------------------------------------------------------------------------------------------
// The library beyond the files
// ---------------------------------------------------------------------------------------------------------------

/// A size the tables have no row for is worked out by the rule, and says so.
#[test]
fn the_rule_beyond_the_tables() {
    // 10 mm pitch 0.5 is no row of tables 4 and 5 (5.6 to 11.2 mm starts at pitch 0.75).
    assert!(metric::find(Profile::M, 10.0, 0.5).is_err());
    let l = metric::limits(Profile::M, 10.0, 0.5, Class::from_name("6g").unwrap()).unwrap();
    assert_eq!(l.tolerances_from, TolerancesFrom::Rule);
    assert_eq!(
        l.deviation,
        iso965::table_deviation(0.5, Position::ExternalG).unwrap()
    );
    assert_eq!(
        l.pitch_tolerance,
        iso965::rule_pitch_tolerance(10.0, 0.5, Side::External, 6).unwrap()
    );
    // A pitch no table has: the rule for every ingredient, but not for f, nor for e below 1 mm.
    let l = metric::limits(Profile::M, 20.0, 1.1, Class::from_name("6H").unwrap()).unwrap();
    assert_eq!(l.tolerances_from, TolerancesFrom::Rule);
    assert!(matches!(
        failure(&iso965::rule_deviation(1.1, Position::ExternalF)),
        Some(ThreadFailure::Invalid { .. })
    ));
    assert!(matches!(
        failure(&iso965::rule_deviation(0.9, Position::ExternalE)),
        Some(ThreadFailure::Invalid { .. })
    ));
    assert!(iso965::rule_deviation(1.1, Position::ExternalE).is_ok());
    assert!(metric::limits(Profile::M, 20.0, 1.1, Class::from_name("6f").unwrap()).is_err());
    // A series thread in its classes stands on the tables.
    for t in metric::all_threads() {
        for c in t.classes() {
            assert_eq!(
                t.limits(c).unwrap().tolerances_from,
                TolerancesFrom::Tables,
                "{t} {c}"
            );
        }
    }
    // Outside the tables' span.
    assert!(metric::limits(Profile::M, 400.0, 6.0, Class::from_name("6g").unwrap()).is_err());
    assert!(metric::limits(Profile::M, 0.9, 0.2, Class::from_name("6g").unwrap()).is_err());
    assert!(metric::limits(Profile::Mj, 10.0, 1.5, Class::from_name("6g").unwrap()).is_err());
}

#[test]
fn designations_and_names() {
    for s in Series::ALL {
        assert_eq!(Series::from_name(s.name()), Some(s));
        for t in s.threads() {
            assert_eq!(
                Thread::from_designation(&t.designation()).unwrap(),
                t,
                "{t}"
            );
            assert_eq!(
                Thread::from_designation(&oracle::designation(t)).unwrap(),
                t,
                "{t}"
            );
            assert_eq!(metric::find_in(s, t.diameter(), t.pitch()).unwrap(), t);
            assert_eq!(
                metric::find(s.profile(), t.diameter(), t.pitch()).unwrap(),
                t
            );
        }
    }
    for c in Class::ALL {
        assert_eq!(Class::from_name(&c.name()), Some(c));
    }
    assert_eq!(
        Thread::from_designation("m8 x 1,25").unwrap().designation(),
        "M8"
    );
    assert_eq!(
        Thread::from_designation("M8×1").unwrap().designation(),
        "M8x1"
    );
    assert_eq!(
        Thread::from_designation("MJ1,6 x 0,35")
            .unwrap()
            .designation(),
        "MJ1.6x0.35"
    );
    assert!(Thread::from_designation("MJ8").is_err());
    assert_eq!(Class::from_name("4H5H").unwrap().side(), Side::Internal);
    assert_eq!(Class::from_name("6h").unwrap().side(), Side::External);
    assert_eq!(Class::from_name("4H5h"), None);
    assert_eq!(Class::from_name("6d"), None);
    assert_eq!(metric::all_threads().len(), 431);
}

#[test]
fn basic_dimensions() {
    let b = metric::basic(Profile::M, 10.0, 1.5).unwrap();
    assert_eq!(b.pitch_diameter, 10.0 - 0.649519 * 1.5);
    assert_eq!(b.minor_external, 10.0 - 1.226869 * 1.5);
    let b = Thread::from_designation("MJ6x1").unwrap().basic().unwrap();
    assert_eq!(b.minor_internal, 6.0 - 0.974279);
    assert_eq!(b.root_radius, Some((0.15011, 0.18042)));
}

// ---------------------------------------------------------------------------------------------------------------
// Hostile input
// ---------------------------------------------------------------------------------------------------------------

fn finite(l: &metric::ClassLimits) {
    for (_, v) in l.limits.named() {
        assert!(v.is_none_or(f64::is_finite));
    }
    assert!(l.deviation.is_finite() && l.pitch_tolerance > 0.0 && l.crest_tolerance > 0.0);
}

/// Hostile numbers to every public function: an error or a finite answer, never a panic.
#[test]
fn hostile_input_never_panics() {
    let mut answered = 0;
    let classes: Vec<Class> = Class::ALL.to_vec();
    for &d in &HOSTILE_F64 {
        for &p in &HOSTILE_F64 {
            for profile in [Profile::M, Profile::Mj] {
                let _ = metric::find(profile, d, p);
                match metric::basic(profile, d, p) {
                    Ok(b) => assert!(b.pitch_diameter.is_finite() && b.minor_external > 0.0),
                    Err(e) => assert!(!e.to_string().is_empty()),
                }
                for &c in &classes {
                    if let Ok(l) = metric::limits(profile, d, p, c) {
                        answered += 1;
                        finite(&l);
                    }
                }
            }
            for s in Series::ALL {
                let _ = metric::find_in(s, d, p);
            }
            for side in [Side::Internal, Side::External] {
                for g in [0, 3, 4, 6, 8, 9, 255] {
                    for v in [
                        iso965::rule_pitch_tolerance(d, p, side, g).ok(),
                        iso965::table_pitch_tolerance(d, p, side, g),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        assert!(v.is_finite() && v > 0.0);
                    }
                }
            }
            let _ = iso965::pitch_tolerance_row(d, p);
        }
        let _ = num::r40_step(d, R40Tie::Larger);
        let _ = num::r40_step(d, R40Tie::Smaller);
        let _ = iso965::range_of(d);
        for pos in Position::ALL {
            for v in [
                iso965::rule_deviation(d, pos).ok(),
                iso965::table_deviation(d, pos),
            ]
            .into_iter()
            .flatten()
            {
                assert!(v.is_finite());
            }
        }
        for side in [Side::Internal, Side::External] {
            for g in 0..=10 {
                let _ = iso965::rule_crest_tolerance(d, side, g);
                let _ = iso965::table_crest_tolerance(d, side, g);
            }
        }
    }
    assert!(answered > 0);
    for k in [i32::MIN, -1000, -1, 0, 80, 1000, i32::MAX] {
        let _ = num::r40_value(k);
        let _ = num::r40_printed(k);
    }
    assert!(matches!(
        failure(&metric::limits(Profile::M, f64::NAN, 1.0, Class::ALL[0])),
        Some(ThreadFailure::NotFinite { .. })
    ));
    assert!(matches!(
        failure(&metric::limits(Profile::M, 10.0, 0.0, Class::ALL[0])),
        Some(ThreadFailure::OutOfRange { .. })
    ));
    assert!(matches!(
        failure(&metric::limits(Profile::M, 2.0, 8.0, Class::ALL[0])),
        Some(ThreadFailure::Invalid { .. })
    ));
}

/// A sweep of ordinary and odd diameters and pitches through every class.
#[test]
fn sweep_never_panics() {
    let mut d = 0.5;
    let mut answered = 0;
    while d < 500.0 {
        for p in [
            0.1, 0.2, 0.21, 0.35, 0.5, 0.75, 0.99, 1.0, 1.1, 2.5, 3.0, 5.5, 6.0, 7.9, 8.0, 8.1,
            20.0,
        ] {
            for c in Class::ALL {
                for profile in [Profile::M, Profile::Mj] {
                    if let Ok(l) = metric::limits(profile, d, p, c) {
                        answered += 1;
                        finite(&l);
                        let lim = l.limits;
                        if let (Some(a), Some(b)) = (lim.pitch_max, lim.pitch_min) {
                            assert!(a > b, "{d} {p} {c}");
                        }
                    }
                }
            }
        }
        d *= 1.29;
    }
    assert!(answered > 1000);
}

#[test]
fn hostile_text_never_panics() {
    for s in HOSTILE_TEXT.iter().chain(&[
        "M",
        "MJ",
        "Mx",
        "M0",
        "M1x",
        "Mx1",
        "M1,6,5",
        "MJ1,6 x ",
        "M99999999999",
        "M1.0000001",
    ]) {
        let _ = Series::from_name(s);
        let _ = Class::from_name(s);
        match Thread::from_designation(s) {
            Ok(t) => assert_eq!(*s, "M10x1.5", "{t}"),
            Err(e) => assert!(!e.to_string().is_empty()),
        }
    }
    for n in HOSTILE_U64 {
        if let Ok(n) = u32::try_from(n) {
            for s in Series::ALL {
                let _ = Thread::new(s, n, 100);
                let _ = Thread::new(s, 1000, n);
                let _ = Thread::new(s, n, n);
            }
        }
        if let Ok(g) = u8::try_from(n) {
            for pos in Position::ALL {
                let _ = Class::new(pos, g, g).map(Class::name);
                let _ = Class::new(pos, 6, g);
            }
            for t in [
                Tolerance::MinorInternal,
                Tolerance::MajorExternal,
                Tolerance::PitchInternal,
                Tolerance::PitchExternal,
            ] {
                let _ = t.from_pitch(g);
            }
        }
    }
}

/// The review's findings M1 (second review) and M3: an MJ external class at a pitch coarse for the diameter gave a
/// negative smallest minor diameter. Now refused, though `basic` still gives the basic dimensions.
#[test]
fn an_mj_minor_diameter_below_zero_is_refused() {
    for (d, p, c) in [(1.0, 0.8, "4h6h"), (2.5, 2.0, "4h6h"), (1.0, 0.8, "6h")] {
        let class = Class::from_name(c).unwrap();
        assert!(
            matches!(
                failure(&metric::limits(Profile::Mj, d, p, class)),
                Some(ThreadFailure::Invalid { .. })
            ),
            "{d} {p} {c}"
        );
    }
    assert_eq!(
        metric::basic(Profile::Mj, 1.0, 0.8).map(|b| (b.minor_external * 1e4).round()),
        Ok(762.0)
    );
}

/// A pitch too coarse for the diameter is judged by the profile's root diameter of the external thread at the
/// basic size (`Basic::minor_external`): D - 1.226869 P for M, and for MJ, whose root is rounded, the larger
/// D - 1.154701 P. At 1.2 mm and 1 mm pitch the MJ root is 0.045299 mm and both MJ minor diameters lie below the pitch
/// diameter: `basic` gives the dimensions and `limits` the internal class 4H6H, while the external class 4h6h is
/// refused as no thread (its smallest minor diameter would be below zero), not as too coarse. The M root would be
/// 1.2 - 1.226869 mm, below zero: both refuse M1.2x1 as too coarse. Each profile's bound is where its root reaches
/// zero.
#[test]
fn a_coarse_pitch_is_judged_by_the_profiles_root() {
    let too_coarse = |f: Option<&ThreadFailure>| match f {
        Some(ThreadFailure::Invalid { why }) => why.contains("too coarse"),
        _ => false,
    };
    let class = |name: &str| Class::from_name(name).unwrap();
    let b = metric::basic(Profile::Mj, 1.2, 1.0).unwrap();
    assert_eq!((b.minor_external * 1e6).round(), 45_299.0);
    assert!(b.minor_external.max(b.minor_internal) < b.pitch_diameter);
    let nut = metric::limits(Profile::Mj, 1.2, 1.0, class("4H6H"))
        .unwrap()
        .limits;
    assert_eq!(
        (nut.major_min, nut.pitch_min, nut.minor_min),
        (Some(1.2), Some(0.55), Some(0.226))
    );
    let screw = metric::limits(Profile::Mj, 1.2, 1.0, class("4h6h"));
    let refused = failure(&screw);
    assert!(
        matches!(refused, Some(ThreadFailure::Invalid { .. })) && !too_coarse(refused),
        "{screw:?}"
    );
    let m_basic = metric::basic(Profile::M, 1.2, 1.0);
    assert!(too_coarse(failure(&m_basic)), "{m_basic:?}");
    let m_nut = metric::limits(Profile::M, 1.2, 1.0, class("6H"));
    assert!(too_coarse(failure(&m_nut)), "{m_nut:?}");
    for (profile, k) in [
        (Profile::M, metric::K_MINOR_EXTERNAL),
        (Profile::Mj, metric::K_MJ_ROOT),
    ] {
        for p in [0.5, 1.0, 8.0] {
            let at = metric::basic(profile, k * p, p);
            let above = metric::basic(profile, k * p * (1.0 + 1e-9), p);
            assert!(
                too_coarse(failure(&at)) && above.is_ok(),
                "{profile:?} {p}: {at:?} {above:?}"
            );
        }
    }
}

/// The review's finding M4: the three grade 6 formulas gave NaN, infinity or a negative number for input outside
/// their domain; now `None`. Inside it they give the same numbers as before.
#[test]
fn grade_6_formulas_give_none_outside_their_domain() {
    for p in [
        0.0,
        -0.0,
        f64::NAN,
        -1.0,
        f64::INFINITY,
        f64::NEG_INFINITY,
        0.001,
    ] {
        assert_eq!(iso965::major_tolerance_grade_6(p), None, "{p}");
    }
    for p in [0.0, -0.0, f64::NAN, -1.0, f64::INFINITY] {
        assert_eq!(iso965::minor_tolerance_grade_6(p), None, "{p}");
    }
    for (a, b, p) in [
        (f64::NAN, 1.0, 1.0),
        (1.0, 2.0, -1.0),
        (-5.6, 11.2, 1.0),
        (5.6, 1e308, 1e308),
        (5.6, 11.2, f64::INFINITY),
        (11.2, 5.6, 1.0),
        (0.0, 5.6, 1.0),
    ] {
        assert_eq!(
            iso965::pitch_tolerance_grade_6(a, b, p),
            None,
            "{a} {b} {p}"
        );
    }
    assert!(iso965::major_tolerance_grade_6(1.0).is_some_and(|x| (x - 176.85).abs() < 1e-9));
    assert!(iso965::minor_tolerance_grade_6(1.0).is_some_and(|x| (x - 230.0).abs() < 1e-9));
    assert!(iso965::pitch_tolerance_grade_6(5.6, 11.2, 1.0).is_some_and(|x| x > 0.0));
}

/// The review's finding L4: an R40 step far outside a float's range read as 0 (`r40_value(i32::MIN)` was
/// `Some(0.0)`). An R40 number is never 0: now `None`; an R40 step of a tiny value stays exact or is `None`.
#[test]
fn r40_helpers_give_no_zero() {
    assert_eq!(num::r40_value(i32::MIN), None);
    assert_eq!(num::r40_printed(i32::MIN), None);
    assert_eq!(num::r40_value(i32::MAX), None);
    assert_eq!(num::r40_value(400), Some(1e10));
    assert_eq!(num::r40_value(0), Some(1.0));
    assert_eq!(num::r40_step(1e-300, R40Tie::Larger), Some(-12000));
    assert_eq!(num::r40_step(5e-324, R40Tie::Larger), None);
    for k in -12_000..12_000 {
        if let Some(v) = num::r40_value(k) {
            assert!(v.is_normal() && v > 0.0, "{k}");
        }
    }
}

/// The checker's finding on the basic dimensions: a pitch so fine beside the diameter (below about 1e-16 of it)
/// gave `Ok` with the minor, pitch and major diameters equal, a thread with no depth. Now `Invalid`; a fine pitch
/// the floats still resolve stays Ok and in order.
#[test]
fn a_pitch_too_fine_for_the_diameter_gives_no_basic_dimensions() {
    for (profile, d, p) in [
        (Profile::M, 1.0, 1e-16),
        (Profile::Mj, 0.001, 1e-30),
        (Profile::M, 1e4, 1e-13),
    ] {
        assert!(
            matches!(
                failure(&metric::basic(profile, d, p)),
                Some(ThreadFailure::Invalid { .. })
            ),
            "{profile:?} {d} {p}"
        );
    }
    let b = metric::basic(Profile::M, 1.0, 1e-12).unwrap();
    assert!(
        b.minor_external < b.minor_internal
            && b.minor_internal < b.pitch_diameter
            && b.pitch_diameter < b.major
    );
    // Every power of ten of diameter and pitch: an Ok is strictly in order and above zero.
    for i in -300..=4 {
        for j in -320..=4 {
            let (d, p) = (det::powi(10f64, i), det::powi(10f64, j));
            for profile in [Profile::M, Profile::Mj] {
                if let Ok(b) = metric::basic(profile, d, p) {
                    assert!(
                        b.minor_external > 0.0 && b.minor_internal > 0.0,
                        "{profile:?} {d} {p}"
                    );
                    assert!(
                        b.minor_external.max(b.minor_internal) < b.pitch_diameter,
                        "{profile:?} {d} {p}"
                    );
                    assert!(b.pitch_diameter < b.major, "{profile:?} {d} {p}");
                }
            }
        }
    }
}

/// A class name with anything but a digit where a grade belongs is refused, and so is a grade the tolerances do
/// not have.
#[test]
fn class_names_with_a_letter_for_a_grade_are_refused() {
    for name in [
        "ag", "AH", "a6g", "6ga6", "4hah", "Ah6h", "xg", "g6", "66", "6", "", "6g6", "10g", "0H",
    ] {
        assert_eq!(Class::from_name(name), None, "{name:?}");
    }
    for name in ["6g", "6H", "4h6h", "4H5H", " 6e "] {
        assert!(Class::from_name(name).is_some(), "{name:?}");
    }
}

/// The accepted ranges end at `MAX_DIAMETER` (for the diameter and the pitch): at the bound a number is not out
/// of range, just beyond it is.
#[test]
fn the_accepted_ranges_end_at_their_bounds() {
    let max = 10_000.0; // the documented bound, as a number, so that the constant is pinned
    assert_eq!(metric::MAX_DIAMETER, max);
    let out =
        |r: crate::Result<Thread>| matches!(failure(&r), Some(ThreadFailure::OutOfRange { .. }));
    assert!(
        !out(metric::find(Profile::M, max, 6.0)) && out(metric::find(Profile::M, max + 1e-9, 6.0))
    );
    assert!(
        !out(metric::find(Profile::M, 8.0, max)) && out(metric::find(Profile::M, 8.0, max + 1e-9))
    );
    assert!(
        !out(metric::find_in(Series::Fine, max, 6.0))
            && out(metric::find_in(Series::Fine, max + 1e-9, 6.0))
    );
    assert!(metric::basic(Profile::M, max, 6.0).is_ok());
    assert!(matches!(
        failure(&metric::basic(Profile::M, max + 1e-9, 6.0)),
        Some(ThreadFailure::OutOfRange { .. })
    ));
}
