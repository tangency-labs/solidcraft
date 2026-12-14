//! What every family's oracle test shares: reading the database's csv files and comparing generated rows with
//! them cell by cell.
//!
//! `tests/data/threads` (below the crate's folder) holds copies of the database's files (`all/*.csv`,
//! `catalogue/threads.csv`). The environment variable `THREADS_TEST_DATA` points the tests at another folder of
//! the same layout; the tamper proof uses it to run a test against a copy with one digit changed.
//!
//! The tests of this module itself (the csv reader, `compare` failing on every kind of difference, the copies in
//! `tests/data/threads` being unchanged) are in the module `harness`, so that they run once and not in every
//! family's test.
//!
//! It also holds the hostile inputs every family's test passes to every public function ([`HOSTILE_F64`],
//! [`HOSTILE_U64`], [`HOSTILE_TEXT`]), and [`failure`], which reads the thread failure of a refused call.

#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::PathBuf;

use crate::threads::oracle::{Cell, Row};
use crate::threads::{Provenance, ThreadFailure};
use crate::SolidError;

/// How many differences a failing comparison lists before it stops listing (it still counts them all).
pub const SHOW_AT_MOST: usize = 60;

/// Why a family's catalogue test does not compare the three tap drill columns (`tap_drill_mm`, `tap_drill_from`,
/// `tap_drills_in`): one sentence, the same in every family's test.
pub const TAP_DRILL_COLUMNS: &str = "a tap drill column: the tap drill family generates it for every catalogue row, and src/threads/tests/tap_drills.rs compares it on every row, or names it on a row whose drill is a publisher's figure the collection holds";

/// A csv file: its header and its records, each cell as text.
pub struct Table {
    /// The file's path below the data folder, as messages name it (`all/limits-unified.csv`).
    pub file: String,
    pub header: Vec<String>,
    pub records: Vec<Vec<String>>,
}

impl Table {
    /// The index of a column.
    pub fn column(&self, name: &str) -> Option<usize> {
        self.header.iter().position(|h| h == name)
    }

    /// The cell of a record by column name ("" when the record is short).
    pub fn cell<'a>(&self, record: &'a [String], name: &str) -> &'a str {
        self.column(name)
            .and_then(|i| record.get(i))
            .map_or("", String::as_str)
    }
}

/// The folder the csv files are read from.
pub fn data_dir() -> PathBuf {
    match std::env::var_os("THREADS_TEST_DATA") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("data")
            .join("threads"),
    }
}

/// Reads a csv file below the data folder (`all/limits-unified.csv`).
pub fn read_csv(file: &str) -> Table {
    let path = data_dir().join(file);
    let bytes =
        std::fs::read(&path).unwrap_or_else(|e| panic!("{}: cannot read: {e}", path.display()));
    let text = String::from_utf8(bytes).unwrap_or_else(|e| panic!("{file}: not UTF-8: {e}"));
    let mut records = parse_csv(&text).unwrap_or_else(|e| panic!("{file}: {e}"));
    assert!(!records.is_empty(), "{file}: no header");
    let header = records.remove(0);
    for (i, r) in records.iter().enumerate() {
        assert!(
            r.len() == header.len(),
            "{file}: record {} has {} cells, the header {}",
            i + 1,
            r.len(),
            header.len()
        );
    }
    Table {
        file: file.to_string(),
        header,
        records,
    }
}

