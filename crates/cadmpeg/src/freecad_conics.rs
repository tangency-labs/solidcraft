//! cadmpeg 0.7.13 states no solved geometry for a parabola or hyperbola stored as a trimmed
//! curve, so it refuses a whole FreeCAD file when an edge on one has been moved (#45486). An
//! edge carries its own parameter range, so the file says the same without the trim.

use std::io::{Cursor, Read, Write};

/// cadmpeg's words for the refusal.
pub(crate) const REFUSAL: &str = "carrier has no solved geometry";

/// The FreeCAD file `bytes` with the trims of its stored parabolas and hyperbolas taken off.
/// `None` when it has none, or isn't a zip that can be written again within `limit` bytes of
/// shapes.
pub(crate) fn untrimmed(bytes: &[u8], limit: u64) -> Option<Vec<u8>> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let (mut left, mut changed) = (limit, false);
    for index in 0..zip.len() {
        let name = zip.name_for_index(index)?.ok()?.into_owned();
        let mut shape = None;
        if name.to_ascii_lowercase().ends_with(".brp") {
            let mut text = Vec::new();
            zip.by_index(index).ok()?.take(left.saturating_add(1)).read_to_end(&mut text).ok()?;
            left = left.checked_sub(text.len() as u64)?;
            // A binary shape is not text and stays as it is.
            shape = String::from_utf8(text).ok().and_then(|text| without_trims(&text));
        }
        match shape {
            Some(text) => {
                out.start_file(name, options).ok()?;
                out.write_all(text.as_bytes()).ok()?;
                changed = true;
            }
            None => out.raw_copy_file(zip.by_index_raw(index).ok()?).ok()?,
        }
    }
    if !changed {
        return None;
    }
    Some(out.finish().ok()?.into_inner())
}

/// A stored shape's text without the trim lines ("8 first last") of its parabolas ("4 ...") and
/// hyperbolas ("5 ...") in the table of 3D curves. `None` when there are none.
fn without_trims(text: &str) -> Option<String> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let start = lines.iter().position(|l| l.starts_with("Curves "))?;
    let end = start + lines[start..].iter().position(|l| l.starts_with("Polygon3D "))?;
    let mut keep = vec![true; lines.len()];
    // From the end of the table, so that a trim of a trim goes too.
    let mut on_conic = false;
    for i in (start + 1..end).rev() {
        let words: Vec<&str> = lines[i].split_whitespace().collect();
        match (words.first().copied(), words.len()) {
            (Some("4"), 14) | (Some("5"), 15) => on_conic = true,
            (Some("8"), 3) if on_conic => keep[i] = false,
            _ => on_conic = false,
        }
    }
    if keep.iter().all(|&k| k) {
        return None;
    }
    Some(lines.iter().zip(keep).filter_map(|(line, keep)| keep.then_some(*line)).collect())
}
