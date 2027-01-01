//! Preview one column without changing the study or fitting a process (#36588).

use cad_geom::production::Distribution;
use solidcraft_doc::{csv, expr};
use solidcraft_feature_tolerance::study::MAX_NAME;

use crate::schema::tolerance_study::{MeasuredSize, MeasurementInput, MeasurementKind, MeasurementPreview, RejectedMeasurement};

pub(super) const MAX_BYTES: usize = 256 * 1024;
const MAX_ROWS: usize = 4096;
const MAX_COLUMNS: usize = 128;

/// One physical line per record. A broken quote makes the start of the next record
/// ambiguous, so refuse the text rather than reading a continuation as another size.
pub(super) fn fields(line: &str, separator: char) -> Result<Vec<String>, &'static str> {
    let mut quoted = false;
    let parts = line.split(|c| {
        if c == '"' {
            quoted = !quoted;
        }
        !quoted && c == separator
    });
    let mut fields = Vec::new();
    for field in parts {
        if fields.len() == MAX_COLUMNS {
            return Err("at most 128 columns are allowed");
        }
        let field = field.trim();
        if !field.contains('"') {
            fields.push(field.to_owned());
            continue;
        }
        let inner = field.strip_prefix('"').and_then(|s| s.strip_suffix('"')).ok_or("invalid quotes or a multiline field")?;
        if inner.split("\"\"").any(|s| s.contains('"')) {
            return Err("double a quote inside a quoted field");
        }
        fields.push(inner.replace("\"\"", "\""));
    }
    Ok(fields)
}

pub(super) fn size(text: &str, scale: f64, offset: f64) -> Result<f64, &'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Err("missing measurement");
    }
    let value = text.parse::<f64>().map_err(|_| "expected a number without a unit")?;
    // Parsing an exponent below the representable range can return a successful zero.
    if value == 0.0 && text.bytes().take_while(|b| !matches!(b, b'e' | b'E')).any(|b| matches!(b, b'1'..=b'9')) {
        return Err("the measurement is too small to represent");
    }
    let mm = value * scale;
    let size = mm + offset;
    if !size.is_finite() {
        return Err("the size must be finite in mm");
    }
    if value != 0.0 && size == offset {
        return Err("the measurement is too small to resolve in mm");
    }
    Ok(size)
}

pub(super) fn read(input: MeasurementInput, nominal: f64) -> Result<MeasurementPreview, String> {
    let MeasurementInput { variable, column, unit, kind, source, csv } = input;
    if csv.len() > MAX_BYTES {
        return Err(format!("use at most {MAX_BYTES} bytes of CSV text"));
    }
    if source
        .as_deref()
        .is_some_and(|s| s.trim().is_empty() || s.chars().nth(MAX_NAME).is_some() || s.contains(['/', '\\']) || s.contains(char::is_control))
    {
        return Err(format!("give a source label of 1 to {MAX_NAME} characters without a path"));
    }
    let unit = unit.trim().to_owned();
    let Some((expr::Kind::Length, scale)) = expr::unit_info(&unit) else {
        return Err("give a length unit such as mm or in".into());
    };
    let offset = match kind {
        MeasurementKind::Size => 0.0,
        MeasurementKind::Deviation => nominal,
    };
    let text = csv::line_feeds(csv.strip_prefix('\u{feff}').unwrap_or(&csv));
    let mut lines = text.lines();
    let header = lines.next().ok_or("give a header and at least one measurement")?;
    let separator = csv::separator(header);
    let headings = fields(header, separator).map_err(|why| format!("line 1: {why}"))?;
    let mut matches = headings.iter().enumerate().filter(|(_, h)| h.trim() == column);
    let Some((index, _)) = matches.next() else {
        return Err("the selected column is missing from the header".into());
    };
    if column.is_empty() || matches.next().is_some() {
        return Err("choose a nonempty heading that occurs exactly once".into());
    }

    let mut accepted = Vec::new();
    let mut rejected = Vec::new();
    for (i, row) in lines.enumerate() {
        if i >= MAX_ROWS {
            return Err(format!("use at most {MAX_ROWS} data rows"));
        }
        let line = i + 2;
        let cells = fields(row, separator).map_err(|why| format!("line {line}: {why}"))?;
        let reading = match cells.get(index) {
            Some(cell) if cells.len() == headings.len() => size(cell, scale, offset),
            _ => Err("the column count differs from the header"),
        };
        match reading {
            Ok(size_mm) => accepted.push(MeasuredSize { line, size_mm }),
            Err(why) => rejected.push(RejectedMeasurement { line, reason: why.into() }),
        }
    }

    let count = accepted.len();
    if count == 0 {
        return Err(match rejected.first() {
            Some(row) => format!("no usable measurements. Line {}: {}", row.line, row.reason),
            None => "give at least one measurement below the header".into(),
        });
    }
    let law = Distribution::empirical(accepted.iter().map(|row| row.size_mm).collect()).ok_or("the mean or variance is out of range")?;
    let (mean_mm, sigma) = law.moments();
    let population_variance_mm2 = sigma * sigma;
    let sample_variance_mm2 = (count > 1).then(|| population_variance_mm2 * (count as f64 / (count - 1) as f64));
    if sample_variance_mm2.is_some_and(|v| !v.is_finite()) {
        return Err("the sample variance is out of range".into());
    }
    Ok(MeasurementPreview { variable, column, unit, kind, source, count, accepted, rejected, mean_mm, population_variance_mm2, sample_variance_mm2 })
}
