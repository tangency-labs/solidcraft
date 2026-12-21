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

/// ZIP magic alone also identifies ordinary archives; native designs have both records. Only the
/// central directory is read, so a native design of any size is recognised; its size limit is the
/// design limit, applied by [`read_path`].
pub fn is_native_archive(bytes: &[u8]) -> bool {
    zip::ZipArchive::new(Cursor::new(bytes))
        .is_ok_and(|mut archive| archive.by_name("document.json").is_ok() && archive.by_name("container.json").is_ok())
}

/// The bytes of a `.zip` path to open: a native design saved under a `.zip` name is held to the
/// design-size limit in force (Preferences or `--max-file-size`), an ordinary archive to
/// [`MAX_TOTAL_BYTES`].
pub fn read_path(path: &str) -> Result<Vec<u8>, String> {
    read_path_within(path, MAX_TOTAL_BYTES, crate::limits::max_design_bytes() as u64)
}

pub(crate) fn read_path_within(path: &str, archive_limit: u64, design_limit: u64) -> Result<Vec<u8>, String> {
    let cap = usize::try_from(archive_limit.max(design_limit)).unwrap_or(usize::MAX);
    let bytes = crate::vfs::read(path, cap).map_err(|e| e.to_string())?;
    let size = bytes.len() as u64;
    if is_native_archive(&bytes) {
        if size > design_limit {
            return Err(crate::limits::too_large(crate::limits::Kind::Design, size));
        }
    } else if size > archive_limit {
        return Err("Zip size exceeds the limit".into());
    }
    Ok(bytes)
}

pub fn read(bytes: &[u8]) -> Result<Vec<Entry>, String> {
    if is_native_archive(bytes) {
        return Ok(vec![Entry { name: "design.sc".into(), size: bytes.len() as u64, format: "solidcraft", bytes: bytes.to_vec() }]);
    }
    let entries: Vec<_> = read_tree(bytes)?.into_iter().filter(|e| !e.format.is_empty()).collect();
    if entries.is_empty() {
        return Err(format!(
            "No supported files in the zip. Found: {}",
            read_tree(bytes)?.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    Ok(entries)
}

fn read_tree(bytes: &[u8]) -> Result<Vec<Entry>, String> {
    let mut total = 0;
    let mut count = 0;
    let mut found = Vec::new();
    let mut entries = Vec::new();
    read_level(bytes, "", 0, &mut total, &mut count, &mut found, &mut entries)?;
    if entries.is_empty() {
        return Err(format!("No supported files in the zip. Found: {}", found.join(", ")));
    }
    let mut names = std::collections::HashSet::new();
    if entries.iter().any(|entry| !names.insert(entry.name.clone())) {
        return Err("Duplicate final names in zip".into());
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
        } else {
            let format = crate::formats::import_for_path(&name).map_or("", |format| format.id);
            entries.push(Entry { name, size: expected, format, bytes: data });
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

/// Stage validated resources beside the selected file for path-based importers.
#[cfg(not(target_arch = "wasm32"))]
pub fn with_archive<T>(bytes: &[u8], selected: &Entry, f: impl FnOnce(&str) -> T) -> Result<T, String> {
    let (dir, path) = stage_archive(bytes, selected)?;
    let scope = crate::vfs::current_scope().map(|scope| scope.with_staging_folder(dir.path()));
    Ok(crate::vfs::scoped(scope, || f(&path)))
}

/// Owned staging for documents whose links must remain readable after opening.
#[cfg(not(target_arch = "wasm32"))]
pub fn stage_archive(bytes: &[u8], selected: &Entry) -> Result<(tempfile::TempDir, String), String> {
    let entries = if is_native_archive(bytes) { read(bytes)? } else { read_tree(bytes)? };
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    for entry in entries {
        let relative = crate::safe_zip::checked_path(&entry.name).map_err(|e| e.to_string())?;
        let path = dir.path().join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, entry.bytes).map_err(|e| e.to_string())?;
    }
    let path = dir.path().join(&selected.name).to_string_lossy().into_owned();
    Ok((dir, path))
}

#[cfg(target_arch = "wasm32")]
pub fn with_archive<T>(bytes: &[u8], selected: &Entry, f: impl FnOnce(&str) -> T) -> Result<T, String> {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let root = format!("/zip-open/{}", NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let entries = if is_native_archive(bytes) { read(bytes)? } else { read_tree(bytes)? };
    let mut paths = Vec::new();
    for entry in entries {
        let path = format!("{root}/{}", entry.name);
        crate::vfs::insert(&path, entry.bytes);
        paths.push(path);
    }
    let result = f(&format!("{root}/{}", selected.name));
    for path in paths {
        let _ = crate::vfs::remove(&path);
    }
    Ok(result)
}

/// A private archive tree retained by its open document.
#[cfg(not(target_arch = "wasm32"))]
pub type ArchiveStaging = tempfile::TempDir;

/// Whether a design's link `path`, absolute or beside the design, is one of the staged files.
#[cfg(not(target_arch = "wasm32"))]
pub fn staging_holds(staging: &ArchiveStaging, path: &str) -> bool {
    staging.path().join(path).starts_with(staging.path())
}

#[cfg(target_arch = "wasm32")]
pub fn staging_holds(staging: &ArchiveStaging, path: &str) -> bool {
    !path.starts_with('/') || staging.paths.iter().any(|held| held == path)
}

#[cfg(target_arch = "wasm32")]
#[derive(Debug)]
pub struct ArchiveStaging {
    paths: Vec<String>,
}

#[cfg(target_arch = "wasm32")]
impl Drop for ArchiveStaging {
    fn drop(&mut self) {
        for path in &self.paths {
            let _ = crate::vfs::remove(path);
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub fn stage_archive(bytes: &[u8], selected: &Entry) -> Result<(ArchiveStaging, String), String> {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let root = format!("/zip-document/{}", NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let entries = if is_native_archive(bytes) { read(bytes)? } else { read_tree(bytes)? };
    let mut staging = ArchiveStaging { paths: Vec::new() };
    for entry in entries {
        let path = format!("{root}/{}", entry.name);
        crate::vfs::insert(&path, entry.bytes);
        staging.paths.push(path);
    }
    Ok((staging, format!("{root}/{}", selected.name)))
}
