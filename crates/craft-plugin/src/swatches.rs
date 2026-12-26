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
/// `free` says how many bytes of memory are free, asked before each picture is decoded ([`fits`]).
pub fn check(entries: &[crate::Entry], mut read: impl FnMut(&str) -> Result<Vec<u8>, String>, free: impl Fn() -> Option<u64>) -> Report {
    let mut report = Report::default();
    report.warnings = each(entries, |key, path, kept_side| {
        let image = decode_kept(path, &read(path)?, kept_side, free())?;
        let accepted = if key == IMAGE_KEY { &mut report.pictures } else { &mut report.images };
        accepted.entry(path.to_owned()).or_insert(image);
        Ok(())
    });
    report
}

/// How many bytes at a picture's start tell its file type.
pub const START: u64 = 32;

/// The warnings [`check`] can give with nothing decoded, for a package nobody has approved yet:
/// `start` reads the first [`START`] bytes of the named file. A picture whose start is right and
/// whose rest is broken shows up when the package is checked or installed.
pub fn check_starts(entries: &[crate::Entry], mut start: impl FnMut(&str) -> Result<Vec<u8>, String>) -> Vec<String> {
    each(entries, |_, path, _| of_type(path, &start(path)?).map(|_| ()))
}

/// Calls `accept` with each file the options name, once for each annotation: its key, its path and
/// the size its picture is kept at. The warnings say what was left out and why.
fn each(entries: &[crate::Entry], mut accept: impl FnMut(&str, &str, u32) -> Result<(), String>) -> Vec<String> {
    let mut warnings = Vec::new();
    let mut seen = BTreeSet::new();
    for entry in entries {
        for property in entry.input_schema.get("properties").and_then(Value::as_object).into_iter().flat_map(|p| p.values()) {
            for option in property.get("oneOf").and_then(Value::as_array).into_iter().flatten() {
                for (key, kept_side, what) in [(KEY, SWATCH_KEPT_SIDE, "swatch"), (IMAGE_KEY, IMAGE_KEPT_SIDE, "image")] {
                    let Some(annotation) = option.get(key) else { continue };
                    let Some(path) = annotation.as_str() else {
                        warnings.push(format!("{key}: expected a package PNG or JPEG path; {what} omitted"));
                        continue;
                    };
                    if !seen.insert((key, path)) {
                        continue;
                    }
                    if let Err(why) = format_for(path).and_then(|_| accept(key, path, kept_side)) {
                        warnings.push(format!("{key} {path}: {why}; {what} omitted"));
                    }
                }
            }
        }
    }
    warnings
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
/// enable another decoder. `free` is the free memory in bytes ([`fits`]).
pub fn decode(path: &str, bytes: &[u8], free: Option<u64>) -> Result<Swatch, String> {
    decode_kept(path, bytes, SWATCH_KEPT_SIDE, free)
}

/// The same decoding for an `x-solidcraft-image` picture, kept at most 512 pixels on a side.
pub fn decode_image(path: &str, bytes: &[u8], free: Option<u64>) -> Result<Swatch, String> {
    decode_kept(path, bytes, IMAGE_KEPT_SIDE, free)
}

/// The same decoding for a picture in a plugin panel, kept at most 1024 pixels on a side.
pub fn decode_panel_picture(path: &str, bytes: &[u8], free: Option<u64>) -> Result<Swatch, String> {
    decode_kept(path, bytes, PANEL_KEPT_SIDE, free)
}

/// The memory decoding one pixel may take at once: the file's own colour type, up to 8 bytes, its
/// RGBA copy and what scaling it needs.
const PIXEL_BYTES: u64 = 16;

/// Whether the computer has the memory to decode a `width` × `height` picture: compared with the
/// `free` bytes, and where those are not known, reserved fallibly. A picture that does not fit is
/// refused with a message, never an abort; there is no other limit.
pub fn fits(width: u32, height: u32, free: Option<u64>) -> Result<(), String> {
    let needed = (u64::from(width) * u64::from(height)).saturating_mul(PIXEL_BYTES);
    if let Some(free) = free {
        if needed > free {
            let mb = |bytes: u64| bytes.div_ceil(1 << 20);
            return Err(format!("decoding a {width} × {height} picture needs up to {} MB of memory, and {} MB is free", mb(needed), free >> 20));
        }
        return Ok(());
    }
    let mut probe: Vec<u8> = Vec::new();
    usize::try_from(needed)
        .ok()
        .and_then(|needed| probe.try_reserve_exact(needed).ok())
        .ok_or_else(|| format!("not enough memory to decode a {width} × {height} picture"))
}

/// The file type `path` names, when `bytes`, a file's start or all of it, are of that type.
fn of_type(path: &str, bytes: &[u8]) -> Result<image::ImageFormat, String> {
    let format = format_for(path)?;
    if image::guess_format(bytes).map_err(|e| e.to_string())? != format {
        return Err("contents do not match the PNG or JPEG file type".into());
    }
    Ok(format)
}

/// Decodes `bytes` whatever their size and the picture's, when its pixels fit the free memory.
fn decode_kept(path: &str, bytes: &[u8], kept_side: u32, free: Option<u64>) -> Result<Swatch, String> {
    let format = of_type(path, bytes)?;
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    reader.no_limits();
    let (width, height) = reader.into_dimensions().map_err(|e| format!("invalid image: {e}"))?;
    if width == 0 || height == 0 {
        return Err("an image needs at least one pixel on each side".into());
    }
    fits(width, height, free)?;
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