/// Parses csv text as Python's `csv` module writes it: a byte order mark at the start is dropped, cells are
/// separated by commas, a quoted cell may hold commas, doubled quotes and line breaks, and records end with CRLF
/// or LF. A blank last line is not a record.
pub fn parse_csv(text: &str) -> Result<Vec<Vec<String>>, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut records = Vec::new();
    let mut record: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    let mut at_cell_start = true;
    let mut line = 1usize;
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    cell.push('"');
                }
                '"' => quoted = false,
                '\n' => {
                    line += 1;
                    cell.push(c);
                }
                _ => cell.push(c),
            }
            continue;
        }
        match c {
            '"' if at_cell_start => {
                quoted = true;
                at_cell_start = false;
            }
            '"' => return Err(format!("line {line}: a quote inside an unquoted cell")),
            ',' => {
                record.push(std::mem::take(&mut cell));
                at_cell_start = true;
            }
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' => {
                record.push(std::mem::take(&mut cell));
                records.push(std::mem::take(&mut record));
                at_cell_start = true;
                line += 1;
            }
            _ => {
                cell.push(c);
                at_cell_start = false;
            }
        }
    }
    if quoted {
        return Err(format!("line {line}: a quoted cell is not closed"));
    }
    if !cell.is_empty() || !record.is_empty() {
        record.push(cell);
        records.push(record);
    }
    Ok(records)
}

/// What a comparison covered, for tests that pin the counts.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Covered {
    pub rows: usize,
    pub cells: usize,
}

/// A comparison of generated rows with the records of a csv file.
pub struct Comparison<'a> {
    /// The file's records the family generates: every record for which this is true.
    pub selects: &'a dyn Fn(&Table, &[String]) -> bool,
    /// The columns whose cells, joined by `|`, make the key that [`Row::key`] must equal.
    pub key_columns: &'a [&'a str],
    /// Columns not compared, each with the reason. Every other column of the file must be generated.
    pub not_compared: &'a [(&'a str, &'a str)],
    /// Whether the generated rows must stand in the file's order.
    pub in_order: bool,
}

fn show(cell: &Cell) -> String {
    match cell {
        Cell::Empty => "(empty)".to_string(),
        Cell::Number(x) => format!("{x:?}"),
        Cell::Text(s) => format!("{s:?}"),
        Cell::Provenance(p) => format!("{:?}", p.as_csv()),
        Cell::Present(true) => "(some text)".to_string(),
        Cell::Present(false) => "(no text)".to_string(),
    }
}

fn same(cell: &Cell, text: &str) -> bool {
    match cell {
        Cell::Empty => text.is_empty(),
        Cell::Number(x) => text
            .parse::<f64>()
            .is_ok_and(|v| v == *x && v.is_sign_negative() == x.is_sign_negative()),
        Cell::Text(s) => s == text,
        Cell::Provenance(p) => Provenance::from_csv(text) == Some(*p),
        Cell::Present(b) => text.is_empty() != *b,
    }
}

