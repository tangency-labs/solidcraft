//! Reading resistance spot-weld points from a CSV file (#24180): the file's rows as checked
//! points, or every row's problem with its row number, field and reason. Nothing here places a
//! weld; what a point becomes in the design is decided by the importing command.
//!
//! The file has a header row and one row per point. Columns are found by name, in any order:
//! `x_mm`, `y_mm`, `z_mm` and `diameter_mm` are required; `external_id`, `top_sheet` and `sheets`
//! (names separated by `;`) are optional. Numbers are plain millimetres, whatever unit the design
//! shows. An unknown column is refused, so a misspelt one is not skipped without a word. A missing
//! diameter is an error: none is assumed and none is computed.

use solidcraft_display_units::typed_word;

use crate::weld::{MAX_PICKS, MAX_WELDS, WeldPick, WeldSettings};

/// The columns a file must have.
pub const REQUIRED: &[&str] = &["x_mm", "y_mm", "z_mm", "diameter_mm"];
/// The columns a file may have.
pub const OPTIONAL: &[&str] = &["external_id", "top_sheet", "sheets"];
/// The most rows read: what the design's weld records could hold at most, however the points
/// are grouped. A longer file is refused before its rows are read.
pub const MAX_ROWS: usize = MAX_WELDS * MAX_PICKS;
/// The longest text cell (an id, a sheet's name), in bytes.
pub const MAX_TEXT_BYTES: usize = 256;

/// One point of the file, checked.
#[derive(Clone, Debug, PartialEq)]
pub struct PointRow {
    /// The row in the file, counted from 1 with the header as row 1.
    pub row: usize,
    pub external_id: Option<String>,
    pub point: [f64; 3],
    pub diameter: f64,
    pub top_sheet: Option<String>,
    pub sheets: Vec<String>,
}

/// What is wrong in the file: the row (0 for the file as a whole), the column and the reason.
#[derive(Clone, Debug, PartialEq)]
pub struct RowError {
    pub row: usize,
    pub field: Option<String>,
    pub reason: String,
}

impl std::fmt::Display for RowError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (self.row, &self.field) {
            (0, _) => write!(f, "{}", self.reason),
            (row, Some(field)) => write!(f, "row {row}, `{field}`: {}", self.reason),
            (row, None) => write!(f, "row {row}: {}", self.reason),
        }
    }
}

fn whole(reason: impl Into<String>) -> RowError {
    RowError { row: 0, field: None, reason: reason.into() }
}

/// The settings of a resistance spot weld of `diameter` at `point`: what the record's own
/// validation ([`WeldSettings::validate`]) is asked about, so the limits on sizes, coordinates and
/// picks are the record's and are not repeated here. Sheets named in the file are not in it: the
/// record names another sheet by one of its faces, which the importing command has to find.
pub fn spot_settings(point: [f64; 3], diameter: f64) -> WeldSettings {
    let mut settings = WeldSettings { weld_type: "spot".into(), process: Some("21".into()), ..WeldSettings::default() };
    // The record's default carries a fillet's size: a spot takes its diameter and nothing else.
    settings.size.clear();
    settings.size.insert("d".into(), diameter);
    let pick = WeldPick { point: Some(point), edge: None, face: None, body: None, index: None, name: None, from_edges: None, source: None };
    settings.picks.insert("point".into(), vec![pick]);
    settings
}

/// Read the points of `text`. Every row is checked, and all problems are returned together; one
/// problem anywhere means no points.
pub fn read_points(bytes: &[u8]) -> Result<Vec<PointRow>, Vec<RowError>> {
    let text = std::str::from_utf8(bytes).map_err(|e| vec![whole(format!("the file is not UTF-8 text (first bad byte at {})", e.valid_up_to()))])?;
    let text = crate::csv::line_feeds(text.strip_prefix('\u{feff}').unwrap_or(text));
    let mut records = records(&text).map_err(|e| vec![e])?.into_iter();
    let Some((_, header)) = records.next() else { return Err(vec![whole("the file is empty: it needs a header row")]) };
    let columns = columns(&header).map_err(|e| vec![e])?;
    let rows: Vec<(usize, Vec<String>)> = records.collect();
    if rows.len() > MAX_ROWS {
        return Err(vec![whole(format!("the file has {} rows; at most {MAX_ROWS} can be read", rows.len()))]);
    }
    let mut points = Vec::with_capacity(rows.len());
    let mut errors = Vec::new();
    for (row, cells) in rows {
        match point(row, &cells, &columns) {
            Ok(p) => points.push(p),
            Err(mut e) => errors.append(&mut e),
        }
    }
    if points.is_empty() && errors.is_empty() {
        errors.push(whole("the file has a header row and no points"));
    }
    if errors.is_empty() { Ok(points) } else { Err(errors) }
}

/// The file's records with their row numbers: lines split outside quotes, blank lines left out.
/// A quote left open is an error at the row it opens in.
fn records(text: &str) -> Result<Vec<(usize, Vec<String>)>, RowError> {
    let mut out = Vec::new();
    let (mut row, mut start, mut quoted, mut line) = (1usize, 1usize, false, String::new());
    let close = |line: &mut String, start: usize, out: &mut Vec<(usize, Vec<String>)>| -> Result<(), RowError> {
        let record = line.strip_suffix('\r').unwrap_or(line);
        if !record.trim().is_empty() {
            out.push((start, cells(record, start)?));
        }
        line.clear();
        Ok(())
    };
    for c in text.chars() {
        if c == '"' {
            quoted = !quoted;
        }
        if c == '\n' {
            row += 1;
            if !quoted {
                close(&mut line, start, &mut out)?;
                start = row;
                continue;
            }
        }
        line.push(c);
    }
    if quoted {
        return Err(RowError { row: start, field: None, reason: "a quote is opened and never closed".into() });
    }
    close(&mut line, start, &mut out)?;
    Ok(out)
}

