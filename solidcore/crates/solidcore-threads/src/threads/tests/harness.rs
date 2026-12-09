//! Tests of the oracle harness itself (the module `common`): the csv reader, `compare` failing on every kind of
//! difference, and the copies in `tests/data/threads` being the database's files unchanged. Without these, a fault
//! in `compare` (a `same` that always says yes) would let every family's oracle test pass on nothing.

use super::common;

use crate::threads::oracle::{Cell, Row};
use crate::threads::Provenance;
use common::{compare, parse_csv, Comparison, Covered, Table};

#[test]
fn csv_reader_handles_quotes_and_the_byte_order_mark() {
    let text = "\u{feff}a,b,c\r\n1,\"x, y\",\"say \"\"hi\"\"\"\r\n2,\"two\nlines\",\r\n";
    let r = parse_csv(text).unwrap();
    assert_eq!(r.len(), 3);
    assert_eq!(r[0], vec!["a", "b", "c"]);
    assert_eq!(r[1], vec!["1", "x, y", "say \"hi\""]);
    assert_eq!(r[2], vec!["2", "two\nlines", ""]);
    assert!(parse_csv("a,\"b\n").is_err());
    assert!(parse_csv("a,b\"c\n").is_err());
    assert_eq!(parse_csv("x,y").unwrap(), vec![vec!["x", "y"]]);
}

/// A small file with every kind of cell: key, number, text, provenance, free text, an empty cell.
fn table() -> Table {
    let text = "key,size,name,limits_from,note,spare\n\
                a,0.25,one,the handbook's table,,\n\
                b,-0.0,two,the handbook's construction,see the text,\n\
                c,1.5,three,the handbook's table,,\n";
    let mut records = parse_csv(text).unwrap();
    let header = records.remove(0);
    Table {
        file: "memory/test.csv".to_string(),
        header,
        records,
    }
}

fn row(key: &str, size: f64, name: &str, from: Provenance, note: bool) -> Row {
    let mut r = Row::new(key);
    r.push("key", Cell::text(key));
    r.push("size", Cell::Number(size));
    r.push("name", Cell::text(name));
    r.push("limits_from", Cell::Provenance(from));
    r.push("note", Cell::Present(note));
    r.push("spare", Cell::Empty);
    r
}

fn rows() -> Vec<Row> {
    vec![
        row("a", 0.25, "one", Provenance::HandbookTable, false),
        row("b", -0.0, "two", Provenance::HandbookConstruction, true),
        row("c", 1.5, "three", Provenance::HandbookTable, false),
    ]
}

const HOW: Comparison<'static> = Comparison {
    selects: &|_, _| true,
    key_columns: &["key"],
    not_compared: &[],
    in_order: true,
};

#[test]
fn equal_rows_pass_and_are_counted() {
    assert_eq!(
        compare(&table(), &rows(), &HOW),
        Covered { rows: 3, cells: 18 }
    );
}

#[test]
#[should_panic(expected = "row a: column size: expected \"0.25\", produced 0.26")]
fn a_wrong_number_fails() {
    let mut r = rows();
    r[0] = row("a", 0.26, "one", Provenance::HandbookTable, false);
    compare(&table(), &r, &HOW);
}

#[test]
#[should_panic(expected = "row b: column size: expected \"-0.0\", produced 0.0")]
fn the_sign_of_a_zero_counts() {
    let mut r = rows();
    r[1] = row("b", 0.0, "two", Provenance::HandbookConstruction, true);
    compare(&table(), &r, &HOW);
}

#[test]
#[should_panic(expected = "row c: column name: expected \"three\", produced \"Three\"")]
fn a_wrong_text_fails() {
    let mut r = rows();
    r[2] = row("c", 1.5, "Three", Provenance::HandbookTable, false);
    compare(&table(), &r, &HOW);
}

#[test]
#[should_panic(
    expected = "row a: column limits_from: expected \"the handbook's table\", produced \"the handbook's construction\""
)]
fn a_wrong_provenance_fails() {
    let mut r = rows();
    r[0] = row("a", 0.25, "one", Provenance::HandbookConstruction, false);
    compare(&table(), &r, &HOW);
}

#[test]
#[should_panic(expected = "row b: column note: expected \"see the text\", produced (no text)")]
fn a_missing_note_fails() {
    let mut r = rows();
    r[1] = row("b", -0.0, "two", Provenance::HandbookConstruction, false);
    compare(&table(), &r, &HOW);
}

#[test]
#[should_panic(expected = "row a: column spare: expected (empty), produced 7.0")]
fn a_value_where_the_file_is_empty_fails() {
    let mut r = rows();
    r[0].cells.retain(|(c, _)| *c != "spare");
    r[0].push("spare", Cell::Number(7.0));
    compare(&table(), &r, &HOW);
}