/// Compares the generated rows with the selected records of the file, every generated cell with the file's cell.
/// Panics with every difference (up to [`SHOW_AT_MOST`] listed), each naming the file, the row's key, the column,
/// the expected (file) and the produced value. Returns what it compared.
pub fn compare(table: &Table, produced: &[Row], how: &Comparison) -> Covered {
    let file = &table.file;
    let mut problems: Vec<String> = Vec::new();

    // Every column is either compared or named with a reason; never both, never neither.
    let listed: HashSet<&str> = how.not_compared.iter().map(|(c, _)| *c).collect();
    for (c, why) in how.not_compared {
        if table.column(c).is_none() {
            problems
                .push(format!("{file}: column {c} is listed as not compared ({why}) but the file has no such column"));
        }
    }
    for k in how.key_columns {
        if table.column(k).is_none() {
            problems.push(format!("{file}: key column {k} is not in the file"));
        }
    }
    for r in produced {
        for (c, _) in &r.cells {
            if table.column(c).is_none() {
                problems.push(format!(
                    "{file}: row {}: produced column {c} is not in the file",
                    r.key
                ));
            }
            if listed.contains(c) {
                problems.push(format!(
                    "{file}: row {}: column {c} is produced and also listed as not compared",
                    r.key
                ));
            }
        }
        for h in &table.header {
            if !listed.contains(h.as_str()) && r.get(h).is_none() {
                problems.push(format!(
                    "{file}: row {}: column {h} is neither produced nor listed as not compared",
                    r.key
                ));
            }
        }
        if problems.len() > SHOW_AT_MOST {
            break;
        }
    }

    // The records the family covers, by key.
    let selected: Vec<&Vec<String>> = table
        .records
        .iter()
        .filter(|r| (how.selects)(table, r))
        .collect();
    let key_of = |r: &[String]| {
        how.key_columns
            .iter()
            .map(|k| table.cell(r, k))
            .collect::<Vec<_>>()
            .join("|")
    };
    let mut by_key: HashMap<String, &Vec<String>> = HashMap::new();
    for r in &selected {
        if by_key.insert(key_of(r), r).is_some() {
            problems.push(format!(
                "{file}: row {}: the key stands twice in the file",
                key_of(r)
            ));
        }
    }
    let mut seen: HashSet<&str> = HashSet::new();
    for r in produced {
        if !seen.insert(r.key.as_str()) {
            problems.push(format!("{file}: row {}: produced twice", r.key));
        }
        if !by_key.contains_key(&r.key) {
            problems.push(format!(
                "{file}: row {}: produced, but the file has no such row",
                r.key
            ));
        }
    }
    for r in &selected {
        let k = key_of(r);
        if !seen.contains(k.as_str()) {
            problems.push(format!("{file}: row {k}: in the file, but not produced"));
        }
    }
    if how.in_order {
        let file_keys: Vec<String> = selected.iter().map(|r| key_of(r)).collect();
        let ours: Vec<&str> = produced.iter().map(|r| r.key.as_str()).collect();
        if let Some(i) = (0..file_keys.len().max(ours.len()))
            .find(|&i| file_keys.get(i).map(String::as_str) != ours.get(i).copied())
        {
            problems.push(format!(
                "{file}: the rows are not in the file's order from position {}: the file has {}, produced {}",
                i + 1,
                file_keys.get(i).map_or("(nothing)", String::as_str),
                ours.get(i).copied().unwrap_or("(nothing)")
            ));
        }
    }

    // Every cell.
    let mut covered = Covered::default();
    for r in produced {
        let Some(record) = by_key.get(&r.key) else {
            continue;
        };
        covered.rows += 1;
        for (c, cell) in &r.cells {
            let Some(i) = table.column(c) else { continue };
            covered.cells += 1;
            let text = record.get(i).map_or("", String::as_str);
            if !same(cell, text) {
                let expected = if text.is_empty() {
                    "(empty)".to_string()
                } else {
                    format!("{text:?}")
                };
                problems.push(format!(
                    "{file}: row {}: column {c}: expected {expected}, produced {}",
                    r.key,
                    show(cell)
                ));
            }
        }
    }

    if !problems.is_empty() {
        let mut msg = format!("{} differences in {file}", problems.len());
        if problems.len() > SHOW_AT_MOST {
            let _ = write!(msg, " (the first {SHOW_AT_MOST} follow)");
        }
        msg.push('\n');
        for p in problems.iter().take(SHOW_AT_MOST) {
            msg.push_str("  ");
            msg.push_str(p);
            msg.push('\n');
        }
        panic!("{msg}");
    }
    note_coverage(table, produced, &by_key, how);
    covered
}

