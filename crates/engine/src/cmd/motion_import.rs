//! `motion.study`'s `file`: a recorded trajectory (a CSV or JSON table of joint values over time)
//! becomes the study's keys, one per mapped column, at the time the file gives each sample.
//!
//! Why a `file` on `motion.study` and not a command of its own: the import is the study's keys
//! made from another source, so it keeps the study's naming, editing (`study`), undo step and
//! reply; and the agent chat gate already asks for a parameter named `file`, while
//! `control_pending` counts `motion.study` as a design change, not as a write of a file.

use std::collections::{BTreeMap, HashSet};

use serde_json::Value;
use solidcraft_doc::joints::JointKind;
use solidcraft_doc::motion::StudyKey;

use super::joint_id;
use crate::params::bad;
use crate::{EngineError, Result, Session};

/// The largest trajectory file read.
const MAX_BYTES: usize = 8 << 20;
/// The most samples (rows) a trajectory has: a key takes at most this many points.
const MAX_ROWS: usize = 10_000;
/// The most columns a trajectory file has.
const MAX_COLUMNS: usize = 1000;
/// The most steps a study's timeline has.
const MAX_STEPS: f64 = 100_000.0;
/// Joint values and steps are read only while smaller than this in size.
const MAX_VALUE: f64 = 1e9;

/// What a trajectory file makes: the keys, and the time base they are in.
pub(super) struct Trajectory {
    pub keys: Vec<StudyKey>,
    /// Steps per second.
    pub rate_hz: f64,
    pub steps: u32,
    /// The time from the file's first sample to its last, in seconds: the first sample is time 0.
    pub duration_s: f64,
}

/// How many steps a trajectory of `duration_s` seconds takes at `rate_hz`, rounded up so that its
/// last sample is never past the last step: 1 to 100 000.
fn import_steps(duration_s: f64, rate_hz: f64) -> std::result::Result<u32, String> {
    let steps = time_to_step(duration_s, rate_hz).ceil();
    if steps.is_finite() && (1.0..=MAX_STEPS).contains(&steps) {
        Ok(steps as u32)
    } else {
        Err(format!("{duration_s} s at {rate_hz} steps per second is {steps} steps; a study has 1…100000"))
    }
}

/// The step at `time_s` seconds when a step takes `1 / rate_hz` seconds: the product, with the
/// rounding noise of the multiplication (`0.3 * 10`) taken off.
pub(super) fn time_to_step(time_s: f64, rate_hz: f64) -> f64 {
    (time_s * rate_hz * 1e9).round() / 1e9
}

/// How many steps `duration_s` seconds take at `rate_hz`: 1 to 100 000.
pub(super) fn steps_for(duration_s: f64, rate_hz: f64) -> std::result::Result<u32, String> {
    let steps = (duration_s * rate_hz).round();
    if steps.is_finite() && (1.0..=MAX_STEPS).contains(&steps) {
        Ok(steps as u32)
    } else {
        Err(format!("{duration_s} s at {rate_hz} steps per second is {steps} steps; a study has 1…100000"))
    }
}

enum Cell {
    Number(f64),
    Text,
}

/// A file's columns, each as long as the file has rows.
struct Table {
    columns: Vec<(String, Vec<Cell>)>,
}

impl Table {
    fn rows(&self) -> usize {
        self.columns.first().map_or(0, |(_, cells)| cells.len())
    }

    fn names(&self) -> String {
        self.columns.iter().map(|(name, _)| name.as_str()).take(20).collect::<Vec<_>>().join(", ")
    }

    /// A column's numbers; a cell that is not a finite number fails with its row.
    fn numbers(&self, name: &str) -> std::result::Result<Vec<f64>, String> {
        let (_, cells) = self
            .columns
            .iter()
            .find(|(column, _)| column == name)
            .ok_or_else(|| format!("no column `{name}` in the file (it has: {})", self.names()))?;
        cells
            .iter()
            .enumerate()
            .map(|(i, cell)| match cell {
                Cell::Number(x) if x.is_finite() => Ok(*x),
                _ => Err(format!("column `{name}`, row {}: not a finite number", i + 1)),
            })
            .collect()
    }
}