/// The cells of one record: split at commas outside quotes, a quoted cell with its quotes taken
/// off and each doubled quote read as one.
fn cells(record: &str, row: usize) -> Result<Vec<String>, RowError> {
    let mut quoted = false;
    record
        .split(|c| {
            if c == '"' {
                quoted = !quoted;
            }
            c == ',' && !quoted
        })
        .map(|raw| {
            let cell = raw.trim();
            if !cell.contains('"') {
                return Ok(cell.to_string());
            }
            match cell.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
                Some(inner) if inner.split("\"\"").all(|part| !part.contains('"')) => Ok(inner.replace("\"\"", "\"")),
                _ => {
                    Err(RowError { row, field: None, reason: "a quoted cell must start and end with a quote, with quotes inside it doubled".into() })
                }
            }
        })
        .collect()
}

/// Where each known column is in the header.
fn columns(header: &[String]) -> Result<Vec<(usize, &'static str)>, RowError> {
    let mut found: Vec<(usize, &'static str)> = Vec::new();
    for (i, name) in header.iter().enumerate() {
        let Some(known) = REQUIRED.iter().chain(OPTIONAL).find(|k| **k == name.as_str()) else {
            let shown: String = name.chars().take(40).collect();
            return Err(RowError { row: 1, field: None, reason: format!("unknown column `{shown}`; the columns are {}", names()) });
        };
        if found.iter().any(|(_, k)| k == known) {
            return Err(RowError { row: 1, field: Some((*known).to_string()), reason: "the column is there twice".into() });
        }
        found.push((i, known));
    }
    if let Some(missing) = REQUIRED.iter().find(|k| !found.iter().any(|(_, f)| f == *k)) {
        return Err(RowError { row: 1, field: Some((*missing).to_string()), reason: "the column is missing".into() });
    }
    Ok(found)
}

fn names() -> String {
    REQUIRED.iter().chain(OPTIONAL).map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", ")
}

/// One row as a point, or everything wrong with it.
fn point(row: usize, cells: &[String], columns: &[(usize, &'static str)]) -> Result<PointRow, Vec<RowError>> {
    let mut errors = Vec::new();
    let mut err = |field: &str, reason: String| errors.push(RowError { row, field: Some(field.to_string()), reason });
    if cells.len() > columns.len() {
        return Err(vec![RowError { row, field: None, reason: format!("the row has {} cells and the header {}", cells.len(), columns.len()) }]);
    }
    let cell = |name: &str| columns.iter().find(|(_, k)| *k == name).and_then(|(i, _)| cells.get(*i)).map(String::as_str).unwrap_or("");
    let mut number = |name: &str| -> f64 {
        let text = cell(name);
        if text.is_empty() {
            err(name, "the value is missing".into());
            return f64::NAN;
        }
        // Rust reads `nan`, `inf` and `infinity` as numbers; a file's cell must be a finite one.
        match typed_word(text).parse::<f64>() {
            Ok(v) if v.is_finite() => v,
            Ok(_) => {
                err(name, format!("`{}` is not a finite number", shown(text)));
                f64::NAN
            }
            Err(_) => {
                err(name, format!("`{}` is not a number: write plain millimetres, with `.` as the decimal mark and no unit", shown(text)));
                f64::NAN
            }
        }
    };
    let (x, y, z, diameter) = (number("x_mm"), number("y_mm"), number("z_mm"), number("diameter_mm"));
    let mut text = |name: &str| -> Option<String> {
        // A quoted cell keeps the spaces inside its quotes: an id or a name never has them around it.
        let value = cell(name).trim();
        if value.len() > MAX_TEXT_BYTES || value.chars().any(char::is_control) {
            err(name, format!("the text must be at most {MAX_TEXT_BYTES} bytes, with no control characters"));
            return None;
        }
        (!value.is_empty()).then(|| value.to_string())
    };
    let (external_id, top_sheet, sheets) = (text("external_id"), text("top_sheet"), text("sheets"));
    let sheets: Vec<String> = sheets.map(|s| s.split(';').map(|name| name.trim().to_string()).collect()).unwrap_or_default();
    if sheets.iter().any(String::is_empty) {
        err("sheets", "a sheet's name is empty: separate the names with one `;`".into());
    }
    if errors.is_empty() {
        // The record's own limits on the diameter, the coordinates and the picks.
        let settings = spot_settings([x, y, z], diameter);
        if let Err(why) = settings.validate() {
            let field = if settings.picks.values().flatten().any(|p| p.validate().is_err()) { None } else { Some("diameter_mm".to_string()) };
            errors.push(RowError { row, field, reason: why });
        }
    }
    if errors.is_empty() { Ok(PointRow { row, external_id, point: [x, y, z], diameter, top_sheet, sheets }) } else { Err(errors) }
}

/// A cell's text in an error: its first 40 characters.
fn shown(text: &str) -> String {
    text.chars().take(40).collect()
}

#[cfg(test)]
#[path = "weld_import_tests.rs"]
mod tests;