/// When the environment variable `THREADS_COVERAGE_OUT` names a file, adds a line to it that says what this
/// comparison covered: the csv file, whether the order of the rows is fixed, the records by number, the columns
/// compared exactly, the columns compared only for holding text (free-text notes), and the columns the test names
/// as not compared, each with its reason. `tools/tamper.py` reads the file to tell a cell that nothing compares
/// from a cell that a test names as not compared.
fn note_coverage(
    table: &Table,
    produced: &[Row],
    by_key: &HashMap<String, &Vec<String>>,
    how: &Comparison,
) {
    let Some(path) = std::env::var_os("THREADS_COVERAGE_OUT") else {
        return;
    };
    let number_of: HashMap<*const Vec<String>, usize> = table
        .records
        .iter()
        .enumerate()
        .map(|(i, r)| (std::ptr::from_ref(r), i + 1))
        .collect();
    let mut records: Vec<usize> = Vec::new();
    let mut exact: Vec<&str> = Vec::new();
    let mut presence: Vec<&str> = Vec::new();
    for r in produced {
        let Some(record) = by_key.get(&r.key) else {
            continue;
        };
        if let Some(n) = number_of.get(&std::ptr::from_ref::<Vec<String>>(record)) {
            records.push(*n);
        }
        for (c, cell) in &r.cells {
            let list = if matches!(cell, Cell::Present(true)) {
                &mut presence
            } else {
                &mut exact
            };
            if !list.contains(c) {
                list.push(c);
            }
        }
    }
    records.sort_unstable();
    let mut ranges = String::new();
    let mut i = 0;
    while let Some(&first) = records.get(i) {
        let mut last = first;
        while records.get(i + 1) == Some(&(last + 1)) {
            last += 1;
            i += 1;
        }
        i += 1;
        if !ranges.is_empty() {
            ranges.push(',');
        }
        let _ = if last == first {
            write!(ranges, "{first}")
        } else {
            write!(ranges, "{first}-{last}")
        };
    }
    let plain = |s: &str| s.replace(['\t', '\n', '\r', '\u{1e}', '\u{1f}'], " ");
    let named: Vec<String> = how
        .not_compared
        .iter()
        .map(|(c, why)| format!("{c}\u{1e}{}", plain(why)))
        .collect();
    let line = format!(
        "{}\t{}\t{ranges}\t{}\t{}\t{}\n",
        table.file,
        u8::from(how.in_order),
        exact.join("\u{1f}"),
        presence.join("\u{1f}"),
        named.join("\u{1f}")
    );
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path);
    let written = file.and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
    written.unwrap_or_else(|e| {
        panic!(
            "{}: cannot write the coverage note: {e}",
            path.to_string_lossy()
        )
    });
}

/// Hostile numbers every family passes to every public function that takes an `f64`: not a number, both
/// infinities, both zeros, negative, the smallest and the largest floats, and ordinary values next to them. Every
/// call must give `Err`, `None` or a finite answer.
pub const HOSTILE_F64: [f64; 24] = [
    f64::NAN,
    f64::INFINITY,
    f64::NEG_INFINITY,
    0.0,
    -0.0,
    -1.0,
    -1e-300,
    f64::MIN_POSITIVE,
    5e-324,
    1e-300,
    1e-9,
    0.001,
    0.0469,
    0.05,
    0.5,
    1.0,
    13.0,
    999.0,
    1000.0,
    1000.0001,
    9_007_199_254_740_993.0,
    1e300,
    f64::MAX,
    f64::MIN,
];

/// Hostile whole numbers for functions that take an integer, as `u64`. Convert each to the function's own type
/// with `try_from` and pass the ones that fit (and, for a type that wraps, the wrapped value too).
pub const HOSTILE_U64: [u64; 12] = [
    0,
    1,
    2,
    9,
    12,
    13,
    99,
    255,
    65_535,
    65_536,
    u32::MAX as u64,
    u64::MAX,
];

/// Hostile text for every function that parses a name, a size or a designation.
pub const HOSTILE_TEXT: [&str; 27] = [
    "",
    " ",
    "#",
    "#99",
    "#-1",
    "1/",
    "/2",
    "1//2",
    "1 1/2/3",
    "-1/2",
    "1-",
    "1 -1/2",
    "0.39000",
    "1e5",
    "\u{0}",
    "1/16",
    "99999999999/16",
    "4294967295 1/2",
    "0",
    "-",
    "1.2.3",
    "\u{ff11}/\u{ff12}",
    "NaN",
    "inf",
    "M10x1.5",
    "1/4-20 UNC-2A",
    "\u{1F600}",
];

/// The thread failure of a refused call ([`SolidError::thread_failure`] of its error), `None` when the call gave an
/// answer. A test of why a call is refused matches it: `matches!(failure(&r), Some(ThreadFailure::Invalid { .. }))`.
pub fn failure<T>(r: &crate::Result<T>) -> Option<&ThreadFailure> {
    r.as_ref().err().and_then(SolidError::thread_failure)
}
