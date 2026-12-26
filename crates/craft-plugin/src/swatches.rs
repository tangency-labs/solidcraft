//! Optional package artwork. Bad swatches produce warnings, never manifest errors.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;

pub const KEY: &str = "x-solidcraft-swatch";

/// The annotation for a larger picture of an option (a part, say) that the choice list shows as a
/// thumbnail and bigger for the highlighted option. Same package rules as a swatch.
pub const IMAGE_KEY: &str = "x-solidcraft-image";

/// The size, in pixels on its longer side, a decoded swatch is kept at for drawing. Artwork of
/// any file size and any number of pixels is read; this only says how big the app keeps it.
const SWATCH_KEPT_SIDE: u32 = 256;
/// The same for an `x-solidcraft-image` picture.
const IMAGE_KEPT_SIDE: u32 = 512;
/// The same for a picture a plugin panel shows, which can be as wide as the panel.
const PANEL_KEPT_SIDE: u32 = 1024;

/// Decoded once at package load, independent of any UI or theme.
#[derive(Clone, Debug)]
pub struct Swatch {
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
}

#[derive(Debug, Default)]
pub struct Report {
    /// Accepted `x-solidcraft-swatch` artwork, by package path.
    pub images: BTreeMap<String, Swatch>,
    /// Accepted `x-solidcraft-image` pictures, by package path. Kept apart from the swatches: one
    /// file may pass the picture limits and fail the swatch ones.
    pub pictures: BTreeMap<String, Swatch>,
    pub warnings: Vec<String>,
}

/// Only `oneOf` options of entry properties carry swatches. The reader receives checked paths;
/// archive callers look up bytes in their already checked package, folder callers use `read_file`.
pub fn check(entries: &[crate::Entry], mut read: impl FnMut(&str) -> Result<Vec<u8>, String>) -> Report {
    let mut report = Report::default();
    let mut seen = BTreeSet::new();
    for entry in entries {
        for property in entry.input_schema.get("properties").and_then(Value::as_object).into_iter().flat_map(|p| p.values()) {
            for option in property.get("oneOf").and_then(Value::as_array).into_iter().flatten() {
                for (key, kept_side, what) in [(KEY, SWATCH_KEPT_SIDE, "swatch"), (IMAGE_KEY, IMAGE_KEPT_SIDE, "image")] {
                    let Some(annotation) = option.get(key) else { continue };
                    let Some(path) = annotation.as_str() else {
                        report.warnings.push(format!("{key}: expected a package PNG or JPEG path; {what} omitted"));
                        continue;
                    };
                    if !seen.insert((key, path)) {
                        continue;
                    }
                    let image = format_for(path).and_then(|_| read(path)).and_then(|bytes| decode_kept(path, &bytes, kept_side));
                    match image {
                        Ok(image) => {
                            let accepted = if key == IMAGE_KEY { &mut report.pictures } else { &mut report.images };
                            accepted.entry(path.to_owned()).or_insert(image);
                        }
                        Err(why) => report.warnings.push(format!("{key} {path}: {why}; {what} omitted")),
                    }
                }
            }
        }
    }
    report
}

fn format_for(path: &str) -> Result<image::ImageFormat, String> {
    if !path.split('/').all(|part| {
        !part.is_empty() && part != "." && part != ".." && part.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
    }) {
        return Err("not a relative PNG or JPEG path inside the package".into());
    }
    match Path::new(path).extension().and_then(|e| e.to_str()) {
        Some("png") => Ok(image::ImageFormat::Png),
        Some("jpg" | "jpeg") => Ok(image::ImageFormat::Jpeg),
        _ => Err("only .png, .jpg and .jpeg files are allowed".into()),
    }
}

/// Decodes a swatch, any size, kept at most 256 pixels on a side. A misleading suffix cannot
/// enable another decoder.
pub fn decode(path: &str, bytes: &[u8]) -> Result<Swatch, String> {
    decode_kept(path, bytes, SWATCH_KEPT_SIDE)
}

/// The same decoding for an `x-solidcraft-image` picture, kept at most 512 pixels on a side.
pub fn decode_image(path: &str, bytes: &[u8]) -> Result<Swatch, String> {
    decode_kept(path, bytes, IMAGE_KEPT_SIDE)
}

/// The same decoding for a picture in a plugin panel, kept at most 1024 pixels on a side.
pub fn decode_panel_picture(path: &str, bytes: &[u8]) -> Result<Swatch, String> {
    decode_kept(path, bytes, PANEL_KEPT_SIDE)
}

/// Decodes `bytes` whatever their size and the picture's. A picture whose pixels the computer
/// cannot hold is refused with a message, never an abort: the memory for the pixels the header
/// claims is reserved, fallibly, before the decoder allocates it.
fn decode_kept(path: &str, bytes: &[u8], kept_side: u32) -> Result<Swatch, String> {
    let format = format_for(path)?;
    if image::guess_format(bytes).map_err(|e| e.to_string())? != format {
        return Err("contents do not match the PNG or JPEG file type".into());
    }
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    reader.no_limits();
    let (width, height) = reader.into_dimensions().map_err(|e| format!("invalid image: {e}"))?;
    if width == 0 || height == 0 {
        return Err("an image needs at least one pixel on each side".into());
    }
    // Decoding may hold the file's own colour type and the RGBA copy at once.
    let needed = usize::try_from(u64::from(width) * u64::from(height))
        .ok()
        .and_then(|pixels| pixels.checked_mul(8))
        .ok_or_else(|| format!("a {width} × {height} picture is more than this computer can address"))?;
    let mut probe: Vec<u8> = Vec::new();
    probe.try_reserve_exact(needed).map_err(|_| format!("not enough memory to decode a {width} × {height} picture"))?;
    drop(probe);
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    reader.no_limits();
    let mut pixels = reader.decode().map_err(|e| format!("invalid image: {e}"))?.into_rgba8();
    let (width, height) = (pixels.width(), pixels.height());
    let longest = width.max(height);
    if longest > kept_side {
        let scaled = |n: u32| ((u64::from(n) * u64::from(kept_side)) / u64::from(longest)).max(1) as u32;
        pixels = image::imageops::resize(&pixels, scaled(width), scaled(height), image::imageops::FilterType::Triangle);
    }
    Ok(Swatch { size: [pixels.width() as usize, pixels.height() as usize], rgba: pixels.into_raw() })
}

/// No links or traversal, resolved inside the package. Any size: a file the computer cannot hold
/// in memory is refused with a message, never an abort.
pub fn read_file(dir: &Path, relative: &str) -> Result<Vec<u8>, String> {
    read_artwork(dir, relative)
}

/// The same read for any package artwork.
pub fn read_artwork(dir: &Path, relative: &str) -> Result<Vec<u8>, String> {
    format_for(relative)?;
    let root = dir.canonicalize().map_err(|e| e.to_string())?;
    let mut path = root.clone();
    for part in relative.split('/') {
        path.push(part);
        if std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?.file_type().is_symlink() {
            return Err("a link is not a package picture".into());
        }
    }
    let resolved = path.canonicalize().map_err(|e| e.to_string())?;
    if !resolved.starts_with(&root) {
        return Err("path leaves the package".into());
    }
    let meta = std::fs::metadata(&resolved).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("not a file".into());
    }
    let file = std::fs::File::open(resolved).map_err(|e| e.to_string())?;
    crate::read_all(file, meta.len()).map_err(|e| e.to_string())
}