/// The fields of one CSV line: comma separated, a field optionally in double quotes (`""` is a
/// quote inside one). `line` is the file's line number, for the message.
fn csv_fields(text: &str, line: usize) -> std::result::Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    loop {
        let mut field = String::new();
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }
        if chars.peek() == Some(&'"') {
            chars.next();
            loop {
                match chars.next() {
                    Some('"') if chars.peek() == Some(&'"') => {
                        chars.next();
                        field.push('"');
                    }
                    Some('"') => break,
                    Some(c) => field.push(c),
                    None => return Err(format!("line {line}: a quoted field is not closed")),
                }
            }
            while chars.peek().is_some_and(|c| c.is_whitespace()) {
                chars.next();
            }
            match chars.next() {
                None => {
                    out.push(field);
                    return Ok(out);
                }
                Some(',') => out.push(field),
                Some(_) => return Err(format!("line {line}: text after a closing quote")),
            }
        } else {
            loop {
                match chars.next() {
                    None => {
                        out.push(field.trim().to_string());
                        return Ok(out);
                    }
                    Some(',') => {
                        out.push(field.trim().to_string());
                        break;
                    }
                    Some('"') => return Err(format!("line {line}: a quote inside an unquoted field")),
                    Some(c) => field.push(c),
                }
            }
        }
    }
}

/// Split CSV text into non-blank records, preserving newlines inside quoted fields.
fn csv_records(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let (mut line, mut rec_line, mut start) = (1usize, 1usize, 0usize);
    let (mut in_quotes, mut prev_cr) = (false, false);
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' {
            in_quotes = !in_quotes;
            prev_cr = false;
        } else if (b == b'\r' || b == b'\n') && !in_quotes {
            let rec = &text[start..i];
            if !rec.trim().is_empty() {
                out.push((rec_line, rec));
            }
            if b == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
                i += 1;
            }
            line += 1;
            start = i + 1;
            rec_line = line;
            prev_cr = false;
        } else if b == b'\n' || b == b'\r' {
            if !(b == b'\n' && prev_cr) {
                line += 1;
            }
            prev_cr = b == b'\r';
        } else {
            prev_cr = false;
        }
        i += 1;
    }
    if start < text.len() {
        let rec = &text[start..];
        if !rec.trim().is_empty() {
            out.push((rec_line, rec));
        }
    }
    out
}

/// A CSV file: a header row naming the columns, then one row per sample; blank lines are skipped.
fn csv_table(text: &str) -> std::result::Result<Table, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = csv_records(text).into_iter();
    let (line_no, header) = lines.next().ok_or("the file is empty")?;
    let names = csv_fields(header, line_no)?;
    if names.iter().any(String::is_empty) {
        return Err(format!("line {line_no}: a column has no name"));
    }
    if names.len() > MAX_COLUMNS {
        return Err(format!("more than {MAX_COLUMNS} columns"));
    }
    let mut seen = HashSet::new();
    if let Some(name) = names.iter().find(|name| !seen.insert(name.as_str())) {
        return Err(format!("the column `{name}` is named twice"));
    }
    let mut columns: Vec<(String, Vec<Cell>)> = names.into_iter().map(|name| (name, Vec::new())).collect();
    for (line_no, line) in lines {
        if columns.first().is_some_and(|(_, cells)| cells.len() >= MAX_ROWS) {
            return Err(format!("more than {MAX_ROWS} rows"));
        }
        let fields = csv_fields(line, line_no)?;
        if fields.len() != columns.len() {
            return Err(format!("line {line_no}: {} fields, the header has {}", fields.len(), columns.len()));
        }
        for ((_, cells), field) in columns.iter_mut().zip(fields) {
            cells.push(field.parse::<f64>().map_or(Cell::Text, Cell::Number));
        }
    }
    Ok(Table { columns })
}

fn json_cell(v: &Value) -> Cell {
    v.as_f64().map_or(Cell::Text, Cell::Number)
}

/// A JSON file: `{"<column>": [values…], …}` (every list as long as the others), or a list of
/// rows, each an object with the same columns.
fn json_table(text: &str) -> std::result::Result<Table, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| format!("not valid JSON: {e}"))?;
    let columns: Vec<(String, Vec<Cell>)> = match value {
        Value::Object(fields) => {
            if fields.len() > MAX_COLUMNS {
                return Err(format!("more than {MAX_COLUMNS} columns"));
            }
            let mut columns = Vec::new();
            for (name, column) in fields {
                if let Value::Array(cells) = column {
                    if cells.len() > MAX_ROWS {
                        return Err(format!("more than {MAX_ROWS} rows"));
                    }
                    columns.push((name, cells.iter().map(json_cell).collect::<Vec<_>>()));
                }
            }
            if let Some((name, _)) = columns.iter().find(|(_, cells)| columns.first().is_some_and(|(_, first)| first.len() != cells.len())) {
                return Err(format!("the lists are not all as long: `{name}` differs from the first"));
            }
            columns
        }
        Value::Array(rows) => {
            if rows.len() > MAX_ROWS {
                return Err(format!("more than {MAX_ROWS} rows"));
            }
            let first = rows.first().and_then(Value::as_object).ok_or("a list of rows must hold objects")?;
            if first.len() > MAX_COLUMNS {
                return Err(format!("more than {MAX_COLUMNS} columns"));
            }
            let mut columns: Vec<(String, Vec<Cell>)> = first.keys().map(|name| (name.clone(), Vec::new())).collect();
            for (i, row) in rows.iter().enumerate() {
                let fields = row.as_object().ok_or_else(|| format!("row {}: not an object", i + 1))?;
                if fields.len() != columns.len() {
                    return Err(format!("row {}: {} fields, the first row has {}", i + 1, fields.len(), columns.len()));
                }
                for (name, cells) in &mut columns {
                    cells.push(json_cell(fields.get(name.as_str()).ok_or_else(|| format!("row {}: no `{name}`", i + 1))?));
                }
            }
            columns
        }
        _ => return Err("JSON must be {\"<column>\": [values…]} or a list of row objects".into()),
    };
    Ok(Table { columns })
}