#[test]
#[should_panic(expected = "row b: in the file, but not produced")]
fn a_missing_row_fails() {
    let mut r = rows();
    r.remove(1);
    compare(&table(), &r, &HOW);
}

#[test]
#[should_panic(expected = "row d: produced, but the file has no such row")]
fn an_extra_row_fails() {
    let mut r = rows();
    r.push(row("d", 2.0, "four", Provenance::HandbookTable, false));
    compare(&table(), &r, &HOW);
}

#[test]
#[should_panic(expected = "row a: produced twice")]
fn a_doubled_row_fails() {
    let mut r = rows();
    r.push(row("a", 0.25, "one", Provenance::HandbookTable, false));
    compare(&table(), &r, &HOW);
}

#[test]
#[should_panic(expected = "not in the file's order from position 1")]
fn rows_out_of_order_fail() {
    let mut r = rows();
    r.swap(0, 2);
    compare(&table(), &r, &HOW);
}

#[test]
fn rows_out_of_order_pass_when_order_is_not_asked() {
    let mut r = rows();
    r.swap(0, 2);
    let how = Comparison {
        in_order: false,
        ..HOW
    };
    assert_eq!(compare(&table(), &r, &how), Covered { rows: 3, cells: 18 });
}

#[test]
#[should_panic(expected = "column note is neither produced nor listed as not compared")]
fn a_column_neither_produced_nor_listed_fails() {
    let mut r = rows();
    for x in &mut r {
        x.cells.retain(|(c, _)| *c != "note");
    }
    compare(&table(), &r, &HOW);
}

#[test]
fn a_column_listed_with_a_reason_is_not_compared() {
    let mut r = rows();
    for x in &mut r {
        x.cells.retain(|(c, _)| *c != "note");
    }
    let how = Comparison {
        not_compared: &[("note", "free text")],
        ..HOW
    };
    assert_eq!(compare(&table(), &r, &how), Covered { rows: 3, cells: 15 });
}

#[test]
#[should_panic(expected = "column note is produced and also listed as not compared")]
fn a_column_produced_and_listed_fails() {
    let how = Comparison {
        not_compared: &[("note", "free text")],
        ..HOW
    };
    compare(&table(), &rows(), &how);
}

#[test]
#[should_panic(
    expected = "column nothing is listed as not compared (no reason) but the file has no such column"
)]
fn a_listed_column_the_file_lacks_fails() {
    let how = Comparison {
        not_compared: &[("nothing", "no reason")],
        ..HOW
    };
    compare(&table(), &rows(), &how);
}

#[test]
#[should_panic(expected = "produced column extra is not in the file")]
fn a_produced_column_the_file_lacks_fails() {
    let mut r = rows();
    r[0].push("extra", Cell::Number(1.0));
    compare(&table(), &r, &HOW);
}

#[test]
#[should_panic(expected = "key column id is not in the file")]
fn a_key_column_the_file_lacks_fails() {
    let how = Comparison {
        key_columns: &["id"],
        ..HOW
    };
    compare(&table(), &rows(), &how);
}

/// Every difference is reported, not only the first.
#[test]
fn every_difference_is_reported() {
    let mut r = rows();
    r[0] = row("a", 0.26, "One", Provenance::HandbookConstruction, true);
    r.remove(2);
    let message = std::panic::catch_unwind(|| compare(&table(), &r, &HOW))
        .err()
        .and_then(|e| e.downcast_ref::<String>().cloned())
        .unwrap();
    assert!(
        message.starts_with("6 differences in memory/test.csv"),
        "{message}"
    );
    for part in [
        "row a: column size",
        "row a: column name",
        "row a: column limits_from",
        "row a: column note",
        "row c: in the file, but not produced",
        "not in the file's order from position 3",
    ] {
        assert!(message.contains(part), "{part} missing from: {message}");
    }
}

/// A filter that selects nothing compares nothing, and the pinned counts of a family's test catch it; an empty
/// produced list fails for every selected record.
#[test]
#[should_panic(expected = "in the file, but not produced")]
fn producing_nothing_fails() {
    compare(&table(), &[], &HOW);
}

