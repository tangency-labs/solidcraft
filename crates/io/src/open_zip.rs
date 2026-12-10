//! Bounded in-memory archive opening. No archive path is used as a filesystem path.
use std::io::{Cursor, Read};

pub const MAX_TOTAL_BYTES: u64 = 256 << 20;
pub const MAX_ENTRIES: usize = 1024;
pub const MAX_COMPRESSION_RATIO: u64 = 200;

#[derive(Debug)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    pub format: &'static str,
    pub bytes: Vec<u8>,
}

/// Future Pack Design recognition belongs here, before ordinary entry selection.
/// Packs need a main design and a resolver for linked designs; ordinary zips never guess one.
pub fn read(bytes: &[u8]) -> Result<Vec<Entry>, String> {
    let mut total = 0;
    let mut count = 0;
    let mut found = Vec::new();
    let mut entries = Vec::new();
    read_level(bytes, "", 0, &mut total, &mut count, &mut found, &mut entries)?;
    if entries.is_empty() {
        return Err(format!("No supported files in the zip. Found: {}", found.join(", ")));
    }
    Ok(entries)
}

fn read_level(
    bytes: &[u8],
    prefix: &str,
    depth: u8,
    total: &mut u64,
    count: &mut usize,
    found: &mut Vec<String>,
    entries: &mut Vec<Entry>,
) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("Cannot read zip: {e}"))?;
    *count = count.checked_add(archive.len()).filter(|n| *n <= MAX_ENTRIES).ok_or("Too many entries in zip")?;
    if archive.has_duplicate_names() {
        return Err("Duplicate names in zip".into());
    }
    for index in 0..archive.len() {
        let raw = archive.by_index_raw(index).map_err(|e| format!("Cannot read zip entry: {e}"))?;
        let name = String::from_utf8_lossy(raw.name_raw()).into_owned();
        if raw.encrypted() {
            return Err(format!("Encrypted zip entry is not supported: {name}"));
        }
        if crate::safe_zip::checked_path(&name).is_err() {
            continue;
        }
        if raw.is_dir() {
            continue;
        }
        if raw.is_symlink() {
            return Err(format!("Symbolic link in zip: {name}"));
        }
        if raw.size() > raw.compressed_size().max(1).saturating_mul(MAX_COMPRESSION_RATIO) {
            return Err(format!("Zip compression ratio exceeds the limit: {name}"));
        }
        let room = MAX_TOTAL_BYTES.checked_sub(*total).ok_or("Zip size exceeds the limit")?;
        if raw.size() > room {
            return Err("Zip size exceeds the limit".into());
        }
        let expected = raw.size();
        drop(raw);
        let mut entry = archive.by_index(index).map_err(|e| format!("Cannot read zip entry: {e}"))?;
        let mut data = Vec::new();
        (&mut entry).take(room + 1).read_to_end(&mut data).map_err(|e| format!("Cannot inflate {name}: {e}"))?;
        if data.len() as u64 > room || data.len() as u64 != expected {
            return Err("Zip entry size exceeds or disagrees with its limit".into());
        }
        *total += data.len() as u64;
        let name = format!("{prefix}{name}");
        found.push(name.clone());
        if crate::is_zip_path(&name) {
            if depth >= 1 {
                return Err("Zip nesting exceeds one level".into());
            }
            read_level(&data, &format!("{name}/"), depth + 1, total, count, found, entries)?;
        } else if let Some(format) = crate::formats::import_for_path(&name) {
            entries.push(Entry { name, size: expected, format: format.id, bytes: data });
        }
    }
    Ok(())
}

/// Give existing path importers a private, temporary file, including on the browser VFS.
pub fn with_entry<T>(entry: &Entry, f: impl FnOnce(&str) -> T) -> Result<T, String> {
    let leaf = std::path::Path::new(&entry.name).file_name().ok_or("Zip entry has no file name")?.to_string_lossy();
    #[cfg(not(target_arch = "wasm32"))]
    {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let path = dir.path().join(leaf.as_ref());
        std::fs::write(&path, &entry.bytes).map_err(|e| e.to_string())?;
        Ok(f(&path.to_string_lossy()))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let path = format!("/zip-open/{leaf}");
        crate::vfs::insert(&path, entry.bytes.clone());
        let result = f(&path);
        let _ = crate::vfs::remove(&path);
        Ok(result)
    }
}