/// What one unit multiplies to in the joint's own unit (radians, mm).
fn unit_factor(unit: Option<&str>, angle: bool) -> std::result::Result<f64, String> {
    match (angle, unit) {
        (true, None | Some("deg")) => Ok(std::f64::consts::PI / 180.0),
        (true, Some("rad")) => Ok(1.0),
        (false, None | Some("mm")) => Ok(1.0),
        (false, Some("m")) => Ok(1000.0),
        (true, Some(u)) => Err(format!("`{u}` is not a unit of an angle (deg or rad)")),
        (false, Some(u)) => Err(format!("`{u}` is not a unit of a distance (mm or m)")),
    }
}

/// The value at `time` of the samples `(times[i], values[i])`: linear between them, held before the
/// first and after the last.
fn sample_at(times: &[f64], values: &[f64], time: f64) -> f64 {
    let after = times.partition_point(|t| *t <= time);
    let before = after.checked_sub(1).and_then(|i| times.get(i).zip(values.get(i)));
    match (before, times.get(after).zip(values.get(after))) {
        (Some((t0, v0)), Some((t1, v1))) => v0 + (v1 - v0) * (time - t0) / (t1 - t0),
        (Some((_, v)), None) | (None, Some((_, v))) => *v,
        (None, None) => 0.0,
    }
}