/// The byte length and the 64-bit FNV-1a hash of every file in `tests/data/threads`, as copied from the thread
/// database (locked). A change to a copy fails here; a new copy of the database's files after its owner changes them
/// updates this list in the same change. Only the files a test reads are copied: the database's `all/incomplete.csv`
/// and `all/rules.csv` are not, because no test reads them.
const DATA_FILES: [(&str, usize, u64); 20] = [
    ("all/limits-acme.csv", 73727, 0x7a27a66b8becb2e4),
    ("all/limits-buttress.csv", 243595, 0xe4b897ba0a8aa3a7),
    ("all/limits-hose.csv", 8868, 0x1823486c3bba7336),
    ("all/limits-metric.csv", 1129091, 0xc80db91fbc6d3adb),
    ("all/limits-pipe-g.csv", 10789, 0x6ced4264e258cd34),
    ("all/limits-pipe-npt.csv", 39906, 0xc3700fe63451180a),
    ("all/limits-pipe-r.csv", 13528, 0xce2f03c44677cad1),
    ("all/limits-pipe-straight.csv", 9285, 0x57f1248f6b69df72),
    ("all/limits-sti.csv", 15408, 0xc4cf32a4809034e2),
    ("all/limits-trapezoidal.csv", 56804, 0x83614d7c4c26b78e),
    ("all/limits-unified.csv", 403438, 0x9fe51ef24122fe52),
    ("all/limits-unj.csv", 96652, 0xacdac876d52b901f),
    ("all/limits-whitworth.csv", 121852, 0x73b41d2382451005),
    ("all/rule-exceptions.csv", 134827, 0x469ee4eac7cd7990),
    ("all/rule-predictions.csv", 167752, 0x085733c1472520f9),
    ("all/tables-all.csv", 1019750, 0x2e7539ae62ad7b74),
    ("all/tap-drills-iso.csv", 12628, 0x5bc90a4524e67b19),
    ("all/tap-drills-unified.csv", 106381, 0x8e23036c7e7507ef),
    ("all/threads-all.csv", 1262556, 0xaee46ffbd6304423),
    ("catalogue/threads.csv", 600046, 0xd1ad0210f2b9615b),
];

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// The copies in `tests/data/threads` are the database's files, unchanged, and there is no other file there. (This
/// reads the crate's own `tests/data/threads`, not `THREADS_TEST_DATA`, so a tamper proof run does not trip it.)
#[test]
fn data_copies_are_unchanged() {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("data")
        .join("threads");
    let mut bad = Vec::new();
    for (file, len, hash) in DATA_FILES {
        match std::fs::read(dir.join(file)) {
            Ok(b) if b.len() == len && fnv1a(&b) == hash => {}
            Ok(b) => bad.push(format!(
                "{file}: {} bytes, hash {:016x}; expected {len} bytes, {hash:016x}",
                b.len(),
                fnv1a(&b)
            )),
            Err(e) => bad.push(format!("{file}: cannot read: {e}")),
        }
    }
    for sub in ["all", "catalogue"] {
        for entry in std::fs::read_dir(dir.join(sub)).unwrap() {
            let name = format!("{sub}/{}", entry.unwrap().file_name().to_string_lossy());
            if !DATA_FILES.iter().any(|(f, _, _)| *f == name) {
                bad.push(format!("{name}: not a listed copy of the database"));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "tests/data/threads differs from the database's files:\n{}",
        bad.join("\n")
    );
}

/// Every row of `all/rule-predictions.csv` is checked by a family's test, and by which one (a module of
/// `threads::tests`): the 588 values the database's rules give where no printed cell exists, by module and table. A
/// test named here gives each value of its module exactly from the library's rule functions and pins its own count;
/// a new module or table in the file fails here until a test checks it.
#[test]
fn every_prediction_is_checked() {
    let checked: [(&str, &str, usize, &str); 11] = [
        (
            "rule_iso2903",
            "iso2903_minor_diameter_tolerances_bolt",
            138,
            "trapezoidal",
        ),
        (
            "rule_iso2903",
            "iso2903_pitch_diameter_tolerances",
            153,
            "trapezoidal",
        ),
        ("rule_tapdrills", "tapdrills_h28_hole", 3, "tap_drills"),
        ("rule_tapdrills", "tapdrills_h28_oversize", 3, "tap_drills"),
        ("rule_uspipe", "uspipe_npsc", 4, "pipe"),
        ("rule_uspipe", "uspipe_npsf", 6, "pipe"),
        ("rule_uspipe", "uspipe_npsi", 6, "pipe"),
        (
            "rule_whitworth",
            "whitworth_basic_diameters",
            50,
            "whitworth",
        ),
        (
            "rule_whitworth",
            "whitworth_class1_screw_pitch_max",
            25,
            "whitworth",
        ),
        (
            "rule_whitworth",
            "whitworth_crest_diameters",
            125,
            "whitworth",
        ),
        (
            "rule_whitworth",
            "whitworth_pitch_diameter_tolerances",
            75,
            "whitworth",
        ),
    ];
    let t = common::read_csv("all/rule-predictions.csv");
    let mut found: std::collections::BTreeMap<(String, String), usize> =
        std::collections::BTreeMap::new();
    for r in &t.records {
        *found
            .entry((
                t.cell(r, "module").to_string(),
                t.cell(r, "table").to_string(),
            ))
            .or_default() += 1;
    }
    let expected: std::collections::BTreeMap<(String, String), usize> = checked
        .iter()
        .map(|&(m, tb, n, _)| ((m.to_string(), tb.to_string()), n))
        .collect();
    assert_eq!(found, expected);
    assert_eq!(
        (t.records.len(), checked.iter().map(|c| c.2).sum::<usize>()),
        (588, 588)
    );
}