/// The key `p`'s `file` makes for `motion.study` (see [`Params`](crate::schema::motion::MotionStudyParams)):
/// its `columns`, `time_column`, `units`, `zero_offset` and `format`, resampled to `resample_hz`
/// when that is given. The file's first sample is time 0 (a file that starts at 5 s starts the study
/// at 0 s), and the timeline has the steps that reach its last sample, rounded up. Nothing is changed.
pub(super) fn read(s: &Session, p: &Value, cmd: &str, resample_hz: Option<f64>) -> Result<Trajectory> {
    let file =
        p.get("file").and_then(Value::as_str).filter(|f| !f.trim().is_empty() && f.len() < 4096).ok_or_else(|| bad(cmd, "`file` must be a path"))?;
    let columns = p
        .get("columns")
        .and_then(Value::as_object)
        .filter(|c| !c.is_empty())
        .ok_or_else(|| bad(cmd, "`columns` must say which joint each column drives: {\"<column>\": \"<joint>\"}"))?;
    let time_column = match p.get("time_column") {
        None | Some(Value::Null) => "time",
        Some(Value::String(t)) if !t.is_empty() => t.as_str(),
        Some(_) => return Err(bad(cmd, "`time_column` must be a column name")),
    };
    let units: BTreeMap<&str, &str> = match p.get("units") {
        None | Some(Value::Null) => BTreeMap::new(),
        Some(Value::Object(o)) => o
            .iter()
            .map(|(column, unit)| {
                unit.as_str()
                    .map(|u| (column.as_str(), u))
                    .ok_or_else(|| bad(cmd, format!("the unit of `{column}` must be text (deg, rad, mm or m)")))
            })
            .collect::<Result<_>>()?,
        Some(_) => return Err(bad(cmd, "`units` must map a column to its unit: {\"<column>\": \"deg\"}")),
    };
    if let Some(column) = units.keys().find(|column| !columns.contains_key(**column)) {
        return Err(bad(cmd, format!("`units` names `{column}`, which `columns` does not map to a joint")));
    }
    let zero_offset = match p.get("zero_offset") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`zero_offset` must be true or false")),
    };
    // (column, joint, factor to the joint's unit, is_angle)
    let mut driven: Vec<(&str, u64, f64, bool)> = Vec::new();
    for (column, target) in columns {
        if column == time_column {
            return Err(bad(cmd, format!("the time column `{column}` cannot drive a joint")));
        }
        let joint = joint_id(s, Some(target), cmd)?;
        let kind = s.doc.assembly.joints.iter().find(|j| j.id == joint).map_or(JointKind::Rigid, |j| j.kind);
        let name = target.as_str().map_or_else(|| target.to_string(), str::to_string);
        if kind.dofs().is_empty() {
            return Err(bad(cmd, format!("joint `{name}` has no moving value for column `{column}`")));
        }
        if driven.iter().any(|(_, j, _, _)| *j == joint) {
            return Err(bad(cmd, format!("joint `{name}` is driven by two columns")));
        }
        let is_angle = kind.is_angle(0);
        let factor = unit_factor(units.get(column.as_str()).copied(), is_angle).map_err(|e| bad(cmd, format!("column `{column}`: {e}")))?;
        driven.push((column.as_str(), joint, factor, is_angle));
    }
    let extension = std::path::Path::new(file).extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    let format = match p.get("format") {
        None | Some(Value::Null) => extension.unwrap_or_default(),
        Some(Value::String(f)) => f.to_ascii_lowercase(),
        Some(_) => return Err(bad(cmd, "`format` must be csv or json")),
    };
    if format != "csv" && format != "json" {
        return Err(bad(cmd, "`format` must be csv or json (left out, the file's extension says: .csv or .json)"));
    }
    let bytes = solidcraft_io::vfs::read_design_path(file, s.path.as_deref(), MAX_BYTES).map_err(|e| EngineError::Other(format!("{file}: {e}")))?;
    let text = String::from_utf8(bytes).map_err(|_| bad(cmd, format!("{file}: not UTF-8 text")))?;
    let table = if format == "csv" { csv_table(&text) } else { json_table(&text) }.map_err(|e| bad(cmd, format!("{file}: {e}")))?;
    let rows = table.rows();
    if rows < 2 {
        return Err(bad(cmd, format!("{file}: a trajectory needs at least 2 rows")));
    }
    let times = table.numbers(time_column).map_err(|e| bad(cmd, e))?;
    if let Some(i) = times.iter().position(|t| *t < 0.0) {
        return Err(bad(cmd, format!("column `{time_column}`, row {}: a time cannot be negative", i + 1)));
    }
    if let Some(i) = times.windows(2).position(|w| matches!(w, [a, b] if b <= a)) {
        return Err(bad(cmd, format!("column `{time_column}`, row {}: time does not increase (it must grow from row to row)", i + 2)));
    }
    if let Some(i) = times.iter().position(|t| *t >= MAX_VALUE) {
        return Err(bad(cmd, format!("column `{time_column}`, row {}: a time must be below 1e9 seconds", i + 1)));
    }
    let (Some(&first), Some(&last)) = (times.first(), times.last()) else { return Err(bad(cmd, "the file has no samples")) };
    // The first sample is time 0, whatever time the file starts at.
    let duration = last - first;
    let times: Vec<f64> = times.iter().map(|t| t - first).collect();
    let rate = match resample_hz {
        Some(rate) => rate,
        None => (rows - 1) as f64 / duration,
    };
    if !(rate.is_finite() && rate > 0.0 && (1.0 / rate).is_finite()) {
        return Err(bad(cmd, "`sample_rate_hz` must be above 0"));
    }
    if rate >= MAX_VALUE {
        return Err(bad(cmd, format!("{file}: the file's own rate, {rate} steps per second, is too high; give `sample_rate_hz` to resample")));
    }
    let steps = import_steps(duration, rate).map_err(|e| bad(cmd, format!("{file}: {e}; give `sample_rate_hz` to resample")))?;
    if resample_hz.is_some() && steps as usize + 1 > MAX_ROWS {
        return Err(bad(
            cmd,
            format!("{file}: resampling to {rate} Hz makes {} points a key; at most {MAX_ROWS} (lower `sample_rate_hz`)", steps + 1),
        ));
    }
    let mut keys = Vec::with_capacity(driven.len());
    for (column, joint, factor, is_angle) in driven {
        let raw = table.numbers(column).map_err(|e| bad(cmd, e))?;
        let offset = if zero_offset { raw.first().copied().unwrap_or(0.0) } else { 0.0 };
        let values: Vec<f64> = raw.iter().map(|v| (v - offset) * factor).collect();
        if values.iter().any(|v| v.abs() >= MAX_VALUE || (is_angle && v.to_degrees().abs() >= MAX_VALUE)) {
            return Err(bad(cmd, format!("column `{column}`: values must be within ±1e9")));
        }
        let points: Vec<(f64, f64)> = if resample_hz.is_some() {
            (0..=steps).map(|k| (f64::from(k), sample_at(&times, &values, f64::from(k) / rate))).collect()
        } else {
            times.iter().zip(&values).map(|(t, v)| (time_to_step(*t, rate), *v)).collect()
        };
        keys.push(StudyKey { joint, index: 0, points, exprs: Vec::new(), easings: Vec::new(), curves: Vec::new() });
    }
    Ok(Trajectory { keys, rate_hz: rate, steps, duration_s: duration })
}
