//! File access for the engine. Natively it is the disk. In the browser (wasm32) there is no
//! file system to call synchronously, so files live in memory here: the web host loads them
//! (from the browser's private storage, a file picker or a drop) before a command reads them,
//! and takes what commands wrote ([`take_writes`]) to store it or hand it out as a download.

use std::io::{Error, ErrorKind, Result};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// File metadata returned by [`stat`] / [`design_path_stat`]: whether the path names a regular
/// file and its modification-time/size stamp (`None` when the platform keeps no times, as on
/// wasm32).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStat {
    pub is_file: bool,
    pub stamp: Option<(std::time::SystemTime, u64)>,
}

/// Preserve the measured length for callers that know which limit applies.
#[derive(Debug, thiserror::Error)]
#[error("file too large")]
pub(crate) struct FileTooLarge(pub u64);

/// A file opened for reading at any position: what [`with_reader`] lends.
pub trait ReadSeek: std::io::Read + std::io::Seek {}
impl<T: std::io::Read + std::io::Seek> ReadSeek for T {}

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use super::*;

    /// At most `max` bytes of a regular file. A character device such as `/dev/zero` reports a
    /// length of 0, so checking the metadata and then reading to the end is unbounded; a FIFO
    /// blocks the caller instead. Refuse anything that is not a regular file, and never read
    /// more than the caller's cap plus the byte that proves it was exceeded.
    pub fn read(path: &str, max: usize) -> Result<Vec<u8>> {
        check(path)?;
        touched();
        // Cheap and non-blocking: refuse before opening, in case the open itself would block.
        let meta = std::fs::metadata(path).inspect_err(unread)?;
        if !meta.is_file() {
            return Err(Error::new(ErrorKind::InvalidInput, "not a regular file"));
        }
        if meta.len() > max as u64 {
            return Err(Error::new(ErrorKind::InvalidData, FileTooLarge(meta.len())));
        }
        let mut f = std::fs::File::open(path).inspect_err(unread)?;
        // The path may have been swapped between the two calls; the handle decides.
        if !f.metadata()?.is_file() {
            return Err(Error::new(ErrorKind::InvalidInput, "not a regular file"));
        }
        let mut out = Vec::with_capacity(meta.len().min(16 << 20) as usize);
        std::io::Read::read_to_end(&mut std::io::Read::take(&mut f, max as u64 + 1), &mut out).inspect_err(unread)?;
        if out.len() > max {
            // The file grew or was replaced. The buffer only holds max + 1 bytes.
            let size = f.metadata()?.len().max(out.len() as u64);
            return Err(Error::new(ErrorKind::InvalidData, FileTooLarge(size)));
        }
        Ok(out)
    }
    /// Writes the file whole or not at all: the bytes go to a temporary file beside it, which
    /// replaces it in one rename ([`crate::safe_write::write_atomic`]). A full disk or a crash
    /// half way leaves the file that was there, not a cut-off copy of the new one. A destination
    /// that exists and is neither a regular file nor a folder (a pipe a reader waits on, a device)
    /// is written to as it is: a rename over it would report success and leave the reader nothing.
    /// So is a file in a folder that lets no temporary file be made or renamed over it (a shared
    /// folder where only that file is the user's): it can be written, so it is.
    pub fn write(path: &str, bytes: &[u8]) -> Result<()> {
        check_write(path)?;
        touched();
        if std::fs::metadata(path).is_ok_and(|m| !m.is_file() && !m.is_dir()) {
            return std::fs::write(path, bytes);
        }
        crate::safe_write::write_atomic(std::path::Path::new(path), bytes, false).or_else(|refused| {
            if refused.kind() == ErrorKind::PermissionDenied && std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
                // A file that can't be written in place either is told as the first refusal.
                std::fs::write(path, bytes).map_err(|_| refused)
            } else {
                Err(refused)
            }
        })
    }
    pub fn len(path: &str) -> Result<u64> {
        check(path)?;
        touched();
        std::fs::metadata(path).map(|m| m.len())
    }
    /// `f` with the regular file at `path` open for reading, whatever its size: for reading part
    /// of a file too large to [`read`], such as a `.zip`'s list of entries.
    pub fn with_reader<T>(path: &str, f: impl FnOnce(&mut dyn ReadSeek) -> T) -> Result<T> {
        check(path)?;
        touched();
        let mut file = NotedFile(std::fs::File::open(path).inspect_err(unread)?);
        if !file.0.metadata()?.is_file() {
            return Err(Error::new(ErrorKind::InvalidInput, "not a regular file"));
        }
        Ok(f(&mut file))
    }
    /// The file's modification time and size (`None`: not there, or the platform keeps no times).
    pub fn stamp(path: &str) -> Option<(std::time::SystemTime, u64)> {
        check(path).ok()?;
        touched();
        let meta = std::fs::metadata(path).ok()?;
        Some((meta.modified().ok()?, meta.len()))
    }
    /// Single metadata lookup returning both the regular-file check and modification stamp.
    pub fn stat(path: &str) -> Result<FileStat> {
        check(path)?;
        touched();
        let meta = std::fs::metadata(path)?;
        Ok(FileStat { is_file: meta.is_file(), stamp: meta.modified().ok().map(|m| (m, meta.len())) })
    }
    pub fn exists(path: &str) -> bool {
        check(path).is_ok() && {
            touched();
            std::path::Path::new(path).exists()
        }
    }
    /// The path with links and `.`/`..` resolved, for telling whether two paths name one file.
    /// It opens the path: on Windows a network path connects to its host, so a path a design
    /// names goes through [`design_path_refusal`] first. No agent scope applies (it reads nothing).
    pub fn canonicalize(path: &str) -> Result<std::path::PathBuf> {
        touched();
        std::fs::canonicalize(path)
    }
    /// Whether the path names a regular file the caller may access.
    pub fn is_file(path: &str) -> bool {
        check(path).is_ok() && {
            touched();
            std::path::Path::new(path).is_file()
        }
    }
    pub fn remove(path: &str) -> Result<()> {
        check_write(path)?;
        touched();
        std::fs::remove_file(path)
    }
    /// A folder and the folders above it, where missing.
    pub fn create_dir_all(path: &str) -> Result<()> {
        check_write(path)?;
        touched();
        std::fs::create_dir_all(path)
    }
    /// A new folder and any missing folders above it, authorized as a new destination
    /// ([`check_new`]): its parents need not exist yet, but those that do must be in scope.
    pub fn create_new_dir_all(path: &str) -> Result<()> {
        check_new(path)?;
        touched();
        std::fs::create_dir_all(path)
    }
    /// The entries directly in a folder whose type `keep` takes, with their paths, sorted by path;
    /// more than `max` of them is an error (`too_many`). A link's type is the link's, never its target's.
    fn entries_in(dir: &str, max: usize, keep: fn(&std::fs::FileType) -> bool, too_many: &str) -> Result<Vec<(String, std::fs::DirEntry)>> {
        check(dir)?;
        touched();
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let Some(file_type) = still_there(entry.file_type())? else { continue };
            if keep(&file_type) {
                out.push((entry.path().to_string_lossy().into_owned(), entry));
                if out.len() > max {
                    return Err(Error::new(ErrorKind::InvalidData, too_many.to_string()));
                }
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(out)
    }
    /// The paths of the regular files directly in a folder, sorted; at most `max` of them.
    pub fn files_in(dir: &str, max: usize) -> Result<Vec<String>> {
        Ok(entries_in(dir, max, std::fs::FileType::is_file, "too many files in the folder")?.into_iter().map(|(path, _)| path).collect())
    }
    /// [`files_in`] with each file's length and modification time, from the listing itself (on
    /// Windows the folder read already holds them; elsewhere one `stat` per file, no file opened).
    pub fn stamped_files_in(dir: &str, max: usize) -> Result<Vec<Stamped>> {
        let stamped = |(path, entry): (String, std::fs::DirEntry)| {
            let meta = still_there(entry.metadata()).transpose()?;
            Some(meta.map(|meta| Stamped { path, len: meta.len(), modified: meta.modified().ok() }))
        };
        entries_in(dir, max, std::fs::FileType::is_file, "too many files in the folder")?.into_iter().filter_map(stamped).collect()
    }
    /// One entry's details from a folder listing; `None` for an entry removed since the folder was
    /// read, which is left out, as a listing made a moment later leaves it out. Any other failure is
    /// the listing's.
    pub(super) fn still_there<T>(read: Result<T>) -> Result<Option<T>> {
        match read {
            Ok(found) => Ok(Some(found)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
    /// The paths of the folders directly in a folder, sorted; at most `max` of them. Only real
    /// folders ([`real_folder`]), so a listing never leaves `dir`.
    pub fn dirs_in(dir: &str, max: usize) -> Result<Vec<String>> {
        Ok(entries_in(dir, max, real_folder, "too many folders in the folder")?.into_iter().map(|(path, _)| path).collect())
    }
    /// A real folder: its own type is a folder. A link to a folder (a Windows junction too) is not
    /// one. Folder listings and the library writes keep this one rule.
    fn real_folder(t: &std::fs::FileType) -> bool {
        t.is_dir() && !t.is_symlink()
    }
    /// Whether a real folder ([`real_folder`]) is at `path`: `false` when nothing is there yet, an
    /// error when something else is (a link, a file).
    pub fn real_dir(path: &str) -> Result<bool> {
        check_new(path)?;
        touched();
        match std::fs::symlink_metadata(path) {
            Ok(meta) if real_folder(&meta.file_type()) => Ok(true),
            Ok(_) => Err(Error::new(ErrorKind::InvalidInput, format!("{path}: not a folder of its own (a link to a folder is not one)"))),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod imp {
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;
    use std::rc::Rc;

    use super::*;

    thread_local! {
        static FILES: RefCell<BTreeMap<String, Rc<Vec<u8>>>> = const { RefCell::new(BTreeMap::new()) };
        static WRITES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        static WRITE_REFUSAL: std::cell::Cell<fn(&str) -> Option<String>> = const { std::cell::Cell::new(|_| None) };
        /// How often a file was put in or removed, and at which of these each file was put in.
        static CHANGES: Cell<u64> = const { Cell::new(0) };
        static ARRIVED: RefCell<BTreeMap<String, u64>> = const { RefCell::new(BTreeMap::new()) };
    }

    /// Let the host refuse a [`write`] to the files it keeps for itself: `refusal` says why the
    /// path may not be written, if so. The host's own [`insert`]s are not asked about.
    pub fn set_write_refusal(refusal: fn(&str) -> Option<String>) {
        WRITE_REFUSAL.with(|r| r.set(refusal));
    }

    /// Goes up whenever a file is put in, replaced or removed.
    pub fn changes() -> u64 {
        CHANGES.get()
    }
    /// The value of [`changes`] when the file at `path` was last put in or replaced: a higher one
    /// arrived later.
    pub fn arrived(path: &str) -> u64 {
        ARRIVED.with(|a| a.borrow().get(path).copied().unwrap_or(0))
    }
    /// Note that the file at `path` was put in or replaced (`true`), or removed.
    fn changed(path: &str, there: bool) {
        let now = CHANGES.get().wrapping_add(1);
        CHANGES.set(now);
        ARRIVED.with(|a| {
            let mut arrived = a.borrow_mut();
            if there {
                arrived.insert(path.to_string(), now);
            } else {
                arrived.remove(path);
            }
        });
    }

    fn missing(path: &str) -> Error {
        Error::new(ErrorKind::NotFound, format!("{path}: no such file in this browser"))
    }

    /// At most `max` bytes, to match the native signature.
    pub fn read(path: &str, max: usize) -> Result<Vec<u8>> {
        let bytes = FILES.with(|f| f.borrow().get(path).cloned()).ok_or_else(|| missing(path))?;
        if bytes.len() > max {
            return Err(Error::new(ErrorKind::InvalidData, FileTooLarge(bytes.len() as u64)));
        }
        Ok(bytes.as_ref().clone())
    }
    pub fn write(path: &str, bytes: &[u8]) -> Result<()> {
        if let Some(why) = WRITE_REFUSAL.with(std::cell::Cell::get)(path) {
            return Err(Error::new(ErrorKind::PermissionDenied, why));
        }
        insert(path, bytes.to_vec());
        WRITES.with(|w| {
            let mut w = w.borrow_mut();
            w.retain(|p| p != path);
            w.push(path.to_string());
        });
        Ok(())
    }
    pub fn len(path: &str) -> Result<u64> {
        FILES.with(|f| f.borrow().get(path).map(|b| b.len() as u64)).ok_or_else(|| missing(path))
    }
    /// `f` with the file's bytes open for reading, to match the native signature.
    pub fn with_reader<T>(path: &str, f: impl FnOnce(&mut dyn ReadSeek) -> T) -> Result<T> {
        let bytes = FILES.with(|f| f.borrow().get(path).cloned()).ok_or_else(|| missing(path))?;
        Ok(f(&mut std::io::Cursor::new(bytes.as_slice())))
    }
    /// Browser storage keeps no modification times.
    pub fn stamp(_path: &str) -> Option<(std::time::SystemTime, u64)> {
        None
    }
    /// Single presence lookup in browser storage (every entry is a regular file with no mtime).
    pub fn stat(path: &str) -> Result<FileStat> {
        FILES.with(|f| f.borrow().contains_key(path)).then_some(FileStat { is_file: true, stamp: None }).ok_or_else(|| missing(path))
    }
    pub fn exists(path: &str) -> bool {
        FILES.with(|f| f.borrow().contains_key(path))
    }
    /// Every entry in browser storage is a regular file.
    pub fn is_file(path: &str) -> bool {
        exists(path)
    }
    pub fn remove(path: &str) -> Result<()> {
        FILES.with(|f| f.borrow_mut().remove(path)).ok_or_else(|| missing(path))?;
        changed(path, false);
        Ok(())
    }
    /// Files are keyed by their whole path here: a folder needs no making.
    pub fn create_dir_all(_path: &str) -> Result<()> {
        Ok(())
    }
    /// As [`create_dir_all`]: nothing to make.
    pub fn create_new_dir_all(_path: &str) -> Result<()> {
        Ok(())
    }
    pub fn insert(path: &str, bytes: Vec<u8>) {
        FILES.with(|f| f.borrow_mut().insert(path.to_string(), Rc::new(bytes)));
        changed(path, true);
    }
    /// The cached version visible when a host write was queued. Holding it keeps its identity
    /// distinct from later writes without copying the file.
    pub struct Snapshot(Option<Rc<Vec<u8>>>);

    pub fn snapshot(path: &str) -> Snapshot {
        Snapshot(FILES.with(|f| f.borrow().get(path).cloned()))
    }
    /// A host acknowledgment may publish its bytes if no later operation replaced the cache.
    pub fn insert_if_unchanged(path: &str, snapshot: Snapshot, bytes: Vec<u8>) {
        FILES.with(|f| {
            let mut files = f.borrow_mut();
            let unchanged = match (files.get(path), snapshot.0.as_ref()) {
                (None, None) => true,
                (Some(current), Some(previous)) => Rc::ptr_eq(current, previous),
                _ => false,
            };
            if unchanged {
                files.insert(path.to_string(), Rc::new(bytes));
                changed(path, true);
            }
        });
    }
    pub fn take_writes() -> Vec<(String, Vec<u8>)> {
        let paths = WRITES.with(|w| std::mem::take(&mut *w.borrow_mut()));
        paths.into_iter().filter_map(|p| FILES.with(|f| f.borrow().get(&p).map(|b| (p, b.as_ref().clone())))).collect()
    }
    /// The files directly in a folder, sorted; at most `max` of them.
    pub fn files_in(dir: &str, max: usize) -> Result<Vec<String>> {
        let prefix = format!("{}/", dir.trim_end_matches('/'));
        let out: Vec<String> =
            FILES.with(|f| f.borrow().keys().filter(|p| p.strip_prefix(&prefix).is_some_and(|rest| !rest.contains('/'))).cloned().collect());
        if out.len() > max {
            return Err(Error::new(ErrorKind::InvalidData, "too many files in the folder"));
        }
        Ok(out)
    }
    /// [`files_in`] with each file's length; browser storage keeps no times.
    pub fn stamped_files_in(dir: &str, max: usize) -> Result<Vec<Stamped>> {
        Ok(files_in(dir, max)?.into_iter().map(|path| Stamped { len: len(&path).unwrap_or(0), path, modified: None }).collect())
    }
    /// The folders directly in a folder, sorted; at most `max` of them. A folder here is a path
    /// part that some stored file sits under, so a folder no file sits under is not there.
    pub fn dirs_in(dir: &str, max: usize) -> Result<Vec<String>> {
        let prefix = format!("{}/", dir.trim_end_matches('/'));
        if !FILES.with(|f| f.borrow().keys().any(|p| p.starts_with(&prefix))) {
            return Err(missing(dir));
        }
        let out: std::collections::BTreeSet<String> =
            FILES.with(|f| f.borrow().keys().filter_map(|p| Some(format!("{prefix}{}", p.strip_prefix(&prefix)?.split_once('/')?.0))).collect());
        if out.len() > max {
            return Err(Error::new(ErrorKind::InvalidData, "too many folders in the folder"));
        }
        Ok(out.into_iter().collect())
    }
    /// Whether a folder is at `path`: one some stored file sits under (browser storage has no
    /// links); a stored file at `path` itself is not one.
    pub fn real_dir(path: &str) -> Result<bool> {
        if exists(path) {
            return Err(Error::new(ErrorKind::InvalidInput, format!("{path}: not a folder of its own")));
        }
        let prefix = format!("{}/", path.trim_end_matches('/'));
        Ok(FILES.with(|f| f.borrow().keys().any(|p| p.starts_with(&prefix))))
    }
    /// List the stored files under `prefix` with their byte lengths.
    pub fn list(prefix: &str) -> Vec<(String, u64)> {
        FILES.with(|f| f.borrow().iter().filter(|(p, _)| p.starts_with(prefix)).map(|(p, b)| (p.clone(), b.len() as u64)).collect())
    }
}

pub use imp::*;

/// A file in a folder listing, with what tells whether it changed: its length and its
/// modification time (`None` where none is kept: browser storage, some drives).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamped {
    pub path: String,
    pub len: u64,
    pub modified: Option<std::time::SystemTime>,
}

/// The folders an agent's commands may read, write and delete in (an MCP server's, see
/// docs/mcp.md). While a scope is active on this thread ([`scoped`]), every file call here
/// refuses paths outside it; without one (the user's own file dialogs, the CLI) nothing changes.
///
/// Two kinds of folder: those named on purpose (`--allow-path`, the app's own recovery folder),
/// where everything is reachable, and folders whose descendants must have visible names.
/// Design folders (the open design's, and those an agent opened or saved a design in, #7181)
/// count only when [`design_folder_refusal`] has nothing against them. Explicitly approved
/// folders can also exclude hidden descendants through [`PathScope::without_hidden`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PathScope {
    roots: Vec<std::path::PathBuf>,
    design_roots: Vec<std::path::PathBuf>,
    /// Folders on a network share that two scopes met in as a design folder does, though the user named
    /// a folder on that share in both ([`PathScope::intersect`]). They open the share (#28204), which
    /// a folder that joined with a design never does.
    share_roots: Vec<std::path::PathBuf>,
    /// Folders named on purpose that could not be resolved (#16662), kept to explain a refusal.
    rejected: Vec<RejectedRoot>,
    /// Whether hidden files and folders inside `roots` are out of reach too, as they always are
    /// inside design folders ([`PathScope::without_hidden`]).
    roots_skip_hidden: bool,
    /// Whether a bridged MCP server without explicit `--allow-path` folders may follow the app's
    /// open design (and inherit its folder) rather than refusing designs outside `roots` (#26031).
    follow_open_design: bool,
    /// Folders of `roots` or `design_roots` that may be read but not written: a plugin's folder
    /// granted for reading only ([`PathScope::with_read_only`]). A write is allowed only inside a
    /// folder of the scope that is not one of these.
    read_only: Vec<std::path::PathBuf>,
    /// Whether the scope serves the in-app Assistant ([`PathScope::for_assistant`]): its user
    /// adds folders in Preferences rather than with `--allow-path`, so a refusal names both (#34299).
    assistant: bool,
    /// Fail-closed automation root confinement ([`PathScope::automation`]): only explicitly
    /// granted roots apply, with no implicit design/recovery/scratch/font/library expansion,
    /// and relative, `..`, and symlink paths at or beneath a root are refused.
    strict_roots: bool,
    /// Supplied absolute root spellings that differ from their canonical paths solely because an
    /// OS parent directory is a symlink (for example `/var` to `/private/var` on macOS). Used only
    /// when the supplied prefix still canonicalizes to the exact paired canonical root.
    strict_aliases: Vec<(std::path::PathBuf, std::path::PathBuf)>,
}

/// A folder named for a [`PathScope`] that could not be used, and why (#16662).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RejectedRoot {
    /// The folder as it was given.
    pub path: std::path::PathBuf,
    /// Why it was left out, in words for the user ("it doesn't exist").
    pub reason: String,
}

impl std::fmt::Display for RejectedRoot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ignored: {}", self.path.display(), self.reason)
    }
}

/// At most this many design folders in a scope; the oldest gives way.
pub const MAX_DESIGN_FOLDERS: usize = 16;

thread_local! {
    static SCOPE: std::cell::RefCell<Option<PathScope>> = const { std::cell::RefCell::new(None) };
}

/// `dir` resolved, if it exists.
fn canonical(dir: &std::path::Path) -> Option<std::path::PathBuf> {
    one_spelling(dir).ok()
}

/// `std::fs::canonicalize`, with one spelling for a network share: Windows keeps the server and
/// the share as they were typed, whatever their case, and compares them exactly.
fn one_spelling(path: &std::path::Path) -> Result<std::path::PathBuf> {
    std::fs::canonicalize(path).map(system_spelling)
}

/// Validate one root supplied via `--automation-read-root` or `--automation-write-root`
/// (fail-closed): non-empty, no NUL byte, absolute, no `..`, safe on Windows, existing real
/// directory (not a symlink itself), returning `(normalized_supplied, canonical)`.
fn validate_automation_root(raw: &std::path::Path, flag: &str) -> Result<(std::path::PathBuf, std::path::PathBuf)> {
    let invalid = |why: String| Error::new(ErrorKind::InvalidInput, format!("{flag}: {why}"));
    let text = raw.to_string_lossy();
    if raw.as_os_str().is_empty() || text.contains('\0') {
        return Err(invalid("root path must not be empty or contain NUL bytes".into()));
    }
    if !raw.is_absolute() {
        return Err(invalid(format!("`{text}` must be an absolute directory path")));
    }
    if raw.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return Err(invalid(format!("`{text}` must not contain `..` traversal components")));
    }
    if cfg!(windows)
        && let Some(why) = windows_refusal(&text)
    {
        return Err(invalid(format!("`{text}` is not allowed: {why}")));
    }
    let normalized: std::path::PathBuf = raw.components().collect();
    let meta = std::fs::symlink_metadata(&normalized).map_err(|e| invalid(format!("`{text}` cannot be accessed ({e})")))?;
    if meta.file_type().is_symlink() {
        return Err(invalid(format!("`{text}` must not be a symlink")));
    }
    if !meta.file_type().is_dir() {
        return Err(invalid(format!("`{text}` must be an existing directory")));
    }
    let canon = one_spelling(&normalized).map_err(|e| invalid(format!("`{text}` cannot be resolved ({e})")))?;
    if cfg!(windows) && !local_drive_path(&canon) && windows_refusal(&canon.to_string_lossy()).is_some() {
        return Err(invalid(format!("`{text}` resolves to a disallowed location")));
    }
    Ok((normalized, canon))
}

/// Record a supplied root spelling when it differs from its canonical path (for example macOS
/// `/tmp` to `/private/tmp`), avoiding duplicates.
fn record_strict_alias(aliases: &mut Vec<(std::path::PathBuf, std::path::PathBuf)>, supplied: std::path::PathBuf, canon: std::path::PathBuf) {
    if supplied != canon {
        let pair = (supplied, canon);
        if !aliases.contains(&pair) {
            aliases.push(pair);
        }
    }
}

/// [`one_share_spelling`] on Windows. Elsewhere `/\nas/cad` is a folder like any other, and its
/// name is left alone.
fn system_spelling(p: std::path::PathBuf) -> std::path::PathBuf {
    if cfg!(windows) { one_share_spelling(p) } else { p }
}

/// Whether the folder `given`, resolved before (Windows then writes it with `\\?\`), has become
/// another one, `now`, with a network share on either side. On local drives a folder that was moved
/// is followed, as ever, and so is a mapped drive given by its letter.
fn leads_elsewhere(given: &std::path::Path, now: &std::path::Path) -> bool {
    let on_share = |p: &std::path::Path| p.to_str().and_then(share_of).is_some();
    given.to_str().is_some_and(|g| g.starts_with(r"\\?\")) && (on_share(given) || on_share(now)) && one_share_spelling(given.to_path_buf()) != now
}

/// Whether `given`, a folder as it was typed or picked, leads by a link to `now` on a network share it
/// does not say, `root` being where the drive `given` starts at resolves to. A mapped drive is on its
/// share itself, so a folder on it leads there as it should; a link on another drive says nothing of a
/// share. A folder named by its share stays on that one: a link on the share is its server's to make,
/// and leads to another share, or to a local drive, against what the person wrote.
fn links_to_a_share(given: &std::path::Path, root: Option<&std::path::Path>, now: &std::path::Path) -> bool {
    let share = |p: &std::path::Path| p.to_str().and_then(share_of).map(|(server, share, _)| (folded(&server), folded(&share)));
    let there = share(now);
    match share(given) {
        Some(named) => there != Some(named),
        None => there.is_some() && root.and_then(share) != there,
    }
}

/// The name of a server or a share with its letters' case taken off, as Windows compares such names:
/// letter by letter. A letter with no single partner in the other case stays as it is (`İ`, the
/// Kelvin sign): two names a server tells apart must never be one here.
fn folded(name: &str) -> String {
    fn only(mut of: impl Iterator<Item = char>) -> Option<char> {
        let first = of.next()?;
        of.next().is_none().then_some(first)
    }
    name.chars().map(|c| only(c.to_lowercase()).filter(|l| only(l.to_uppercase()) == Some(c)).unwrap_or(c)).collect()
}

/// `p` with its server and share [`folded`], when it is on a network share.
fn one_share_spelling(p: std::path::PathBuf) -> std::path::PathBuf {
    let Some(text) = p.to_str() else { return p };
    match share_of(text) {
        Some((server, share, rest)) => std::path::PathBuf::from(format!(r"\\?\UNC\{}\{}\{rest}", folded(&server), folded(&share))),
        None => p,
    }
}

/// The server, the share and the path below it of a network path (`\\server\share\x` or
/// `\\?\UNC\server\share\x`), from its text alone; `None` for any other path and for one that
/// names no server or share.
fn share_of(path: &str) -> Option<(String, String, String)> {
    let norm = path.replace('/', "\\");
    let body = match norm.get(..8) {
        Some(start) if start.eq_ignore_ascii_case(r"\\?\UNC\") => norm.get(8..)?,
        _ => norm.strip_prefix(r"\\")?,
    };
    let mut parts = body.splitn(3, '\\');
    let named = |s: Option<&str>| s.filter(|s| !matches!(*s, "" | "." | ".." | "?")).map(str::to_string);
    Some((named(parts.next())?, named(parts.next())?, parts.next().unwrap_or("").to_string()))
}

/// The user's home folder, resolved.
fn home_dir() -> Option<std::path::PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var).filter(|h| !h.is_empty()).and_then(|h| canonical(std::path::Path::new(&h)))
}

/// The Windows system drive letter (`%SystemDrive%`, e.g. `b'C'`), when set.
fn system_drive() -> Option<u8> {
    if !cfg!(windows) {
        return None;
    }
    let val = std::env::var_os("SystemDrive")?;
    let s = val.to_string_lossy();
    match s.as_bytes() {
        [d, b':', ..] if d.is_ascii_alphabetic() => Some(d.to_ascii_uppercase()),
        _ => None,
    }
}

/// Drive letter (uppercase ASCII) and normal folder components of a local Windows path
/// (`D:\Projects\CAD` or `\\?\D:\Projects\CAD`), or `None` for non-Windows paths, UNC/device
/// paths, or paths with `.` or `..` components.
fn windows_local_drive_parts(path: &std::path::Path) -> Option<(u8, Vec<String>)> {
    let text = path.to_str()?;
    if windows_refusal(text).is_some() {
        return None;
    }
    let norm = text.replace('/', "\\");
    let body = norm.strip_prefix("\\\\?\\").unwrap_or(&norm);
    let drive = match body.as_bytes() {
        [d, b':', b'\\', ..] if d.is_ascii_alphabetic() => d.to_ascii_uppercase(),
        _ => return None,
    };
    let rest = body.get(3..).unwrap_or("");
    let mut parts = Vec::new();
    for part in rest.split('\\').filter(|p| !p.is_empty()) {
        if matches!(part, "." | "..") {
            return None;
        }
        parts.push(part.to_string());
    }
    Some((drive, parts))
}

/// Top-level folder names on a Windows drive that hold OS or user-profile data and must never be
/// treated as implicit design folders.
fn windows_system_root_folder(name: &str) -> bool {
    name.starts_with('$')
        || [
            "Boot",
            "Documents and Settings",
            "EFI",
            "MSOCache",
            "PerfLogs",
            "Program Files",
            "Program Files (x86)",
            "ProgramData",
            "Recovery",
            "System Volume Information",
            "Users",
            "Windows",
        ]
        .iter()
        .any(|reserved| name.eq_ignore_ascii_case(reserved))
}

/// Whether `dir` (a resolved path outside `home` and `temp`) is a safe project folder on a
/// secondary local Windows drive, returning `None` when allowed or the refusal reason otherwise.
///
/// Only a local drive different from `home`'s drive (and from `system_drive`, when given)
/// qualifies, and `dir` must lie at least two folders below the drive root (`D:\Projects\CAD`),
/// with no hidden, `$`-prefixed, or Windows system top-level folders along the way.
fn secondary_drive_design_refusal(dir: &std::path::Path, home: Option<&std::path::Path>, system_drive: Option<u8>) -> Option<String> {
    let Some(home) = home else {
        return Some("it is not inside your home folder".into());
    };
    let Some((home_drive, _)) = windows_local_drive_parts(home) else {
        return Some("it is not inside your home folder".into());
    };
    let Some((drive, parts)) = windows_local_drive_parts(dir) else {
        return Some("it is not inside your home folder".into());
    };
    if drive == home_drive || system_drive.is_some_and(|sys| drive == sys) {
        return Some("it is not inside your home folder".into());
    }
    if parts.is_empty() {
        return Some("it is a drive or file-system root".into());
    }
    if parts.first().is_some_and(|top| windows_system_root_folder(top)) || parts.iter().any(|p| p.starts_with('$')) {
        return Some("it is inside a system folder".into());
    }
    if parts.iter().any(|p| p.starts_with('.') || p.eq_ignore_ascii_case("AppData")) {
        return Some("it is inside a hidden folder".into());
    }
    if parts.len() < 2 {
        return Some("it is a top-level folder on another drive".into());
    }
    None
}

/// A folder or file name an agent or a plugin never reaches by default: hidden on Unix (`.ssh`,
/// `.env`), and on Windows also the per-user `AppData` folder.
pub fn hidden(name: &std::ffi::OsStr) -> bool {
    let n = name.to_string_lossy();
    n.starts_with('.') || (cfg!(windows) && n.eq_ignore_ascii_case("AppData"))
}

/// Whether `relative`, a path inside `folder`, passes through a [`hidden`] name. `folder` itself may
/// lie anywhere. Windows opens a folder under other spellings too (a short name such as `APPDAT~1`,
/// or dots and spaces at the end), so there the names the disk gives count as well as the ones typed,
/// and a `:` (a stream, never part of a file's name) counts as hidden. Reading those names follows
/// links, even to a network share, so the caller refuses links in `relative` first.
pub fn hidden_beneath(folder: &std::path::Path, relative: &std::path::Path) -> bool {
    let through = |p: &std::path::Path| p.components().any(|c| hidden(c.as_os_str()));
    if through(relative) {
        return true;
    }
    if !cfg!(windows) {
        return false;
    }
    if relative.to_string_lossy().contains(':') {
        return true;
    }
    let Some(root) = canonical(folder) else { return false };
    // The longest part that exists: a missing file may still name a hidden folder.
    let existing = relative.ancestors().filter(|p| !p.as_os_str().is_empty()).find_map(|p| canonical(&folder.join(p)));
    existing.is_some_and(|full| full.strip_prefix(&root).map_or(true, through))
}

/// Why `dir` (an open design's folder) can't be one of an agent's folders by default, or `None`
/// when it can: it must lie strictly inside the home folder (or the temporary folder) and not
/// in a hidden folder, or on Windows at least two folders below the root of another local drive
/// (neither the home drive nor the system drive) outside system and hidden folders. So a design
/// saved in home itself, in `/`, on a drive root or in a system folder never puts `~/.ssh`,
/// `~/.bashrc` or OS files in reach.
pub fn design_folder_refusal(dir: &std::path::Path) -> Option<String> {
    design_folder_refusal_in(dir, home_dir().as_deref(), Some(&temp_dir()))
}

/// [`design_folder_refusal`] with the home and temporary folders given (tests).
pub fn design_folder_refusal_in(dir: &std::path::Path, home: Option<&std::path::Path>, temp: Option<&std::path::Path>) -> Option<String> {
    let Some(d) = canonical(dir) else { return Some("it doesn't exist".into()) };
    let home = home.and_then(canonical);
    let temp = temp.and_then(canonical);
    design_folder_refusal_resolved(&d, home.as_deref(), temp.as_deref(), system_drive())
}

fn design_folder_refusal_resolved(
    d: &std::path::Path,
    home: Option<&std::path::Path>,
    temp: Option<&std::path::Path>,
    sys_drive: Option<u8>,
) -> Option<String> {
    if d.parent().is_none() {
        return Some("it is a drive or file-system root".into());
    }
    if home.is_some_and(|h| h.starts_with(d)) {
        return Some("it is your home folder or a folder above it".into());
    }
    let temp = temp.filter(|t| t.parent().is_some());
    // The closer of the two (a temporary folder may lie inside home, in a hidden folder).
    let Some(base) = [home, temp].into_iter().flatten().filter(|b| d.starts_with(b) && d != *b).max_by_key(|b| b.components().count()) else {
        if temp.is_some_and(|t| d == t) {
            return Some("it is the temporary folder itself".into());
        }
        return secondary_drive_design_refusal(d, home, sys_drive);
    };
    let rel = d.strip_prefix(base).ok()?;
    if rel.components().any(|c| hidden(c.as_os_str())) {
        return Some("it is inside a hidden folder".into());
    }
    None
}

impl PathScope {
    /// Actual owned path buffer capacities only. The enclosing owner accounts
    /// its PathScope/Vec headers once with size_of, without revealing paths.
    pub fn retained_heap_bytes(&self) -> Result<u64> {
        let fail = || Error::new(ErrorKind::InvalidData, "path scope byte overflow");
        let slots = self
            .roots
            .capacity()
            .checked_add(self.design_roots.capacity())
            .and_then(|n| n.checked_add(self.share_roots.capacity()))
            .and_then(|n| n.checked_add(self.read_only.capacity()))
            .ok_or_else(fail)?;
        let mut bytes = slots.checked_mul(std::mem::size_of::<std::path::PathBuf>()).ok_or_else(fail)?;
        for path in self.roots.iter().chain(&self.design_roots).chain(&self.share_roots).chain(&self.read_only) {
            bytes = bytes.checked_add(path.capacity()).ok_or_else(fail)?;
        }
        let rejected = self.rejected.capacity().checked_mul(std::mem::size_of::<RejectedRoot>()).ok_or_else(fail)?;
        bytes = bytes.checked_add(rejected).ok_or_else(fail)?;
        for r in &self.rejected {
            bytes = bytes.checked_add(r.path.capacity()).and_then(|b| b.checked_add(r.reason.capacity())).ok_or_else(fail)?;
        }
        let aliases = self.strict_aliases.capacity().checked_mul(std::mem::size_of::<(std::path::PathBuf, std::path::PathBuf)>()).ok_or_else(fail)?;
        bytes = bytes.checked_add(aliases).ok_or_else(fail)?;
        for (supplied, canon) in &self.strict_aliases {
            bytes = bytes.checked_add(supplied.capacity()).and_then(|b| b.checked_add(canon.capacity())).ok_or_else(fail)?;
        }
        u64::try_from(bytes).map_err(|_| fail())
    }

    /// Confine file access to `roots` (resolved now). A folder that can't be resolved is left out
    /// but remembered ([`PathScope::rejected`]), so a refusal under it names it. Callers that
    /// take folders from a person or an agent's configuration use [`PathScope::of_agent`] (or
    /// [`PathScope::new_reporting`] and tell them); this form is for folders the program itself chose,
    /// where an empty scope refusing everything is the right answer.
    pub fn new(roots: impl IntoIterator<Item = std::path::PathBuf>) -> PathScope {
        PathScope::new_reporting(roots).0
    }

    /// [`PathScope::new`], also returning each folder that was left out with the reason. A folder
    /// that doesn't exist yet is left out too, even if it is meant to be created: a scope is
    /// resolved once, and trusting the name of a folder that isn't there would let whatever later
    /// appears under it (a link included) be reached. Create the folder, then name it.
    pub fn new_reporting(roots: impl IntoIterator<Item = std::path::PathBuf>) -> (PathScope, Vec<RejectedRoot>) {
        PathScope::resolving(roots, |_, _| false)
    }

    /// The scope of an agent: the folders `own`, which the program chose itself, and those a person
    /// `named`. Only a named one opens the network share it is on: a recovery folder on a share is no
    /// word of the user's about that share, and is out of reach there, also when a named folder opens
    /// the share (#42449 review). A named folder that leads to
    /// a share it does not say, by a link or because it has moved since another program resolved it,
    /// is left out: that is not the folder the person meant.
    pub fn of_agent(own: impl IntoIterator<Item = std::path::PathBuf>, named: impl IntoIterator<Item = std::path::PathBuf>) -> PathScope {
        let elsewhere = |given: &std::path::Path, now: &std::path::Path| {
            let root = || given.ancestors().last().and_then(canonical);
            cfg!(windows) && (leads_elsewhere(given, now) || links_to_a_share(given, root().as_deref(), now))
        };
        PathScope::new(own).and_named(PathScope::resolving(named, elsewhere).0)
    }

    /// This scope's folders as the program's own, and those of `named` as they are. One of the program's
    /// own on a network share is left out.
    fn and_named(mut self, named: PathScope) -> PathScope {
        self.roots.retain(|r| !(cfg!(windows) && r.to_str().and_then(share_of).is_some()));
        for root in named.roots {
            if !self.roots.contains(&root) {
                self.roots.push(root);
            }
        }
        for rejected in named.rejected {
            if !self.rejected.contains(&rejected) {
                self.rejected.push(rejected);
            }
        }
        self
    }

    fn resolving(
        roots: impl IntoIterator<Item = std::path::PathBuf>,
        elsewhere: impl Fn(&std::path::Path, &std::path::Path) -> bool,
    ) -> (PathScope, Vec<RejectedRoot>) {
        let mut out = PathScope::default();
        for r in roots {
            match one_spelling(&r) {
                Ok(now) if elsewhere(&r, &now) => {
                    out.rejected
                        .push(RejectedRoot { path: r, reason: "it leads to a network folder it does not name: name that folder itself".into() });
                }
                Ok(c) => {
                    if !out.roots.contains(&c) {
                        out.roots.push(c);
                    }
                }
                Err(e) => {
                    let reason = if e.kind() == ErrorKind::NotFound { "it doesn't exist".to_string() } else { format!("it can't be resolved ({e})") };
                    let rej = RejectedRoot { path: r, reason };
                    if !out.rejected.contains(&rej) {
                        out.rejected.push(rej);
                    }
                }
            }
        }
        let rejected = out.rejected.clone();
        (out, rejected)
    }

    /// Like [`PathScope::new_reporting`], failing when `roots` is not empty and none of it could
    /// be used (the scope would refuse everything).
    pub fn new_strict(roots: impl IntoIterator<Item = std::path::PathBuf>) -> std::result::Result<(PathScope, Vec<RejectedRoot>), Vec<RejectedRoot>> {
        let roots: Vec<std::path::PathBuf> = roots.into_iter().collect();
        let given = roots.len();
        let (scope, rejected) = PathScope::new_reporting(roots);
        if given > 0 && scope.roots.is_empty() { Err(rejected) } else { Ok((scope, rejected)) }
    }

    /// Build a fail-closed scope for headless MCP automation (`--automation-read-root` and
    /// `--automation-write-root`).
    ///
    /// Every supplied root must be non-empty, absolute, free of `..` traversal, an existing real
    /// directory (never a symlink itself), and pass platform path safety checks on Windows. At
    /// least one root must be granted. The resulting scope grants no implicit recovery, scratch,
    /// design, font, or library directories, never expands on open/save, and refuses relative
    /// paths, `..` traversal, and symlinks at or beneath any granted root.
    pub fn automation(
        read_roots: impl IntoIterator<Item = std::path::PathBuf>,
        write_roots: impl IntoIterator<Item = std::path::PathBuf>,
    ) -> Result<PathScope> {
        let mut out = PathScope { strict_roots: true, ..PathScope::default() };
        let mut writable: Vec<std::path::PathBuf> = Vec::new();
        for raw in write_roots {
            let (supplied, canon) = validate_automation_root(&raw, "--automation-write-root")?;
            if !writable.contains(&canon) {
                writable.push(canon.clone());
            }
            if !out.roots.contains(&canon) {
                out.roots.push(canon.clone());
            }
            record_strict_alias(&mut out.strict_aliases, supplied, canon);
        }
        for raw in read_roots {
            let (supplied, canon) = validate_automation_root(&raw, "--automation-read-root")?;
            if !out.roots.contains(&canon) {
                out.roots.push(canon.clone());
            }
            if !writable.contains(&canon) && !out.read_only.contains(&canon) {
                out.read_only.push(canon.clone());
            }
            record_strict_alias(&mut out.strict_aliases, supplied, canon);
        }
        if out.roots.is_empty() {
            return Err(Error::new(ErrorKind::InvalidInput, "at least one --automation-read-root or --automation-write-root is required"));
        }
        Ok(out)
    }

    /// Whether this scope enforces fail-closed automation root confinement ([`PathScope::automation`]).
    pub fn is_strict(&self) -> bool {
        self.strict_roots
    }

    /// The same scope, with hidden files and folders inside its named folders out of reach, as
    /// they are inside design folders: for folders a person granted a plugin, whose own reads
    /// skip hidden names. The named folders themselves count even inside a hidden folder.
    pub fn without_hidden(mut self) -> PathScope {
        self.roots_skip_hidden = true;
        self
    }

    /// The same scope, with `folders` (resolved now) readable but never written: a file in one of
    /// them may be read, while a write, a new folder or a removal there is refused unless another,
    /// writable folder of the scope holds the path. For a plugin's folders granted for reading only.
    pub fn with_read_only(mut self, folders: impl IntoIterator<Item = std::path::PathBuf>) -> PathScope {
        for folder in folders {
            if let Some(c) = canonical(&folder)
                && !self.read_only.contains(&c)
            {
                self.read_only.push(c);
            }
        }
        self
    }

    /// The same scope with `folders`, named by a person as in [`PathScope::of_agent`], to read but
    /// never to write. Each is looked up once, so the folder let in is the one held read-only: looked
    /// up a second time for the mark, a share that changed or did not answer would leave the folder in
    /// the scope without it. One that is a folder of this scope already stays as it is there.
    pub fn and_read_only(mut self, folders: impl IntoIterator<Item = std::path::PathBuf>) -> PathScope {
        let named = PathScope::of_agent([], folders);
        for root in named.roots {
            if !self.roots.contains(&root) {
                self.read_only.push(root.clone());
                self.roots.push(root);
            }
        }
        for rejected in named.rejected {
            if !self.rejected.contains(&rejected) {
                self.rejected.push(rejected);
            }
        }
        self
    }

    /// The folders of the scope that may be read but not written.
    pub fn read_only(&self) -> &[std::path::PathBuf] {
        &self.read_only
    }

    /// Whether a bridged server using this scope may follow whichever design is open in the app
    /// (true only when the caller passed no explicit `--allow-path` folders, #26031).
    pub fn with_follow_open_design(mut self, allow: bool) -> PathScope {
        self.follow_open_design = allow;
        self
    }

    /// Whether a bridged server using this scope may follow whichever design is open in the app.
    pub fn follows_open_design(&self) -> bool {
        self.follow_open_design
    }

    /// The same scope, serving the in-app Assistant: a refusal also names Preferences >
    /// Assistant > Allowed folders, where the Assistant's user adds a folder (#34299). It
    /// changes nothing about which folders count.
    pub fn for_assistant(mut self) -> PathScope {
        self.assistant = true;
        self
    }

    /// How the user of this scope lets the agent into another folder, in words for a refusal.
    pub fn how_to_allow(&self) -> &'static str {
        if self.strict_roots {
            "grant the folder with `--automation-read-root DIR` or `--automation-write-root DIR`"
        } else if self.assistant {
            "add the folder in Preferences > Assistant > Allowed folders, or with `--allow-path DIR` for a server you start yourself"
        } else {
            "allow another folder with `--allow-path DIR`"
        }
    }

    /// The folders named for this scope that were left out, with the reason.
    pub fn rejected(&self) -> &[RejectedRoot] {
        &self.rejected
    }

    /// Confine access to paths accepted by both scopes, retaining hidden-name restrictions: a
    /// folder of a scope made [`PathScope::without_hidden`] keeps hidden names out of reach. A network
    /// share stays open only where the user named a folder on it in both.
    pub fn intersect(&self, other: &PathScope) -> PathScope {
        let strict_roots = self.strict_roots || other.strict_roots;
        let mut out = PathScope { assistant: self.assistant || other.assistant, strict_roots, ..PathScope::default() };
        // Whether `s` reaches everything below `root`: a named folder above it, hidden names included.
        let reaches_all = |s: &PathScope, root: &std::path::Path| !s.roots_skip_hidden && s.roots.iter().any(|r| root.starts_with(r));
        for root in self.roots.iter().chain(&self.design_roots).chain(&other.roots).chain(&other.design_roots) {
            if !self.contains(root) || !other.contains(root) {
                continue;
            }
            // All descendants count only when both scopes reach all of them.
            let explicit = reaches_all(self, root) && reaches_all(other, root);
            let roots = if explicit { &mut out.roots } else { &mut out.design_roots };
            if !roots.contains(root) {
                roots.push(root.clone());
            }
            // Its share stays open only where both open it.
            if !explicit
                && let Some((s, h, _)) = root.to_str().and_then(share_of)
                && self.opens_share(&s, &h)
                && other.opens_share(&s, &h)
                && !out.share_roots.contains(root)
            {
                out.share_roots.push(root.clone());
            }
            // Writable only where both scopes may write.
            if !(self.writes_reach(root) && other.writes_reach(root)) && !out.read_only.contains(root) {
                out.read_only.push(root.clone());
            }
        }
        if strict_roots {
            // A supplied spelling follows each surviving root beneath its canonical root, so a narrowed
            // scope keeps the spelling the caller used (`/base/alias/root/sub` for `/base/real/root/sub`).
            for (supplied, canon) in self.strict_aliases.iter().chain(&other.strict_aliases) {
                for kept in out.roots.iter().chain(&out.design_roots) {
                    let Ok(rel) = kept.strip_prefix(canon) else { continue };
                    let rebased = if rel.as_os_str().is_empty() { supplied.clone() } else { supplied.join(rel) };
                    record_strict_alias(&mut out.strict_aliases, rebased, kept.clone());
                }
            }
        }
        out
    }

    /// Also the folder of the design at `path` (the open design), when
    /// [`design_folder_refusal`] allows it; hidden entries inside it stay out of reach. It is the
    /// folder of the file as [`PathScope::check`] resolves it: a link to a design elsewhere puts
    /// the folder it leads to in reach, never the folder the link lies in.
    pub fn with_design(self, path: Option<&str>) -> PathScope {
        if self.strict_roots {
            return self;
        }
        let file = path.and_then(|p| resolve(std::path::Path::new(p)).ok());
        match file.as_deref().and_then(std::path::Path::parent) {
            Some(d) => self.with_design_root(d),
            None => self,
        }
    }

    /// Also the folder of `path`, a design file an agent opened or saved (#7181), on the same
    /// terms as the open design's. On Windows its text is judged first, as [`PathScope::check`]
    /// judges a path: resolving a UNC path would already make Windows connect out.
    pub fn with_design_file(self, path: &str) -> PathScope {
        if self.strict_roots || (cfg!(windows) && windows_refusal(path).is_some()) {
            return self;
        }
        self.with_design(Some(path))
    }

    /// Also `dir`, a folder an agent opened or saved a design in (a request's `design_folders`),
    /// on the same terms as the open design's folder, its text judged first on Windows.
    pub fn with_design_folder(self, dir: &std::path::Path) -> PathScope {
        if self.strict_roots || (cfg!(windows) && windows_refusal(&dir.to_string_lossy()).is_some()) {
            return self;
        }
        self.with_design_root(dir)
    }

    /// Also the one file at `file`, to read and never to write: where [`destination`] found the
    /// path of a file led before the app wrote it for a bridged server. Its folder does not join.
    /// `file` is taken as it is, never resolved again, so a link put in its place since leads out
    /// of the scope and is refused. Anything but a file there adds nothing.
    pub fn with_file_to_read(mut self, file: &std::path::Path) -> PathScope {
        if self.strict_roots {
            return self;
        }
        if std::fs::symlink_metadata(file).is_ok_and(|m| m.is_file()) && !self.contains(file) {
            self.roots.push(file.to_path_buf());
            self.read_only.push(file.to_path_buf());
        }
        self
    }

    /// Record `dir` as a design folder when [`design_folder_refusal`] allows it, unless strict
    /// automation confinement is active.
    fn with_design_root(mut self, dir: &std::path::Path) -> PathScope {
        if self.strict_roots {
            return self;
        }
        if design_folder_refusal(dir).is_none()
            && let Some(d) = canonical(dir)
            && !self.design_roots.contains(&d)
        {
            if self.design_roots.len() >= MAX_DESIGN_FOLDERS {
                self.design_roots.remove(0);
            }
            self.design_roots.push(d);
        }
        self
    }

    /// The folders named on purpose.
    pub fn roots(&self) -> &[std::path::PathBuf] {
        &self.roots
    }

    /// The folders whose descendants must have visible names.
    pub fn design_roots(&self) -> &[std::path::PathBuf] {
        &self.design_roots
    }

    /// Whether `path` lies inside one of the folders, after following symlinks and `..`, to read.
    pub fn check(&self, path: &str) -> Result<()> {
        self.check_path(path, false, false)
    }

    /// [`PathScope::check`] for writing to, replacing or removing the existing `path`: it must also
    /// lie in a folder the scope may write ([`PathScope::with_read_only`]).
    pub fn check_write(&self, path: &str) -> Result<()> {
        self.check_path(path, false, true)
    }

    /// Check a destination to write whose parent directories may not exist yet, without creating
    /// them. Existing ancestors still resolve through symlinks; missing components must be normal
    /// names. A folder of the scope that is read-only ([`PathScope::with_read_only`]) refuses it.
    pub fn check_new(&self, path: &str) -> Result<()> {
        self.check_path(path, true, true)
    }

    /// [`PathScope::check_new`] for a path that is only resolved or read, never written: a
    /// read-only folder of the scope counts.
    pub fn check_new_read(&self, path: &str) -> Result<()> {
        self.check_path(path, true, false)
    }

    /// Refuse a write to `path` only when it lies in a read-only folder of the scope and no
    /// writable one: whatever else the scope would say is left to the caller's own checks. For
    /// writers that also serve the app's own folders, which a scope does not name.
    pub fn check_not_read_only(&self, path: &str) -> Result<()> {
        if self.strict_roots {
            return self.check_path(path, true, true);
        }
        if self.read_only.is_empty() {
            return Ok(());
        }
        match resolve_new(std::path::Path::new(path)) {
            Ok(resolved) if self.contains(&resolved) && !self.writes_reach(&resolved) => {
                note_refused_path();
                Err(self.read_only_refusal(path, &resolved))
            }
            _ => Ok(()),
        }
    }

    /// The refusal of a write inside a read-only folder: it names the folder that needs write access.
    fn read_only_refusal(&self, path: &str, resolved: &std::path::Path) -> Error {
        let folder = self.read_only.iter().filter(|r| resolved.starts_with(r)).max_by_key(|r| r.components().count());
        let folder = folder.map_or_else(|| path.to_string(), |f| f.display().to_string());
        Error::new(
            ErrorKind::PermissionDenied,
            format!("{path}: the folder {folder} is granted for reading only; writing here needs write access to {folder}"),
        )
    }

    fn check_path(&self, path: &str, new: bool, write: bool) -> Result<()> {
        let judged = self.judge_path(path, new, write);
        // A missing folder inside the scope is an answer about the disk, not a refusal.
        if judged.as_ref().is_err_and(|e| e.kind() == ErrorKind::PermissionDenied) {
            note_refused_path();
        }
        judged
    }

    /// Evaluate whether `path` is allowed under this scope (strict automation rules or default
    /// `--allow-path` rules).
    fn judge_path(&self, path: &str, new: bool, write: bool) -> Result<()> {
        if self.strict_roots {
            return self.judge_strict_path(path, new, write);
        }
        let refused = || {
            let roots: Vec<String> = self.roots.iter().chain(&self.design_roots).map(|r| r.display().to_string()).collect();
            // A rejected folder is named by its supplied spelling and by its absolute one, so
            // `exports` given relative also matches a request for `/work/exports/x.sc`.
            let request = std::path::absolute(path).ok();
            let names_root = |r: &RejectedRoot| {
                std::path::Path::new(path).starts_with(&r.path)
                    || matches!((&request, std::path::absolute(&r.path).ok()), (Some(q), Some(a)) if q.starts_with(&a))
            };
            let roots = if roots.is_empty() { "none".into() } else { roots.join(", ") };
            if let Some(r) = self.rejected.iter().find(|r| names_root(r)) {
                let named =
                    if self.assistant { "in Preferences > Assistant > Allowed folders (or with `--allow-path`)" } else { "with `--allow-path`" };
                return Error::new(
                    ErrorKind::PermissionDenied,
                    format!(
                        "{path}: outside the folders this agent may use ({roots}); the folder {} was named {named} but {}, so it was left out",
                        r.path.display(),
                        r.reason
                    ),
                );
            }
            let allow = self.how_to_allow();
            Error::new(ErrorKind::PermissionDenied, format!("{path}: outside the folders this agent may use ({roots}); {allow}"))
        };
        let windows = |why: &str| Error::new(ErrorKind::PermissionDenied, format!("{path}: not allowed for this agent: {why}"));
        // Judged from the text before any filesystem call: resolving a UNC path would already
        // make Windows connect out, and a device name opens the device. Only a share that holds a
        // folder of the scope is connected to: the user named it.
        if cfg!(windows)
            && let Some(why) = self.text_refusal(path)
        {
            return Err(windows(why));
        }
        if new && cfg!(windows) && path.split(['/', '\\']).any(|part| !matches!(part, "." | "..") && part.ends_with(['.', ' '])) {
            return Err(windows("trailing dots or spaces in a future path"));
        }
        touched();
        // A link that leads to a share is known by what it says, before that server is asked.
        if cfg!(windows)
            && let Some(why) = link_refusal(std::path::Path::new(path), |place| self.text_refusal(place))
        {
            return Err(windows(why));
        }
        let resolved = match if new { resolve_new(std::path::Path::new(path)) } else { resolve(std::path::Path::new(path)) } {
            Ok(r) => r,
            Err(e) if e.kind() == ErrorKind::NotFound => return Err(self.missing_folder(path).unwrap_or_else(refused)),
            Err(_) => return Err(refused()),
        };
        // Judged again once resolved: a link or junction inside an allowed folder may lead to a
        // network share or a device even though the path given looked local.
        if cfg!(windows) && !local_drive_path(&resolved) && self.text_refusal(&resolved.to_string_lossy()).is_some() {
            return Err(windows(OTHER_SHARE));
        }
        if !self.contains(&resolved) {
            return Err(refused());
        }
        if write && !self.writes_reach(&resolved) {
            return Err(self.read_only_refusal(path, &resolved));
        }
        Ok(())
    }

    /// Fail-closed check used by [`PathScope::automation`]: refuses empty paths, NUL bytes,
    /// relative paths, `..` traversal, Windows unsafe spellings, paths outside granted roots,
    /// and symlinks at or beneath any granted root.
    fn judge_strict_path(&self, path: &str, new: bool, write: bool) -> Result<()> {
        let denied = |why: String| Error::new(ErrorKind::PermissionDenied, format!("{path}: {why}"));
        if path.is_empty() || path.contains('\0') {
            return Err(denied("invalid path under automation root confinement".into()));
        }
        let req = std::path::Path::new(path);
        if !req.is_absolute() {
            return Err(denied(format!("relative paths are not allowed under automation root confinement; {}", self.how_to_allow())));
        }
        if req.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
            return Err(denied("path traversal (`..`) is not allowed under automation root confinement".into()));
        }
        if cfg!(windows)
            && let Some(why) = self.text_refusal(path)
        {
            return Err(denied(format!("not allowed for this agent: {why}")));
        }
        // Win32 drops trailing dots and spaces, so `link.json.` opens `link.json`, but the verbatim
        // lookup used for the symlink check does not. Refused for reads and writes, new or existing.
        if cfg!(windows) && path.split(['/', '\\']).any(|part| !matches!(part, "." | "..") && part.ends_with(['.', ' '])) {
            return Err(denied("not allowed for this agent: trailing dots or spaces in a path".into()));
        }
        touched();
        let Some((canon, rel)) = self.match_strict_root(req) else {
            let roots: Vec<String> = self.roots.iter().map(|r| r.display().to_string()).collect();
            let roots = if roots.is_empty() { "none".into() } else { roots.join(", ") };
            return Err(denied(format!("outside the automation roots ({roots}); {}", self.how_to_allow())));
        };
        let root_meta = std::fs::symlink_metadata(canon).map_err(|e| denied(format!("automation root cannot be verified ({e})")))?;
        if root_meta.file_type().is_symlink() || !root_meta.file_type().is_dir() {
            return Err(denied("automation root is no longer a real directory".into()));
        }
        let mut at = canon.to_path_buf();
        let mut longest_existing = at.clone();
        let mut missing = false;
        for component in rel.components() {
            match component {
                std::path::Component::CurDir => continue,
                std::path::Component::Normal(seg) => {
                    at.push(seg);
                    if missing {
                        continue;
                    }
                    match std::fs::symlink_metadata(&at) {
                        Ok(meta) if meta.file_type().is_symlink() => {
                            return Err(denied("symlinks are not allowed under automation root confinement".into()));
                        }
                        Ok(_) => longest_existing = at.clone(),
                        Err(e) if e.kind() == ErrorKind::NotFound => missing = true,
                        Err(e) => return Err(denied(format!("cannot verify path under automation root confinement ({e})"))),
                    }
                }
                _ => return Err(denied("invalid path component under automation root confinement".into())),
            }
        }
        if !new && missing && at.parent().is_some_and(|parent| parent != longest_existing) {
            return Err(Error::new(
                ErrorKind::NotFound,
                format!("{path}: its folder does not exist (nothing exists below {}); create the folder first", longest_existing.display()),
            ));
        }
        let check_existing =
            one_spelling(&longest_existing).map_err(|e| denied(format!("cannot verify path under automation root confinement ({e})")))?;
        if !check_existing.starts_with(canon) {
            return Err(denied("resolved path escapes the granted automation root".into()));
        }
        if cfg!(windows) && !local_drive_path(&at) && self.text_refusal(&at.to_string_lossy()).is_some() {
            return Err(denied(format!("not allowed for this agent: {OTHER_SHARE}")));
        }
        if !self.contains(&at) {
            return Err(denied(format!("outside the automation roots; {}", self.how_to_allow())));
        }
        if write && !self.writes_reach(&at) {
            return Err(self.read_only_refusal(path, &at));
        }
        Ok(())
    }

    /// Match `req` against the longest canonical root or a still-valid alias root spelling.
    fn match_strict_root<'a>(&'a self, req: &'a std::path::Path) -> Option<(&'a std::path::Path, &'a std::path::Path)> {
        let best_canon = self
            .roots
            .iter()
            .chain(&self.design_roots)
            .filter_map(|r| req.strip_prefix(r).ok().map(|rel| (r.as_path(), rel, r.components().count())))
            .max_by_key(|(_, _, n)| *n);
        let best_alias = self
            .strict_aliases
            .iter()
            .filter_map(|(supplied, canon)| {
                let rel = req.strip_prefix(supplied).ok()?;
                (one_spelling(supplied).ok().as_deref() == Some(canon.as_path())).then_some((canon.as_path(), rel, supplied.components().count()))
            })
            .max_by_key(|(_, _, n)| *n);
        match (best_canon, best_alias) {
            (Some((c, r, cn)), Some((ac, ar, an))) if an > cn => Some((ac, ar)),
            (Some((c, r, _)), _) => Some((c, r)),
            (None, Some((ac, ar, _))) => Some((ac, ar)),
            (None, None) => None,
        }
    }

    /// [`windows_refusal`], but for a path on a network share that holds a folder of the scope only
    /// its names are judged (#28204). Text only: which folder of that share it is in is asked once
    /// it is resolved.
    fn text_refusal(&self, path: &str) -> Option<&'static str> {
        let why = windows_refusal(path)?;
        let Some((server, share, rest)) = share_of(path) else { return Some(why) };
        if !self.opens_share(&server, &share) {
            return Some(OTHER_SHARE);
        }
        // The rule [`windows_refusal`] has for a verbatim path on a drive.
        let verbatim = path.replace('/', "\\").starts_with(r"\\?\");
        if verbatim && dots_in_verbatim(&rest) { Some(DOTS_IN_VERBATIM) } else { names_refusal(&rest) }
    }

    /// Whether the user named a folder on this network share, in any case of its letters (the ones
    /// [`one_share_spelling`] folds).
    fn opens_share(&self, server: &str, share: &str) -> bool {
        let key = |server: &str, share: &str| (folded(server), folded(share));
        let asked = key(server, share);
        self.roots.iter().chain(&self.share_roots).filter_map(|r| share_of(r.to_str()?)).any(|(s, h, _)| key(&s, &h) == asked)
    }

    /// Whether the resolved path `p` lies inside a folder of the scope that may be written: one
    /// that is not read-only, on the same terms as [`PathScope::contains`].
    fn writes_reach(&self, p: &std::path::Path) -> bool {
        if self.read_only.is_empty() {
            return self.contains(p);
        }
        let visible = |rel: &std::path::Path| !rel.components().any(|c| hidden(c.as_os_str()));
        let writable = |r: &&std::path::PathBuf| !self.read_only.contains(r);
        self.roots.iter().filter(writable).any(|r| p.strip_prefix(r).is_ok_and(|rel| !self.roots_skip_hidden || visible(rel)))
            || self.design_roots.iter().filter(writable).any(|r| p.strip_prefix(r).is_ok_and(visible))
    }

    /// Whether the resolved path `p` ([`destination`]) lies inside one of the folders, to read. It
    /// touches no file and is not a refusal ([`refused_paths`]).
    pub fn contains(&self, p: &std::path::Path) -> bool {
        let visible = |rel: &std::path::Path| !rel.components().any(|c| hidden(c.as_os_str()));
        let inside_design = || self.design_roots.iter().any(|r| p.strip_prefix(r).is_ok_and(visible));
        self.roots.iter().any(|r| p.strip_prefix(r).is_ok_and(|rel| !self.roots_skip_hidden || visible(rel))) || inside_design()
    }

    /// The "folder does not exist" error for a path whose folder is missing, but only when the
    /// nearest folder that does exist is one of the scope's own: telling the user which folder is
    /// missing must not become a way to probe the disk outside it.
    fn missing_folder(&self, path: &str) -> Option<Error> {
        let given = std::path::Path::new(path);
        // A dangling link (the path itself, or in its folders) is not a missing folder: it leads
        // somewhere, and that is refused.
        let mut missing = given.parent()?;
        let existing = loop {
            let here = if missing.as_os_str().is_empty() { std::path::Path::new(".") } else { missing };
            if let Ok(c) = one_spelling(here) {
                break c;
            }
            if std::fs::symlink_metadata(here).is_ok() {
                return None;
            }
            missing = missing.parent()?;
        };
        if std::fs::symlink_metadata(given).is_ok() {
            return None;
        }
        self.contains(&existing).then(|| {
            Error::new(
                ErrorKind::NotFound,
                format!("{path}: its folder does not exist (nothing exists below {}); create the folder first", existing.display()),
            )
        })
    }
}

/// Why a path on a network share no folder of the scope is on is refused.
const OTHER_SHARE: &str = "a network share is reached only through a folder on it that the user allowed, by the same server name";

/// Whether a resolved path is on a local drive (`C:\…` or `\\?\C:\…`) with no `:` or device
/// name in it. Always true off Windows, where these rules don't apply.
fn local_drive_path(p: &std::path::Path) -> bool {
    #[cfg(windows)]
    {
        let drive = matches!(
            p.components().next(),
            Some(std::path::Component::Prefix(x)) if matches!(x.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_))
        );
        drive && windows_refusal(&p.to_string_lossy()).is_none()
    }
    #[cfg(not(windows))]
    {
        let _ = p;
        true
    }
}

/// Why a place a link on the way to `path` leads to may not be reached: one off this computer's
/// drives that `refusal` refuses from its text, such as a network share nobody named. Every link is
/// read where it stands and none is followed, so no other server is asked. A drive letter counts as
/// a drive of this computer, whatever is mapped to it.
fn link_refusal(path: &std::path::Path, refusal: impl Fn(&str) -> Option<&'static str>) -> Option<&'static str> {
    // A link that can't be read could lead anywhere.
    along_links(path, |place| place.map_or(Some(OTHER_SHARE), &refusal))
}

/// Where a link on the way to `path`, a path on this computer, leads on Windows when that is not to
/// a file of this computer, read as [`link_refusal`] reads links. A drive mounted in a folder is
/// this computer's. `None` also where a link can't be read: there is no place to name.
fn linked_place(path: &str) -> Option<Remote> {
    let path = std::path::Path::new(path);
    if !cfg!(windows) || !path.is_absolute() {
        return None;
    }
    along_links(path, |place| Some(place.and_then(remote))).flatten()
}

/// Walk `path` one name at a time, reading each link where it stands and going on where it leads,
/// and give each place off this computer's drives to `judge` before anything there is asked: its
/// answer ends the walk. `None` stands for a link that can't be read, or links without an end.
fn along_links<T>(path: &std::path::Path, judge: impl Fn(Option<&str>) -> Option<T>) -> Option<T> {
    use std::path::{Component, Prefix};
    // As many links as Windows follows in one path.
    const LINKS: usize = 63;
    let Ok(mut way) = std::path::absolute(path) else { return None };
    for _ in 0..=LINKS {
        let mut at = std::path::PathBuf::new();
        let mut parts = way.components();
        let next = loop {
            let part = parts.next()?;
            at.push(part);
            if let Component::Prefix(prefix) = part {
                let here = match prefix.kind() {
                    Prefix::Disk(_) | Prefix::VerbatimDisk(_) => true,
                    // A drive mounted in a folder has no letter there.
                    Prefix::Verbatim(name) => name.to_string_lossy().to_ascii_lowercase().starts_with("volume{"),
                    _ => false,
                };
                if !here && let Some(found) = judge(Some(&way.to_string_lossy())) {
                    return Some(found);
                }
            }
            let link = matches!(part, Component::Normal(_)) && std::fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink());
            if link {
                let Ok(to) = std::fs::read_link(&at) else { return judge(None) };
                break at.parent().unwrap_or(&at).join(to).join(parts.as_path());
            }
        };
        let Ok(next) = std::path::absolute(next) else { return None };
        way = next;
    }
    judge(None)
}

/// Why Windows would not treat `path` as a plain file on a local drive, judged by Windows rules
/// from the text alone (so it is tested on every platform): UNC, device (`\\.\`), NT (`\??\`) and
/// verbatim paths other than a verbatim drive (`\\?\C:\`), drive-relative paths (`C:file`), a `:`
/// inside a name (alternate data streams), reserved device names (`NUL`, `COM1.txt`, …),
/// short (8.3) names, and `.` or `..` in a verbatim path ([`dots_in_verbatim`]).
pub fn windows_refusal(path: &str) -> Option<&'static str> {
    let norm = path.replace('/', "\\");
    let drive = |s: &str| matches!(s.as_bytes(), [d, b':', ..] if d.is_ascii_alphabetic());
    let drive_abs = |s: &str| matches!(s.as_bytes(), [d, b':', b'\\', ..] if d.is_ascii_alphabetic());
    let body = if let Some(v) = norm.strip_prefix("\\\\?\\") {
        if !drive_abs(v) {
            return Some("only paths on a local drive (no UNC, device or volume paths)");
        }
        if dots_in_verbatim(v) {
            return Some(DOTS_IN_VERBATIM);
        }
        v.get(2..).unwrap_or("")
    } else if norm.starts_with("\\\\") || norm.starts_with("\\??\\") {
        return Some("network (UNC), device and NT namespace paths");
    } else if drive(&norm) {
        if !drive_abs(&norm) {
            return Some("drive-relative paths (`C:file`)");
        }
        norm.get(2..).unwrap_or("")
    } else {
        &norm
    };
    names_refusal(body)
}

/// Why Windows would not treat one of the names of `body` (a path below its drive or share, with
/// `\` between them) as a plain file or folder.
fn names_refusal(body: &str) -> Option<&'static str> {
    for name in body.split('\\').filter(|n| !n.is_empty()) {
        if name.contains(':') {
            return Some("`:` in a file name (alternate data streams)");
        }
        // A short (8.3) name such as `PROGRA~1` or `SSH~1` is another spelling of a folder whose
        // real name could be anything; canonicalising expands existing ones, and a new file's
        // name must not be one.
        if short_name(name) {
            return Some("short (8.3) names such as `PROGRA~1`");
        }
        if device_name(name) {
            return Some("reserved device names (CON, NUL, COM1, …)");
        }
    }
    None
}

/// Why a path [`dots_in_verbatim`] finds is refused.
const DOTS_IN_VERBATIM: &str = "`.` or `..` in a path that starts with `\\\\?\\`";

/// Whether `rest`, a path after its `\\?\` with every slash a `\`, has a part of only dots and
/// spaces, such as `.` or `..`: the text does not say which file is meant.
fn dots_in_verbatim(rest: &str) -> bool {
    rest.split('\\').any(|name| !name.is_empty() && name.trim_end_matches(['.', ' ']).is_empty())
}

/// Whether a file or folder name is one Windows keeps for a device (`NUL`, `NUL:`, `com1.txt`,
/// `Con .x`).
pub(crate) fn device_name(name: &str) -> bool {
    let stem = name.split(['.', ':']).next().unwrap_or("").trim_end_matches([' ', '.']).to_uppercase();
    let numbered =
        |p: &str| stem.strip_prefix(p).is_some_and(|n| matches!(n, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"));
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || numbered("COM") || numbered("LPT")
}

/// Public form of [`device_name`] for callers that rename reserved stems (export / split-to-files)
/// instead of refusing the whole path.
pub fn is_windows_device_name(name: &str) -> bool {
    device_name(name)
}

/// A file name as a disk that ignores case and Unicode form compares it (Windows, and macOS by
/// default): lower case, then NFC. `Étagère.sc`, `étagère.sc` and the same name with its accents
/// as separate marks are one file there, so callers that must not write one file twice, or must
/// not replace a neighbour that differs only so, compare by this key on every system.
pub fn name_key(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization as _;
    name.to_lowercase().nfc().collect()
}

/// Where a path would lead other than to a file on this computer, judged from its text by Windows
/// rules on every platform (a design made on one system is opened on another).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Remote {
    /// A file on another computer (`\\host\share\…`, `\\?\UNC\host\…`): the host as written.
    Network(String),
    /// A device or NT namespace path (`\\.\pipe\x`, `\\?\Volume{…}`, `\??\…`), a reserved
    /// device name (`NUL`, `COM1.txt`), or a path after `\\?\` with `.` or `..` in it.
    Device,
}

/// Where `path` leads when it is not to a file on this computer (`None`: a local path, absolute
/// or relative). Text only: nothing on disk or the network is asked.
pub fn remote(path: &str) -> Option<Remote> {
    let norm = path.trim().replace('/', "\\");
    let host = |rest: &str| -> Remote {
        let h = rest.split('\\').next().unwrap_or("").trim();
        if h.is_empty() || h == "." || h == "?" { Remote::Device } else { Remote::Network(h.to_string()) }
    };
    let starts = |p: &str| norm.get(..p.len()).is_some_and(|s| s.eq_ignore_ascii_case(p));
    let body = if starts("\\\\?\\UNC\\") || starts("\\??\\UNC\\") {
        return Some(host(norm.get(8..).unwrap_or("")));
    } else if let Some(v) = norm.strip_prefix("\\\\?\\") {
        if !matches!(v.as_bytes(), [d, b':', b'\\', ..] if d.is_ascii_alphabetic()) || dots_in_verbatim(v) {
            return Some(Remote::Device);
        }
        v
    } else if norm.starts_with("\\\\.\\") || norm.starts_with("\\??\\") || norm == "\\\\." || norm == "\\\\?" {
        return Some(Remote::Device);
    } else if let Some(rest) = norm.strip_prefix("\\\\") {
        return Some(host(rest));
    } else {
        norm.as_str()
    };
    body.split('\\').filter(|n| !n.is_empty()).any(device_name).then_some(Remote::Device)
}

/// Which network hosts the paths a design names may lead to. Empty by default: a design that
/// names `\\host\share\part.solidcraft` reaches nothing on the network until the user allows that
/// host, since on Windows merely asking whether the file exists connects to the host and sends
/// it the user's sign-in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetworkPolicy {
    /// Every host (a managed organisation that keeps its designs on file servers).
    pub allow_all: bool,
    /// Hosts allowed by name (case does not matter; a leading `\\` is ignored).
    pub hosts: Vec<String>,
}

impl NetworkPolicy {
    const NONE: NetworkPolicy = NetworkPolicy { allow_all: false, hosts: Vec::new() };

    /// Whether `host` is allowed.
    pub fn allows(&self, host: &str) -> bool {
        let host = host_key(host);
        self.allow_all || (!host.is_empty() && self.hosts.iter().any(|h| host_key(h) == host))
    }
}

/// A host name as compared: without `\\` around it, lower case.
fn host_key(host: &str) -> String {
    host.trim().trim_matches('\\').trim_matches('/').to_ascii_lowercase()
}

static NETWORK: std::sync::RwLock<NetworkPolicy> = std::sync::RwLock::new(NetworkPolicy::NONE);

thread_local! {
    static ONCE_HOSTS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    static FILE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static UNREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The count [`refused_paths`] reads. A worker thread that runs for a caller (the evaluation
    /// carrier, [`ThreadContext`]) counts into the caller's.
    static REFUSED_PATHS: std::cell::RefCell<Arc<AtomicUsize>> = std::cell::RefCell::new(Arc::default());
}

/// How many paths an agent's scope ([`PathScope`], and [`check_design_path`] or
/// [`check_new_named_path`] while a scope is active) has refused on this thread so far, and on
/// the worker threads it started. A caller compares the count before and after a call to tell a
/// refused path from the call's own error.
pub fn refused_paths() -> usize {
    REFUSED_PATHS.with(|c| c.borrow().load(Ordering::Relaxed))
}

fn note_refused_path() {
    REFUSED_PATHS.with(|c| c.borrow().fetch_add(1, Ordering::Relaxed));
}

/// This thread's count of refused paths, for its workers to count into.
fn refusal_count() -> Arc<AtomicUsize> {
    REFUSED_PATHS.with(|c| c.borrow().clone())
}

/// Run `f` with this thread's refused paths counted into `count`, a caller's.
fn counting_into<T>(count: &Arc<AtomicUsize>, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<Arc<AtomicUsize>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(own) = self.0.take() {
                REFUSED_PATHS.with(|c| *c.borrow_mut() = own);
            }
        }
    }
    let _restore = Restore(Some(REFUSED_PATHS.with(|c| c.replace(count.clone()))));
    f()
}

/// The hosts allowed for every design (the app's preferences).
pub fn set_network_policy(policy: NetworkPolicy) {
    if let Ok(mut p) = NETWORK.write()
        && *p != policy
    {
        *p = policy;
    }
}

/// The hosts allowed for every design.
pub fn network_policy() -> NetworkPolicy {
    NETWORK.read().map(|p| p.clone()).unwrap_or_default()
}

/// Run `f` with `hosts` also allowed on this thread: the user allowed them for this one action
/// ("Allow once"), or picked the file on them in a file dialog.
pub fn allowing_hosts<T>(hosts: &[String], f: impl FnOnce() -> T) -> T {
    struct Restore(usize);
    impl Drop for Restore {
        fn drop(&mut self) {
            let n = self.0;
            ONCE_HOSTS.with(|h| h.borrow_mut().truncate(n));
        }
    }
    let _restore = Restore(ONCE_HOSTS.with(|h| {
        let mut h = h.borrow_mut();
        let n = h.len();
        h.extend(hosts.iter().cloned());
        n
    }));
    f()
}

/// The network hosts temporarily allowed on this thread via [`allowing_hosts`], to propagate to
/// worker threads started for the same action.
pub fn current_allowed_hosts() -> Vec<String> {
    ONCE_HOSTS.with(|h| h.borrow().clone())
}

/// The network host reading `path` reaches: the one it names, or the one a link on its way leads
/// to (on Windows).
pub fn network_host(path: &str) -> Option<String> {
    match remote(path).or_else(|| linked_place(path))? {
        Remote::Network(host) => Some(host),
        Remote::Device => None,
    }
}

/// Why a path a design names may not be reached, or `None` when it may: a device path never; a
/// network path when its host is allowed (the preferences, [`allowing_hosts`], or the host the
/// design itself was opened from, `design`, which the user already connected to). A path on this
/// computer follows the rule of the place a link in it leads to; under an agent's scope [`check`]
/// judges such links, by the folders the scope opens. With no scope, a link that can't be read
/// names no place, and its path counts as one on this computer.
pub fn design_path_refusal(path: &str, design: Option<&str>) -> Option<Remote> {
    let linked = || if SCOPE.with(|s| s.borrow().is_some()) { None } else { linked_place(path) };
    refused_place(remote(path).or_else(linked)?, design)
}

/// `place`, unless it is a host the design saved at `design` may reach.
fn refused_place(r: Remote, design: Option<&str>) -> Option<Remote> {
    let Remote::Network(host) = &r else { return Some(r) };
    let own = design.and_then(network_host).is_some_and(|d| host_key(&d) == host_key(host));
    let once = || ONCE_HOSTS.with(|h| h.borrow().iter().any(|x| host_key(x) == host_key(host)));
    if own || once() || network_policy().allows(host) { None } else { Some(r) }
}

/// The error for a refused design path.
fn design_path_error(path: &str, why: &Remote) -> Error {
    let text = match why {
        Remote::Network(host) => format!(
            "{path}: on the network location \\\\{host}, which designs may not reach until you allow that server \
             (Update Links, Open Linked Design or Reload from file asks; or Preferences › Design › Network locations)"
        ),
        Remote::Device => format!("{path}: names a device, or has `.` or `..` after `\\\\?\\`; give the plain path of a file"),
    };
    Error::new(ErrorKind::PermissionDenied, text)
}

/// Check a path a design names (a linked design, a font file, a point cloud's file) before anything reads it, judged
/// from its text first: a network path whose host isn't allowed, or a device path, is refused
/// without a filesystem call. An agent's scope ([`check`]) applies on top. A path in a folder the
/// person names goes through [`check_named_path`] instead.
pub fn check_design_path(path: &str, design: Option<&str>) -> Result<()> {
    unless_refused(path, design_path_refusal(path, design))?;
    check(path)
}

/// Whether [`check_design_path`] allows a path that is only compared with another: one it refuses
/// is no path the agent asked for, so [`refused_paths`] does not count it.
pub fn may_compare_design_path(path: &str, design: Option<&str>) -> bool {
    counting_into(&Arc::default(), || check_design_path(path, design)).is_ok()
}

/// [`check_design_path`] for a path in a folder the person or caller names, such as a library's
/// place: judged from its text and the agent's scope. A link in that folder is theirs, not a
/// design's, so where it leads is not asked about.
pub fn check_named_path(path: &str) -> Result<()> {
    unless_refused(path, named_path_refusal(path))?;
    check(path)
}

/// [`check_named_path`] for a file or folder about to be made: judged from its text the same
/// way, then the agent's scope as a new destination ([`check_new`]), whose folders need not exist.
pub fn check_new_named_path(path: &str) -> Result<()> {
    unless_refused(path, named_path_refusal(path))?;
    check_new(path)
}

fn named_path_refusal(path: &str) -> Option<Remote> {
    refused_place(remote(path)?, None)
}

/// The error for `path` when `why` refuses it. For an agent that is a path outside what it may
/// reach, as a refusal of its scope is, so it is counted while a scope is active.
fn unless_refused(path: &str, why: Option<Remote>) -> Result<()> {
    let Some(why) = why else { return Ok(()) };
    if SCOPE.with(|s| s.borrow().is_some()) {
        note_refused_path();
    }
    Err(design_path_error(path, &why))
}

/// [`read`] of a path a design names ([`check_design_path`] first).
pub fn read_design_path(path: &str, design: Option<&str>, max: usize) -> Result<Vec<u8>> {
    check_design_path(path, design)?;
    read(path, max)
}

/// Whether a path a design names is a file; `None` (unknown) when [`check_design_path`] refuses
/// it, which asks nothing of the disk or the network.
pub fn design_path_is_file(path: &str, design: Option<&str>) -> Option<bool> {
    design_path_refusal(path, design).is_none().then(|| is_file(path))
}

/// [`stamp`] of a path a design names; `None` when [`check_design_path`] refuses it, which asks
/// nothing of the disk or the network.
pub fn design_path_stamp(path: &str, design: Option<&str>) -> Option<(std::time::SystemTime, u64)> {
    design_path_refusal(path, design).is_none().then(|| stamp(path)).flatten()
}

/// [`stat`] of a path a design names; `None` when [`design_path_refusal`] refuses it, which asks
/// nothing of the disk or the network.
pub fn design_path_stat(path: &str, design: Option<&str>) -> Option<Result<FileStat>> {
    design_path_refusal(path, design).is_none().then(|| stat(path))
}

/// A font read may also use the installed-font folders. This grant applies
/// only to font reads, never to general file access or writes.
fn check_font_path(path: &str, dirs: Vec<std::path::PathBuf>) -> Result<()> {
    // Judged apart from this thread's count of refused paths: a font an installed-font folder
    // holds is no refusal, though the agent's scope alone refuses it, and a refused font is one.
    let judged = counting_into(&Arc::default(), || judge_font_path(path, dirs));
    if judged.as_ref().is_err_and(|e| e.kind() == ErrorKind::PermissionDenied) && SCOPE.with(|s| s.borrow().is_some()) {
        note_refused_path();
    }
    judged
}

/// Check a font file path against the active scope, falling back to installed font directories
/// only when strict automation confinement is not active.
fn judge_font_path(path: &str, dirs: Vec<std::path::PathBuf>) -> Result<()> {
    if let Some(why) = design_path_refusal(path, None) {
        return Err(design_path_error(path, &why));
    }
    match check_design_path(path, None) {
        Ok(()) => Ok(()),
        Err(error) => {
            if SCOPE.with(|s| s.borrow().as_ref().is_some_and(PathScope::is_strict)) {
                return Err(error);
            }
            // PathScope resolves both roots and the file, so a link or .. cannot
            // turn the font-folder grant into access to another folder. The folders are the
            // program's own: one on a network share opens nothing there, as nobody named that share.
            if !dirs.is_empty() && PathScope::of_agent(dirs, []).check(path).is_ok() { Ok(()) } else { Err(error) }
        }
    }
}

/// The folders installed fonts are looked up in (#29975): the system's, the user's and the
/// ones `SOLIDCRAFT_FONT_DIRS` names. Single files in that list are not granted.
fn installed_font_dirs() -> Vec<std::path::PathBuf> {
    solidcraft_doc::sketch::font_folders().into_iter().filter(|d| d.is_dir()).collect()
}

/// The checks the layers below ask before reading a file a design names (sketch text's font
/// files), and how the worker threads an evaluation starts keep this thread's scope and the
/// servers allowed for its action. Done once; every session and agent scope does it. In the
/// browser, font files are read from the files kept here, such as one from the file picker.
pub fn install_checks() {
    solidcraft_doc::sketch::set_font_file_check(|p| check_font_path(&p.to_string_lossy(), installed_font_dirs()).map_err(|e| e.to_string()));
    #[cfg(target_arch = "wasm32")]
    solidcraft_doc::sketch::set_font_file_reader(read_font_file);
    solidcraft_doc::worker_scope::set_carrier(carry_to_worker);
}

/// A font file kept here, at most `max` bytes (#35442). Only the browser reads fonts this way:
/// on a computer, [`read`] holds a font in an installed-font folder to the agent's scope, which
/// the font check above grants.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
fn read_font_file(path: &std::path::Path, max: u64) -> std::result::Result<Vec<u8>, String> {
    read(&path.to_string_lossy(), usize::try_from(max).unwrap_or(usize::MAX)).map_err(|e| e.to_string())
}

/// This thread's scope, servers allowed for its action and count of refused paths, for a worker
/// thread an evaluation starts.
fn carry_to_worker() -> solidcraft_doc::worker_scope::Carried {
    let scope = current_scope();
    let hosts = current_allowed_hosts();
    let refusals = refusal_count();
    Arc::new(move |f: &mut dyn FnMut()| counting_into(&refusals, || scoped(scope.clone(), || allowing_hosts(&hosts, &mut *f))))
}

/// File system calls made on this thread through this module (tests: a refused path made none).
#[doc(hidden)]
pub fn file_calls() -> usize {
    FILE_CALLS.with(|c| c.get())
}

/// Runs `f`, and says whether the system failed to give it a file, or a part of one, on this thread: the file is
/// gone, another program holds it, its drive is away. The error `f` ends with is words by then, and the file may be
/// readable again a moment later, so asking for it afterwards tells nothing (#36829). What was read and is no good, too
/// large or not allowed does not count.
pub fn noting_unread<T>(f: impl FnOnce() -> T) -> (T, bool) {
    let outer = UNREAD.replace(false);
    let made = f();
    let unread = UNREAD.get();
    UNREAD.set(outer || unread);
    (made, unread)
}

/// Runs `f`, which reads what its caller does well without: a file it did not get is not noted ([`noting_unread`]).
pub fn optional<T>(f: impl FnOnce() -> T) -> T {
    let before = UNREAD.get();
    let made = f();
    UNREAD.set(before);
    made
}

/// The system failed to give a file, or a part of it ([`noting_unread`]).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn unread(_: &Error) {
    UNREAD.set(true);
}

/// An open file whose failed reads are noted ([`noting_unread`]).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct NotedFile(pub(crate) std::fs::File);

#[cfg(not(target_arch = "wasm32"))]
impl std::io::Read for NotedFile {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        self.0.read(buf).inspect_err(unread)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl std::io::Seek for NotedFile {
    fn seek(&mut self, to: std::io::SeekFrom) -> Result<u64> {
        self.0.seek(to).inspect_err(unread)
    }
}

/// Whether the open file `held` is the one at `path`, and not one deleted or replaced since. A drive that can't tell
/// files apart is taken at its word; without another handle to ask with, nothing is known, and it is not.
#[cfg(not(target_arch = "wasm32"))]
pub fn is_at(held: &std::fs::File, path: &std::path::Path) -> bool {
    let Ok(there) = same_file::Handle::from_path(path) else { return false };
    let Ok(held) = held.try_clone() else { return false };
    same_file::Handle::from_file(held).map_or(true, |held| held == there)
}

/// Count one file system call (native).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn touched() {
    FILE_CALLS.with(|c| c.set(c.get().saturating_add(1)));
}

/// Whether a file or folder name looks like a short (8.3) name: a `~` and a digit (`PROGRA~1`).
pub(crate) fn short_name(name: &str) -> bool {
    name.as_bytes().windows(2).any(|w| w[0] == b'~' && w[1].is_ascii_digit())
}

/// Whether `c` is a format character (Unicode category Cf: the bidirectional controls, zero-width
/// joiners, the byte order mark): it shows nothing, so a name holding one can read as another.
pub(crate) fn invisible(c: char) -> bool {
    use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};
    c.general_category() == GeneralCategory::Format
}

/// `path` spelled with long names, for the folders SolidCraft derives from the environment
/// itself (the temporary folder, the recovery folder). On Windows those may hold a short (8.3)
/// name: the temporary folder is often `…\NAME~1.XYZ\AppData\Local\Temp`, with the user folder's
/// short name, when that folder's name is long, and [`windows_refusal`] refuses short names in
/// every path an agent's commands reach, the server's own folders included. A path with a short
/// name is resolved as far as it exists (the rest is appended as given) and loses the `\\?\`
/// prefix resolving adds. It stays as it is when it has no short name, can't be resolved or
/// doesn't resolve to a local drive, and off Windows.
pub fn long_names(path: &std::path::Path) -> std::path::PathBuf {
    if !cfg!(windows) || !path.iter().any(|n| short_name(&n.to_string_lossy())) {
        return path.to_path_buf();
    }
    let mut rest = Vec::new();
    let mut at = path;
    loop {
        if let Ok(full) = std::fs::canonicalize(at) {
            let local = full
                .to_str()
                .and_then(|f| f.strip_prefix(r"\\?\"))
                .filter(|f| matches!(f.as_bytes(), [d, b':', b'\\', ..] if d.is_ascii_alphabetic()));
            return local.map_or_else(|| path.to_path_buf(), |f| rest.iter().rev().fold(std::path::PathBuf::from(f), |p, n| p.join(n)));
        }
        let (Some(parent), Some(name)) = (at.parent(), at.file_name()) else { return path.to_path_buf() };
        rest.push(name);
        at = parent;
    }
}

/// Whether two paths name the same file, judged from their text alone. It never asks the disk, so it
/// suits the window thread, a file on a slow network share and a file that is gone. The paths are
/// equal as written or once made absolute: redundant separators and `.` don't count, nor on Windows
/// `/` against `\` or the drive letter's case (#27583). It doesn't guess how symlinks resolve `..`,
/// and it never lowercases other names, because Windows can host case-sensitive folders. In the
/// browser the in-memory file names are exact strings. A caller that may touch the disk can
/// `canonicalize` both paths first.
pub fn same_path_text(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let (Ok(a), Ok(b)) = (std::path::absolute(a), std::path::absolute(b)) {
        return a == b;
    }
    false
}

/// Whether two paths name the same file, asking the disk where that is safe: the one answer for
/// "is this the open design / the file being moved / the linked file" (#27594). Equal text is the
/// same file. Natively both paths are then canonicalized, which resolves symlinks and, on a
/// case-insensitive filesystem, case; nothing is lowercased, because Windows can host
/// case-sensitive folders. A path [`design_path_refusal`] refuses for the other (a network location
/// not allowed, other than the host the other path is on, or a device) is never resolved: on
/// Windows that connects to the host before any "network location" question. When either path
/// can't be resolved, a file that is gone included, the answer is [`same_path_text`]'s, so a deleted
/// file still matches its open editing session. In the browser it is [`same_path_text`].
pub fn same_file(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let reachable = |p: &str, other: &str| design_path_refusal(p, Some(other)).is_none();
        if reachable(a, b)
            && reachable(b, a)
            && let (Ok(a), Ok(b)) = (canonicalize(a).map(system_spelling), canonicalize(b).map(system_spelling))
        {
            return a == b;
        }
    }
    same_path_text(a, b)
}

/// The temporary folder in the browser. std has none there (`std::env::temp_dir` panics on
/// wasm32-unknown-unknown), so it is a folder of the in-memory files: what is written in it stays
/// in memory, neither stored nor downloaded (#7192).
pub const BROWSER_TEMP: &str = "/tmp";

/// The temporary folder spelled with long names ([`long_names`]), for the folders SolidCraft
/// makes in it; [`BROWSER_TEMP`] in the browser.
///
/// A test that gives a folder in it to a [`PathScope`] takes it from here too: on Windows
/// `std::env::temp_dir` can hold a short (8.3) name, which a scope refuses (#37332).
pub fn temp_dir() -> std::path::PathBuf {
    if cfg!(target_arch = "wasm32") {
        return std::path::PathBuf::from(BROWSER_TEMP);
    }
    long_names(&std::env::temp_dir())
}

/// The system's temporary folder holding `path`, when an agent's [`PathScope`] is active on this
/// thread and `path` (an existing file, or one whose folder exists) lies inside that folder. An
/// agent's design saved there is at risk: the system may empty the folder (Windows' Storage
/// Sense and Disk Cleanup delete old files in it), and the MCP server's own folder in it
/// (`solidcraft-mcp-<pid>-<n>`) is a new one each session, so a later session cannot reach it.
/// `None` without a scope: the user's own saves and the CLI are not judged.
pub fn agent_path_in_temp_dir(path: &str) -> Option<std::path::PathBuf> {
    if cfg!(target_arch = "wasm32") || !SCOPE.with(|s| s.borrow().is_some()) {
        return None;
    }
    let temp = canonical(&temp_dir()).filter(|t| t.parent().is_some())?;
    let p = std::path::Path::new(path);
    let resolved = canonical(p).or_else(|| Some(canonical(p.parent()?)?.join(p.file_name()?)))?;
    resolved.starts_with(&temp).then_some(temp)
}

/// `path` with symlinks and `..` resolved. A file that doesn't exist yet resolves through its
/// folder, which must exist; a symlink whose target is missing is refused (writing through it
/// would land wherever it points).
fn resolve(path: &std::path::Path) -> Result<std::path::PathBuf> {
    match one_spelling(path) {
        Ok(p) => Ok(p),
        Err(e) if e.kind() == ErrorKind::NotFound && std::fs::symlink_metadata(path).is_err() => {
            let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else { return Err(e) };
            let parent = if parent.as_os_str().is_empty() { std::path::Path::new(".") } else { parent };
            Ok(one_spelling(parent)?.join(name))
        }
        Err(e) => Err(e),
    }
}

/// Where a file written to `path` (given in full) goes, links resolved: the file there now, or a
/// new one in a folder that exists. `None` for a relative path, one Windows refuses to an agent,
/// or one that leads nowhere. It says nothing about whether the caller may read or write there.
pub fn destination(path: &str) -> Option<std::path::PathBuf> {
    if cfg!(target_arch = "wasm32")
        || (cfg!(windows) && (windows_refusal(path).is_some() || link_refusal(std::path::Path::new(path), windows_refusal).is_some()))
        || !std::path::Path::new(path).is_absolute()
    {
        return None;
    }
    resolve(std::path::Path::new(path)).ok()
}

/// Resolve a future destination without following a dangling symlink or normalizing missing `..`.
fn resolve_new(path: &std::path::Path) -> Result<std::path::PathBuf> {
    let mut at = path;
    let mut missing = Vec::new();
    loop {
        match one_spelling(at) {
            Ok(root) => return Ok(missing.iter().rev().fold(root, |root, name| root.join(name))),
            Err(error) if error.kind() == ErrorKind::NotFound && std::fs::symlink_metadata(at).is_err() => {
                let (Some(parent), Some(std::path::Component::Normal(name))) = (at.parent(), at.components().next_back()) else {
                    return Err(error);
                };
                missing.push(name);
                at = if parent.as_os_str().is_empty() { std::path::Path::new(".") } else { parent };
            }
            Err(error) => return Err(error),
        }
    }
}

/// Run `f` with file access confined to `scope` on this thread (`None`: unconfined).
pub fn scoped<T>(scope: Option<PathScope>, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<PathScope>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let prev = self.0.take();
            SCOPE.with(|s| *s.borrow_mut() = prev);
        }
    }
    // Sketch text reads the font files a design names, below this crate: it asks here first.
    install_checks();
    let _restore = Restore(SCOPE.with(|s| s.replace(scope)));
    f()
}

/// The scope active on this thread.
pub fn current_scope() -> Option<PathScope> {
    SCOPE.with(|s| s.borrow().clone())
}

/// Thread-local file access rules (`PathScope` and one-action allowed network hosts) captured
/// from a calling thread so helper threads running parallel reads enforce the exact same rules.
#[derive(Clone, Default)]
pub struct ThreadContext {
    scope: Option<PathScope>,
    once_hosts: Vec<String>,
    /// The calling thread's count of refused paths ([`refused_paths`]).
    refusals: Arc<AtomicUsize>,
}

impl ThreadContext {
    /// Capture this thread's active scope and one-action allowed network hosts.
    pub fn current() -> Self {
        Self { scope: current_scope(), once_hosts: ONCE_HOSTS.with(|h| h.borrow().clone()), refusals: refusal_count() }
    }

    /// Run `f` under this captured context on the current thread.
    pub fn run<T>(&self, f: impl FnOnce() -> T) -> T {
        counting_into(&self.refusals, || {
            scoped(self.scope.clone(), || if self.once_hosts.is_empty() { f() } else { allowing_hosts(&self.once_hosts, f) })
        })
    }
}

/// Refuse `path` if a scope is active and it lies outside. Code that reaches the disk without
/// going through this module calls it first. In the browser files are the host's, never the
/// disk, so there is nothing to confine.
// ponytail: checked then opened, so a local process racing a symlink swap in an allowed folder
// could still redirect one call; opening by handle (openat/O_NOFOLLOW) would close that.
pub fn check(path: &str) -> Result<()> {
    if cfg!(target_arch = "wasm32") {
        return Ok(());
    }
    SCOPE.with(|s| s.borrow().as_ref().map_or(Ok(()), |scope| scope.check(path)))
}

/// Read `path` although an agent's scope would refuse it, when it is a file of one of the
/// `libraries` (folders the machine itself names, such as KiCad's 3D model library) whose
/// extension is one of `extensions`. `None` when it is not: the caller keeps the scope's refusal.
///
/// The path is resolved first, so `..` and links that lead out of a library are not in it; a
/// network, device or Windows-refused path never is; and only a file with one of the named
/// extensions is read, so a library folder that is too wide (a variable set to `/`) still opens
/// nothing but model files. The scope is lifted for this one read only.
pub fn read_in_library(path: &str, libraries: &[std::path::PathBuf], extensions: &[&str], max: usize) -> Option<Result<Vec<u8>>> {
    if cfg!(target_arch = "wasm32")
        || SCOPE.with(|s| s.borrow().as_ref().is_some_and(PathScope::is_strict))
        || remote(path).is_some()
        || (cfg!(windows) && windows_refusal(path).is_some())
    {
        return None;
    }
    let resolved = resolve(std::path::Path::new(path)).ok()?;
    // Judged on the resolved path: a link named like a model that leads to another kind of file,
    // or to a network or device location, is not served.
    if cfg!(windows) && !local_drive_path(&resolved) {
        return None;
    }
    let extension = resolved.extension().and_then(|e| e.to_str())?;
    if !extensions.iter().any(|x| x.eq_ignore_ascii_case(extension)) {
        return None;
    }
    if !libraries.iter().filter_map(|l| canonical(l)).any(|l| resolved.starts_with(&l)) {
        return None;
    }
    Some(scoped(None, || read(&resolved.to_string_lossy(), max)))
}

/// Authorize a destination before creating its missing parents. This grants no additional roots.
/// A read-only folder of the scope refuses it ([`PathScope::check_new`]).
pub fn check_new(path: &str) -> Result<()> {
    if cfg!(target_arch = "wasm32") {
        return Ok(());
    }
    SCOPE.with(|s| s.borrow().as_ref().map_or(Ok(()), |scope| scope.check_new(path)))
}

/// [`check_new`] for a path that is only resolved or read, never written ([`PathScope::check_new_read`]).
pub fn check_new_read(path: &str) -> Result<()> {
    if cfg!(target_arch = "wasm32") {
        return Ok(());
    }
    SCOPE.with(|s| s.borrow().as_ref().map_or(Ok(()), |scope| scope.check_new_read(path)))
}

/// What went wrong with `path`, as the error `e` of a file access says it, without the path in front. A refusal
/// of the agent's folders ([`check`] and the reads and writes that call it) already starts with the path; an I/O
/// error such as "No such file or directory" does not.
pub fn reason(path: &str, e: &impl std::fmt::Display) -> String {
    let text = e.to_string();
    match text.strip_prefix(path).and_then(|rest| rest.strip_prefix(": ")) {
        Some(rest) => rest.to_string(),
        None => text,
    }
}

/// `path`, then why its access failed, with the path said once: a caller that names the path in front of an
/// error that names it too would print it twice (`out/a.stl: out/a.stl: outside the folders ...`).
pub fn named(path: impl AsRef<str>, e: &impl std::fmt::Display) -> String {
    let path = path.as_ref();
    format!("{path}: {}", reason(path, e))
}

/// [`check`] for writing to, replacing or removing an existing path: a read-only folder of the
/// scope refuses it ([`PathScope::check_write`]).
pub fn check_write(path: &str) -> Result<()> {
    if cfg!(target_arch = "wasm32") {
        return Ok(());
    }
    SCOPE.with(|s| s.borrow().as_ref().map_or(Ok(()), |scope| scope.check_write(path)))
}

/// Refuse a write to `path` when the active scope may read it but not write it
/// ([`PathScope::check_not_read_only`]); any other path is left to the caller's checks. The
/// atomic writers ask this, so no writer can put a file in a folder granted for reading only.
pub fn check_not_read_only(path: &str) -> Result<()> {
    if cfg!(target_arch = "wasm32") {
        return Ok(());
    }
    SCOPE.with(|s| s.borrow().as_ref().map_or(Ok(()), |scope| scope.check_not_read_only(path)))
}

/// The start of a path that names a file in one of a plugin's granted folders by the grant's
/// name, `grant:<name>/<path inside it>`, so the plugin need not know where the folder is.
pub const GRANT_PREFIX: &str = "grant:";

/// `path` with its leading `grant:<name>` replaced by the folder granted as `<name>` in `grants`:
/// `grant:outbox/a/b.step` is `<outbox>/a/b.step`, and `grant:outbox` is the folder itself.
/// `None` when `path` doesn't start with `grant:`: it is an ordinary path, as before. Text only,
/// nothing on disk is asked; the caller's scope still judges the result (links, devices). Refused:
/// a name not in `grants`, and a rest that is not plain names (`..`, `.`, a root or a drive).
pub fn grant_path(path: &str, grants: &[(&str, &std::path::Path)]) -> Option<Result<String>> {
    let rest = path.strip_prefix(GRANT_PREFIX)?;
    let (name, inner) = rest.split_once(['/', '\\']).unwrap_or((rest, ""));
    let refused = |why: String| Error::new(ErrorKind::PermissionDenied, format!("{path}: {why}"));
    let Some((_, folder)) = grants.iter().find(|(granted, _)| *granted == name) else {
        let names: Vec<&str> = grants.iter().map(|(granted, _)| *granted).collect();
        return Some(Err(refused(format!(
            "`{name}` is not a folder this command may use (it may use: {}); any command but an input reader such as `file.insert_step` needs a folder granted for reading and writing",
            if names.is_empty() { "none".to_string() } else { names.join(", ") }
        ))));
    };
    let inner = std::path::Path::new(inner);
    if inner.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
        return Some(Err(refused(format!(
            "the path after `grant:{name}` must stay inside that folder: plain names only, no `..`, `.`, root or drive"
        ))));
    }
    Some(Ok(if inner.as_os_str().is_empty() { folder.to_path_buf() } else { folder.join(inner) }.to_string_lossy().into_owned()))
}

/// A file's text, at most `max` bytes.
pub fn read_to_string(path: &str, max: usize) -> Result<String> {
    String::from_utf8(read(path, max)?).map_err(|e| Error::new(ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    /// What a write that fails part-way leaves behind: a process may write only 2 KiB of a file
    /// (`ulimit -f`, as a full disk would cut it off), so writing 1 MiB fails after the first
    /// 2 KiB. The file that was there stays whole and no temporary file is left (an export that
    /// wrote in place left the first 2 KiB of the new file, the user's old copy gone).
    #[cfg(unix)]
    #[test]
    fn a_write_that_fails_part_way_leaves_the_file_that_was_there() {
        const OLD: &[u8] = b"the user's only copy, written by an earlier export";
        if let Ok(target) = std::env::var("SC_VFS_PART_WAY_TARGET") {
            // The child: limited to 2 KiB per file, so this write must fail, and say so.
            let error = super::write(&target, &vec![b'x'; 1 << 20]).expect_err("a 1 MiB file does not fit the limit");
            assert!(!error.to_string().is_empty());
            return;
        }
        let dir = std::env::temp_dir().join(format!("solidcraft-vfs-part-way-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("export.obj");
        std::fs::write(&target, OLD).unwrap();
        let exe = std::env::current_exe().unwrap();
        // SIGXFSZ is ignored so the write returns an error instead of ending the process.
        let status = std::process::Command::new("sh")
            .args(["-c", "trap '' XFSZ; ulimit -f 4; exec \"$0\" --exact vfs::tests::a_write_that_fails_part_way_leaves_the_file_that_was_there --test-threads=1"])
            .arg(&exe)
            .env("SC_VFS_PART_WAY_TARGET", &target)
            // The limit holds for the child's output too, were it a file.
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "the child's write did not fail cleanly: {status}");
        assert_eq!(std::fs::read(&target).unwrap(), OLD, "the failed write changed the file");
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["export.obj"], "a temporary file was left behind");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A file the user may write in a folder they may not add files to is written in place; one
    /// they may not write is refused and left as it was.
    #[cfg(unix)]
    #[test]
    fn a_writable_file_in_a_folder_that_takes_no_new_files_is_written_in_place() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path, m: u32| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        let dir = std::env::temp_dir().join(format!("solidcraft-vfs-shared-folder-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (open, closed) = (dir.join("mine.obj"), dir.join("theirs.obj"));
        std::fs::write(&open, b"old").unwrap();
        std::fs::write(&closed, b"old").unwrap();
        mode(&open, 0o644);
        mode(&closed, 0o444);
        mode(&dir, 0o555);
        let written = super::write(&open.to_string_lossy(), b"new content");
        let refused = super::write(&closed.to_string_lossy(), b"new content");
        mode(&dir, 0o755);
        written.unwrap();
        assert_eq!(std::fs::read(&open).unwrap(), b"new content");
        // The superuser writes a read-only file too.
        if let Err(e) = refused {
            assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied, "{e}");
            assert_eq!(std::fs::read(&closed).unwrap(), b"old");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// An agent's path in the temporary folder is named, a file outside it is not, and with no
    /// scope (the user's own saves) nothing is.
    #[test]
    fn agent_path_in_temp_dir_needs_a_scope_and_the_temporary_folder() {
        let dir = super::temp_dir().join(format!("solidcraft-vfs-agent-temp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let new_file = dir.join("new.sc").to_string_lossy().to_string();
        let outside = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
        assert_eq!(super::agent_path_in_temp_dir(&new_file), None, "no scope: not judged");
        super::scoped(Some(super::PathScope::new([dir.clone()])), || {
            assert!(super::agent_path_in_temp_dir(&new_file).is_some());
            assert_eq!(super::agent_path_in_temp_dir(outside), None);
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A write to an existing pipe goes into the pipe, where its reader is waiting: the atomic
    /// replace renamed a regular file over it, reported success and left the reader nothing.
    #[cfg(unix)]
    #[test]
    fn a_write_to_an_existing_pipe_reaches_its_reader() {
        use std::os::unix::fs::FileTypeExt;
        let dir = std::env::temp_dir().join(format!("solidcraft-vfs-pipe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pipe = dir.join("export.obj");
        assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
        let (sent, received) = std::sync::mpsc::channel();
        let reader_path = pipe.clone();
        std::thread::spawn(move || {
            let _ = sent.send(std::fs::read(reader_path).unwrap_or_default());
        });
        let wrote = super::write(&pipe.to_string_lossy(), b"exported");
        let still_a_pipe = std::fs::symlink_metadata(&pipe).unwrap().file_type().is_fifo();
        if still_a_pipe {
            assert!(wrote.is_ok(), "{wrote:?}");
            assert_eq!(received.recv_timeout(std::time::Duration::from_secs(10)).unwrap(), b"exported");
            std::fs::remove_dir_all(&dir).unwrap();
        } else {
            let _ = std::fs::remove_dir_all(&dir);
            panic!("the pipe was replaced by a regular file (write: {wrote:?})");
        }
    }

    /// A path refused on a worker thread an evaluation or a link read starts counts for the
    /// caller, so a plugin host sees it (#25682).
    #[test]
    fn a_path_refused_on_a_worker_counts_for_the_caller() {
        let dir = super::temp_dir().join(format!("solidcraft-vfs-refused-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let outside = super::temp_dir().join("solidcraft-vfs-refused-outside.txt").to_string_lossy().into_owned();
        super::scoped(Some(super::PathScope::new([dir.clone()])), || {
            let before = super::refused_paths();
            let carried = super::carry_to_worker();
            let context = super::ThreadContext::current();
            std::thread::scope(|threads| {
                threads.spawn(|| {
                    carried(&mut || assert!(super::check(&outside).is_err()));
                    assert_eq!(super::refused_paths(), 0, "the worker's own count is back once it is done");
                });
                threads.spawn(|| context.run(|| assert!(super::check(&outside).is_err())));
            });
            assert_eq!(super::refused_paths(), before + 2);
        });
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A font in an installed-font folder outside the agent's folders is read without counting as
    /// a refused path, so a plugin's run is not ended over a read that was allowed; a font
    /// outside both counts once (#25682).
    #[test]
    fn an_installed_font_outside_the_scope_is_not_a_refused_path() {
        let root = super::temp_dir().join(format!("solidcraft-vfs-font-count-{}", std::process::id()));
        let (scope, fonts, other) = (root.join("scope"), root.join("fonts"), root.join("other"));
        for dir in [&scope, &fonts, &other] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join("a.ttf"), b"font").unwrap();
        }
        let font = |dir: &std::path::Path| dir.join("a.ttf").to_string_lossy().into_owned();
        super::scoped(Some(super::PathScope::new([scope.clone()])), || {
            let before = super::refused_paths();
            assert!(super::check_font_path(&font(&fonts), vec![fonts.clone()]).is_ok());
            assert_eq!(super::refused_paths(), before, "an installed font is no refusal");
            assert!(super::check_font_path(&font(&other), vec![fonts.clone()]).is_err());
            assert_eq!(super::refused_paths(), before + 1, "a refused font counts once");
        });
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A new file's device or network path, and a write into a folder granted for reading only,
    /// count as refused paths like every other refusal of an agent's scope, so a plugin's run
    /// ends over them (#25682).
    #[test]
    fn a_refused_new_design_path_and_a_read_only_write_count_as_refused() {
        let dir = super::temp_dir().join(format!("solidcraft-vfs-write-count-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let inside = dir.join("new.txt").to_string_lossy().into_owned();
        let scope = super::PathScope::new([dir.clone()]).with_read_only(vec![dir.clone()]);
        super::scoped(Some(scope), || {
            let before = super::refused_paths();
            assert!(super::check_new_named_path(r"\\.\pipe\part.solidcraft").is_err());
            assert_eq!(super::refused_paths(), before + 1, "a device path");
            assert!(
                !super::may_compare_design_path(r"\\server\share\part.solidcraft", None) && !super::may_compare_design_path("/elsewhere/a", None)
            );
            assert_eq!(super::refused_paths(), before + 1, "a path only compared with another");
            assert!(super::check_not_read_only(&inside).is_err());
            assert_eq!(super::refused_paths(), before + 2, "a write into a read-only folder");
        });
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A design's link to a network location not allowed is never resolved to see whether it is
    /// an open design (Edit in Place asks that before the "network location" question), nor the
    /// file a file command moves or trashes (#27594).
    #[test]
    fn same_file_never_resolves_a_refused_network_path() {
        let dir = std::env::temp_dir().join(format!("solidcraft-vfs-same-file-net-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let open = dir.join("assembly.solidcraft").to_string_lossy().into_owned();
        let calls = super::file_calls();
        for link in [r"\\server\share\part.solidcraft", "//server/share/part.solidcraft", r"\\.\pipe\part.solidcraft"] {
            assert!(!super::same_file(&open, link), "{link}");
            assert!(!super::same_file(link, &open), "{link}");
        }
        assert_eq!(super::file_calls(), calls, "a refused path was resolved");
        // Two paths on the same server (a design opened from it) are still compared.
        assert!(super::same_file(r"\\files\share\a.solidcraft", r"\\files\share\a.solidcraft"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn same_file_uses_the_filesystem_without_folding_case() {
        let dir = std::env::temp_dir().join(format!("solidcraft-vfs-same-file-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("other")).unwrap();
        let path = dir.join("design.solidcraft");
        std::fs::write(&path, b"identity test").unwrap();
        let text = |p: &std::path::Path| p.to_string_lossy().into_owned();
        assert!(super::same_file(&text(&path), &text(&dir.join("other/../design.solidcraft"))));
        assert!(!super::same_file(&text(&path), &text(&dir.join("other/design.solidcraft"))));
        #[cfg(windows)]
        assert!(super::same_file(&text(&path), &text(&dir.join("DESIGN.solidcraft"))));
        #[cfg(unix)]
        {
            let link = dir.join("alias.solidcraft");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(super::same_file(&text(&path), &text(&link)));
            std::fs::write(dir.join("DESIGN.solidcraft"), b"distinct").unwrap();
            if std::fs::read(&path).unwrap() != b"distinct" {
                assert!(!super::same_file(&text(&path), &text(&dir.join("DESIGN.solidcraft"))));
            }
        }
        std::fs::remove_file(&path).unwrap();
        assert!(super::same_file(&text(&path), &text(&dir.join("./design.solidcraft"))));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn files_round_trip() {
        let dir = std::env::temp_dir().join(format!("solidcraft-vfs-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("a.txt").to_string_lossy().to_string();
        assert!(!super::exists(&p));
        assert!(!super::is_file(&p));
        assert!(!super::is_file(&dir.to_string_lossy()));
        assert!(super::read(&p, 16).is_err());
        super::write(&p, b"hello").unwrap();
        assert!(super::exists(&p));
        assert!(super::is_file(&p));
        assert_eq!(super::len(&p).unwrap(), 5);
        assert_eq!(super::read_to_string(&p, 16).unwrap(), "hello");
        // The cap is the caller's, not the file's.
        let error = super::read_design_path(&p, None, 4).unwrap_err();
        assert_eq!(error.get_ref().unwrap().downcast_ref::<super::FileTooLarge>().unwrap().0, 5);
        assert_eq!(super::read(&p, 5).unwrap(), b"hello");
        super::remove(&p).unwrap();
        assert!(!super::exists(&p));
        assert!(!super::is_file(&p));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `metadata().len()` is 0 for a character device and for a FIFO, so a cap checked against
    /// it passes and the read then runs to an end that never comes. Refuse what is not a
    /// regular file, and do it before opening: opening a FIFO blocks until a writer appears.
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    #[test]
    fn special_files_are_refused_without_blocking() {
        let e = super::read("/dev/zero", 1024).unwrap_err();
        assert!(e.to_string().contains("not a regular file"), "{e}");
        assert!(super::read_to_string("/dev/zero", 1024).is_err());

        let dir = std::env::temp_dir().join(format!("solidcraft-vfs-fifo-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let fifo = dir.join("p");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status().map(|s| s.success()).unwrap_or(false);
        if made {
            let path = fifo.to_string_lossy().to_string();
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(super::read(&path, 1024).is_err());
            });
            let refused = rx.recv_timeout(std::time::Duration::from_secs(5));
            assert_eq!(refused, Ok(true), "reading a FIFO must be refused, not block");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A refusal of the scope starts with the path, an I/O error does not: a caller that names the
    /// path in front of either prints it once.
    #[test]
    fn a_path_is_named_once_in_front_of_why_its_access_failed() {
        let path = "/work/out/a.stl";
        let refusal = super::scoped(Some(super::PathScope::new([])), || super::check(path).unwrap_err());
        assert!(refusal.to_string().starts_with("/work/out/a.stl: outside the folders"), "{refusal}");
        assert_eq!(super::named(path, &refusal), refusal.to_string());
        assert!(super::reason(path, &refusal).starts_with("outside the folders"), "{refusal}");
        let missing = std::io::Error::new(std::io::ErrorKind::NotFound, "No such file or directory (os error 2)");
        assert_eq!(super::named(path, &missing), "/work/out/a.stl: No such file or directory (os error 2)");
        assert_eq!(super::reason(path, &missing), "No such file or directory (os error 2)");
        // Another file's name in front is kept: only this path's own prefix is dropped.
        let other = std::io::Error::other("/work/out/b.stl: refused");
        assert_eq!(super::named(path, &other), "/work/out/a.stl: /work/out/b.stl: refused");
    }

    /// An agent's scope (#205): inside its folders files work as before; outside, through `..`
    /// or through a symlink that leads out, every call is refused with a clear error and the
    /// disk is left alone. Without a scope nothing is confined.
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    #[test]
    fn a_scope_confines_every_call_to_its_folders() {
        use super::{PathScope, scoped};
        let base = std::env::temp_dir().join(format!("solidcraft-vfs-scope-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (root, out) = (base.join("root"), base.join("out"));
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("secret.txt"), "secret").unwrap();
        std::os::unix::fs::symlink(&out, root.join("link")).unwrap();
        std::os::unix::fs::symlink(out.join("missing.txt"), root.join("dangling")).unwrap();
        let s = |p: std::path::PathBuf| p.to_string_lossy().to_string();
        let scope = PathScope::new([root.clone()]);
        scoped(Some(scope.clone()), || {
            let inside = s(root.join("sub/a.txt"));
            super::write(&inside, b"ok").unwrap();
            assert_eq!(super::read(&inside, 16).unwrap(), b"ok");
            assert_eq!(super::len(&inside).unwrap(), 2);
            assert!(super::exists(&inside));
            super::remove(&inside).unwrap();
            for escape in [out.join("secret.txt"), root.join("../out/secret.txt"), root.join("link/secret.txt"), root.join("dangling")] {
                let p = s(escape);
                let e = super::read(&p, 16).unwrap_err();
                assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied, "{p}: {e}");
                assert!(e.to_string().contains("outside the folders this agent may use"), "{e}");
                assert!(super::write(&p, b"x").is_err() && super::remove(&p).is_err() && super::len(&p).is_err() && !super::exists(&p), "{p}");
            }
            assert!(super::write(&s(out.join("new.txt")), b"x").is_err());
            let e = super::check(&s(root.join("dangling/x.txt"))).unwrap_err();
            assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied, "{e}");
            assert!(super::check(&s(root.join("sub/../sub/b.txt"))).is_ok(), "`..` that stays inside is fine");
        });
        assert_eq!(std::fs::read_to_string(out.join("secret.txt")).unwrap(), "secret");
        assert!(!out.join("new.txt").exists() && !out.join("missing.txt").exists());
        // The scope ends with the call; an empty one refuses everything.
        assert!(super::current_scope().is_none());
        assert_eq!(super::read(&s(out.join("secret.txt")), 16).unwrap(), b"secret");
        assert!(PathScope::new([base.join("nonexistent")]).check(&s(root.join("sub/a.txt"))).is_err());
        // #16662: a folder that doesn't exist is reported, not dropped silently; the valid ones stay.
        let missing = base.join("nonexistent");
        let (scope, rejected) = PathScope::new_reporting([missing.clone(), root.clone()]);
        assert_eq!(rejected.len(), 1);
        assert_eq!((&rejected[0].path, rejected[0].reason.as_str()), (&missing, "it doesn't exist"));
        assert_eq!(scope.roots().len(), 1);
        assert!(scope.check(&s(root.join("sub/a.txt"))).is_ok());
        let err = scope.check(&s(missing.join("x.txt"))).unwrap_err().to_string();
        assert!(err.contains("--allow-path") && err.contains("doesn't exist") && err.contains("nonexistent"), "{err}");
        // #34299: the in-app Assistant's scope also names the Preferences setting, and reaches the same folders.
        let assistant = scope.clone().for_assistant();
        assert!(assistant.check(&s(root.join("sub/a.txt"))).is_ok());
        let err = assistant.check(&s(missing.join("x.txt"))).unwrap_err().to_string();
        assert!(err.contains("Preferences > Assistant > Allowed folders") && err.contains("--allow-path") && err.contains("doesn't exist"), "{err}");
        let err = assistant.check(&s(out.join("secret.txt"))).unwrap_err().to_string();
        assert!(err.contains("Preferences > Assistant > Allowed folders") && err.contains("--allow-path DIR"), "{err}");
        assert!(!scope.check(&s(out.join("secret.txt"))).unwrap_err().to_string().contains("Preferences"));
        // A relative rejected folder is also named for an absolute request under it.
        let cwd = std::env::current_dir().unwrap();
        let rel = PathScope::new_reporting([std::path::PathBuf::from("no-such-exports-16662")]).0;
        let err = rel.check(&s(cwd.join("no-such-exports-16662/x.sc"))).unwrap_err().to_string();
        assert!(err.contains("no-such-exports-16662 was named") && err.contains("doesn't exist"), "{err}");
        // All given folders invalid: strict fails with every reason; none given is fine.
        assert_eq!(PathScope::new_strict([missing.clone()]).unwrap_err().len(), 1);
        assert!(PathScope::new_strict([missing.clone(), root.clone()]).is_ok());
        assert!(PathScope::new_strict([]).is_ok());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A library folder the machine names (KiCad's 3D models) is readable for the files of the
    /// extensions asked for, through a scope that holds nothing of it; links and `..` that leave
    /// the library, other extensions, other folders and a scope-free call are not served.
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    #[test]
    fn a_library_file_is_read_through_a_scope_that_does_not_hold_it() {
        use super::{PathScope, read_in_library, scoped};
        let base = std::env::temp_dir().join(format!("solidcraft-vfs-library-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (root, library, out) = (base.join("root"), base.join("library"), base.join("out"));
        for dir in [&root, &library, &out] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(library.join("a.wrl"), "model").unwrap();
        std::fs::write(library.join("a.txt"), "text").unwrap();
        std::fs::write(out.join("b.wrl"), "elsewhere").unwrap();
        std::os::unix::fs::symlink(out.join("b.wrl"), library.join("link.wrl")).unwrap();
        std::os::unix::fs::symlink(library.join("a.txt"), library.join("text.wrl")).unwrap();
        let s = |p: std::path::PathBuf| p.to_string_lossy().to_string();
        let libraries = [library.clone()];
        let read = |p: &str| read_in_library(p, &libraries, &["wrl", "STEP"], 64);
        scoped(Some(PathScope::new([root.clone()])), || {
            let a = s(library.join("a.wrl"));
            assert!(super::read(&a, 64).is_err(), "the scope refuses it on its own");
            assert_eq!(read(&a).unwrap().unwrap(), b"model");
            // The scope is back after the read.
            assert!(super::read(&a, 64).is_err());
            for refused in
                [library.join("a.txt"), out.join("b.wrl"), library.join("link.wrl"), library.join("text.wrl"), library.join("../out/b.wrl")]
            {
                assert!(read(&s(refused.clone())).is_none(), "{}", refused.display());
            }
            assert!(read_in_library(&s(library.join("a.wrl")), &[], &["wrl"], 64).is_none(), "no library, nothing served");
            // A file of the library that is too big for the cap is the caller's error, not a refusal.
            assert!(read_in_library(&a, &libraries, &["wrl"], 2).unwrap().is_err());
        });
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Review of #205: a root is a folder, not a string prefix (`a` doesn't admit `ab`); a new
    /// file needs an existing folder, and one whose folder is a symlink that leads out is refused.
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    #[test]
    fn roots_are_folders_and_new_files_resolve_through_their_folder() {
        use super::PathScope;
        let base = std::env::temp_dir().join(format!("solidcraft-vfs-prefix-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (a, ab, out) = (base.join("a"), base.join("ab"), base.join("out"));
        for d in [&a, &ab, &out] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::os::unix::fs::symlink(&out, a.join("link")).unwrap();
        let scope = PathScope::new([a.clone()]);
        let s = |p: std::path::PathBuf| p.to_string_lossy().to_string();
        assert!(scope.check(&s(a.join("new.txt"))).is_ok());
        for refused in [ab.join("x.txt"), a.join("link/new.txt"), base.join("missing/x.txt")] {
            let e = scope.check(&s(refused.clone())).unwrap_err();
            assert!(e.to_string().contains("outside the folders this agent may use"), "{}: {e}", refused.display());
        }
        // A folder that is missing inside an allowed one is reported as missing (#1077), not as
        // out of scope: widening `--allow-path` would not help. Nothing is created.
        for missing in [a.join("missing/x.txt"), a.join("missing/deeper/x.txt")] {
            let e = scope.check(&s(missing.clone())).unwrap_err();
            assert_eq!(e.kind(), std::io::ErrorKind::NotFound, "{}: {e}", missing.display());
            assert!(e.to_string().contains("its folder does not exist") && !e.to_string().contains("--allow-path"), "{e}");
        }
        super::scoped(Some(scope), || assert!(super::write(&s(a.join("link/new.txt")), b"x").is_err()));
        assert!(!out.join("new.txt").exists() && !a.join("missing").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Windows rules, judged from the text alone, on every platform (#205 review).
    #[test]
    fn windows_paths_that_are_not_plain_local_files_are_refused() {
        use super::windows_refusal as w;
        for ok in [
            r"C:\work\part.step",
            "C:/work/part.step",
            r"\\?\C:\work\part.step",
            r"work\part.step",
            "part.step",
            r"\work\a.b.step",
            r"C:\com10\x.txt",
            r"C:\console.txt",
            r"\\?\c:\work\part.step",
            r"C:\work\draft~v2.step",
            // `.` and `..` in an ordinary path, and names that only start or end with dots.
            r"C:\work\..\part.step",
            "C:/work/./sub/../part.step",
            r"..\work\part.step",
            r"\\?\C:\work\..part\.a\b..step",
            "//?/C:/work/part.step",
        ] {
            assert_eq!(w(ok), None, "{ok}");
        }
        for bad in [
            r"\\server\share\x.step",
            "//server/share/x.step",
            r"\\?\UNC\server\share\x.step",
            r"\??\UNC\server\share\x.step",
            r"\??\C:\x.step",
            "/??/UNC/server/share/x.step",
            r"\\.\COM1",
            r"\\?\Volume{0}\x",
            r"\\?\GLOBALROOT\Device\x",
            "C:foo.step",
            r"C:\work\a.step:stream",
            r"C:\work\NUL",
            r"C:\work\nul.txt",
            r"C:\work\COM1.step",
            r"C:\work\lpt9",
            r"C:\work\Con .txt",
            r"C:\work\COM¹",
            r"C:\work\CONOUT$",
            r"work\AUX\x.step",
            // Every spelling of the NT, device and UNC prefixes.
            r"\\?\unc\server\share\x.step",
            "//?/UNC/server/share/x.step",
            r"/\?\UNC\server\share\x.step",
            r"\??/UNC/server/share/x.step",
            r"\\.\C:\x.step",
            "//./pipe/x",
            r"\\?\C:",
            r"\\server",
            // Device names with any extension, in any case.
            r"C:\work\aux.tar.gz",
            r"C:\work\Prn.",
            r"C:\work\lPt1.step",
            r"C:\work\conin$.txt",
            // Alternate data streams, and short (8.3) names.
            r"C:\work\a.step::$DATA",
            r"C:\Users\me\SSH~1\id_ed25519",
            r"C:\PROGRA~1\x.step",
            // `.` and `..` after `\\?\`, in every mix of slashes.
            r"\\?\C:\work\..\x.step",
            r"\\?\C:\work\.\x.step",
            r"\\?\C:\..",
            r"\\?\C:/work/../x.step",
            "//?/C:/work/../x.step",
            "//?/C:/work/./x.step",
            "//?/C:/../x.step",
            r"\\?/C:\work/..\x.step",
            r"/\?/C:/work\../x.step",
            "//?/C:/work/.. /x.step",
            "//?/C:/work/.../x.step",
        ] {
            assert!(w(bad).is_some(), "{bad}");
        }
    }

    /// The same, through a scope on Windows itself: refused before any filesystem call.
    #[cfg(windows)]
    #[test]
    fn windows_unc_verbatim_drive_relative_and_device_paths_are_refused() {
        let root = super::temp_dir().join(format!("solidcraft-vfs-win-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let scope = super::PathScope::new([root.clone()]);
        let inside = |f: &str| root.join(f).to_string_lossy().to_string();
        assert!(scope.check(&inside("ok.step")).is_ok());
        // `..` is allowed in an ordinary path and refused in a verbatim one.
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("ok.step"), "x").unwrap();
        assert!(scope.check(&inside(r"sub\..\ok.step")).is_ok());
        let verbatim = |f: &str| format!("//?/{}", inside(f).replace('\\', "/"));
        assert!(scope.check(&verbatim("ok.step")).is_ok());
        assert!(scope.check(&verbatim("sub/../ok.step")).is_err());
        for bad in [
            r"\\server\share\x.step".to_string(),
            r"\\?\UNC\server\share\x.step".to_string(),
            r"\??\UNC\server\share\x.step".to_string(),
            r"\\.\COM1".to_string(),
            "C:foo.step".to_string(),
            inside("NUL"),
            inside("COM1.txt"),
            inside("con"),
            inside("a.step:stream"),
        ] {
            let e = scope.check(&bad).unwrap_err();
            assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied, "{bad}: {e}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #28204: a folder on a network share that the user named lets paths on that share through to
    /// the check of the folder, in any spelling of the server's and share's case. Any other share is
    /// refused from the text, so nothing connects to it. Text only, so tested on every system.
    #[test]
    fn a_share_is_reached_only_through_a_folder_on_it() {
        let scope = super::PathScope { roots: vec![r"\\?\UNC\nas\cad\jobs".into(), r"\\?\C:\work".into()], ..Default::default() };
        for on_it in [r"\\nas\cad\jobs\x.sc", r"\\NAS\Cad\jobs\deep\x.sc", "//nas/cad/jobs/x.sc", r"\\?\UNC\nas\cad\jobs\x.sc", r"C:\work\x.sc"] {
            assert_eq!(scope.text_refusal(on_it), None, "{on_it}");
        }
        for elsewhere in [
            r"\\nas\private\x.sc",
            r"\\nas.evil.example\cad\jobs\x.sc",
            r"\\evil.example\cad\jobs\x.sc",
            r"\\nas@80\cad\jobs\x.sc",
            r"\\nas \cad\jobs\x.sc",
            r"\\nas\..\cad\jobs\x.sc",
            r"\\nas\\cad\jobs\x.sc",
            r"\\nas",
            r"\\.\UNC\nas\cad\jobs\x.sc",
            r"\??\UNC\nas\cad\jobs\x.sc",
            r"\\nas\cad\jobs\NUL",
            r"\\nas\cad\jobs\x.sc:stream",
            r"\\nas\cad\JOBS~1\x.sc",
            r"\\?\UNC\nas\cad\jobs\..\x.sc",
            "//?/UNC/nas/cad/jobs/./x.sc",
        ] {
            assert!(scope.text_refusal(elsewhere).is_some(), "{elsewhere}");
        }
        // Without a folder on a share, no share at all.
        let local = super::PathScope { roots: vec![r"\\?\C:\work".into()], ..Default::default() };
        assert!(local.text_refusal(r"\\nas\cad\jobs\x.sc").is_some());
        // A folder of a design joins on its own and opens no share.
        let design = super::PathScope { design_roots: vec![r"\\?\UNC\nas\cad\jobs".into()], ..Default::default() };
        assert!(design.text_refusal(r"\\nas\cad\jobs\x.sc").is_some());
        // Letters outside ASCII are folded as the spelling of a resolved share folds them.
        let accents = super::PathScope { roots: vec![super::one_share_spelling(r"\\nas\CADÉ\jobs".into())], ..Default::default() };
        assert_eq!(accents.text_refusal(r"\\NAS\CADÉ\jobs\x.sc"), None);
        assert!(accents.text_refusal(r"\\nas\CADE\jobs\x.sc").is_some());
        // Names that only a looser rule for letters makes one are two shares: a dotted capital I and
        // an i with a dot put over it, the Kelvin sign and a k.
        for (named, other) in [("\u{130}", "i\u{307}"), ("\u{212a}", "k"), ("i\u{307}", "\u{130}"), ("K", "\u{212a}")] {
            let scope = super::PathScope { roots: vec![super::one_share_spelling(format!(r"\\nas\{named}\jobs").into())], ..Default::default() };
            assert_eq!(scope.text_refusal(&format!(r"\\nas\{named}\jobs\x.sc")), None, "{named:?}");
            assert!(scope.text_refusal(&format!(r"\\nas\{other}\jobs\x.sc")).is_some(), "{named:?} opened {other:?}");
        }
    }

    /// The program's own folders (recovery, scratch) are out of reach on a share: nobody named one
    /// there, and a folder the user names beside them on that share does not bring them back. A folder
    /// that is named and the program's own at once is named. Windows only: elsewhere there are no shares.
    #[cfg(windows)]
    #[test]
    fn the_programs_own_folder_opens_no_share() {
        let on = |root: &str| super::PathScope { roots: vec![root.into()], ..Default::default() };
        let (own, file) = (r"\\?\UNC\nas\home\recovery", r"\\nas\home\recovery\a.sc");
        let reached = |scope: &super::PathScope| scope.text_refusal(file).is_none() && scope.contains(&std::path::Path::new(own).join("a.sc"));
        let agent = on(own).and_named(on(r"\\?\C:\work"));
        assert!(!reached(&agent) && agent.text_refusal(r"C:\work\a.sc").is_none());
        let beside = on(own).and_named(on(r"\\?\UNC\nas\home\jobs"));
        assert!(!reached(&beside), "{beside:?}");
        assert!(beside.text_refusal(r"\\nas\home\jobs\a.sc").is_none() && beside.contains(std::path::Path::new(r"\\?\UNC\nas\home\jobs\a.sc")));
        assert!(reached(&on(own).and_named(on(own))));
        assert!(!reached(&agent.intersect(&on(own))) && reached(&on(own).intersect(&on(own))));
        // On a local drive it is the agent's as before.
        let local = on(r"\\?\C:\recovery").and_named(on(r"\\?\UNC\nas\home\jobs"));
        assert!(local.contains(std::path::Path::new(r"\\?\C:\recovery\a.sc")));
    }

    /// A folder that was resolved when it was named, and leads to another network folder now, is not
    /// taken for the one that was named. One on a local drive is followed as before.
    #[test]
    fn a_folder_that_moved_to_another_share_is_not_the_one_named() {
        let moved = |given: &str, now: &str| super::leads_elsewhere(given.as_ref(), now.as_ref());
        assert!(!moved(r"\\?\UNC\nas\cad\jobs", r"\\?\UNC\nas\cad\jobs"));
        assert!(!moved(r"\\NAS\CAD\jobs", r"\\?\UNC\nas\cad\jobs"), "another spelling of it");
        assert!(moved(r"\\?\UNC\nas\cad\jobs", r"\\?\UNC\nas\cad\private"));
        assert!(moved(r"\\?\UNC\nas\cad\jobs", r"\\?\UNC\other\cad\jobs"));
        assert!(moved(r"\\?\C:\work", r"\\?\UNC\nas\cad\jobs"));
        assert!(!moved(r"\\?\C:\work", r"\\?\C:\moved"));
        // Given as typed, not resolved: a mapped drive leads to its share, as it should.
        assert!(!moved(r"Z:\jobs", r"\\?\UNC\nas\cad\jobs"));
    }

    /// A folder is picked once and resolved with every request, so a link put in its place later must
    /// not open a share nobody named. A mapped drive (`Z:\` is the share) does what it says, unless a
    /// link on it leads to another share.
    #[test]
    fn a_link_on_a_drive_opens_no_share() {
        let links = |given: &str, root: &str, now: &str| super::links_to_a_share(given.as_ref(), Some(root.as_ref()), now.as_ref());
        assert!(links(r"C:\approved", r"\\?\C:\", r"\\?\UNC\nas\private"));
        assert!(!links(r"C:\approved", r"\\?\C:\", r"\\?\D:\approved"));
        assert!(!links(r"Z:\jobs", r"\\?\UNC\NAS\cad\", r"\\?\UNC\nas\cad\jobs"));
        assert!(links(r"Z:\jobs", r"\\?\UNC\nas\cad\", r"\\?\UNC\other\cad\jobs"));
        assert!(!links(r"\\nas\cad\jobs", r"\\?\UNC\nas\cad\", r"\\?\UNC\nas\cad\jobs"), "named by its share");
        assert!(!links(r"\\NAS\Cad\jobs", r"\\?\UNC\nas\cad\", r"\\?\UNC\nas\cad\moved"), "moved on the share it names");
        assert!(links(r"\\nas\cad\jobs", r"\\?\UNC\nas\cad\", r"\\?\UNC\other\private\jobs"), "a link on the share to another one");
        assert!(links(r"\\nas\cad\jobs", r"\\?\UNC\nas\cad\", r"\\?\UNC\nas\private\jobs"), "another share of the server");
        assert!(links(r"\\nas\cad\jobs", r"\\?\UNC\nas\cad\", r"\\?\C:\jobs"), "a link on the share to a local drive");
        assert!(super::links_to_a_share(r"C:\approved".as_ref(), None, r"\\?\UNC\nas\private".as_ref()), "a drive that is gone");
    }

    /// Only Windows has shares in its paths: elsewhere a folder whose name starts with a backslash
    /// keeps it, and what lies in it is reached.
    #[cfg(unix)]
    #[test]
    fn a_unix_folder_named_with_a_backslash_is_left_alone() {
        let folder: std::path::PathBuf = "/\\nas/cad/jobs".into();
        assert_eq!(super::system_spelling(folder.clone()), folder);
    }

    /// A plugin's granted folder keeps hidden names out, so where it meets the caller's scope it is
    /// kept as a design folder is. The user named the share in both, so it stays open, also when
    /// that scope is confined once more. Named in one of them only, it does not. Windows only, as a path's
    /// folders are told apart by the system's own rules.
    #[cfg(windows)]
    #[test]
    fn a_share_named_in_both_scopes_stays_open_where_they_meet() {
        let on = |root: &str| super::PathScope { roots: vec![root.into()], ..Default::default() };
        let (jobs, file) = (r"\\?\UNC\nas\cad\jobs", r"\\nas\cad\jobs\a.sc");
        let met = on(jobs).without_hidden().intersect(&on(r"\\?\UNC\nas\cad\"));
        assert!(met.roots().is_empty() && met.design_roots() == [std::path::PathBuf::from(jobs)], "{met:?}");
        for scope in [met.intersect(&on(jobs)), met] {
            assert_eq!(scope.text_refusal(file), None, "{scope:?}");
            assert!(scope.text_refusal(r"\\nas\private\a.sc").is_some());
            assert!(scope.contains(std::path::Path::new(r"\\?\UNC\nas\cad\jobs\a.sc")));
            assert!(!scope.contains(std::path::Path::new(r"\\?\UNC\nas\cad\jobs\.git\a.sc")));
        }
        let joined = super::PathScope { design_roots: vec![jobs.into()], ..Default::default() };
        for met in [on(jobs).without_hidden().intersect(&joined), joined.intersect(&on(jobs))] {
            assert!(!met.design_roots().is_empty() && met.text_refusal(file).is_some(), "{met:?}");
        }
    }

    /// #28204 on a real share, this computer's own: a folder named in the scope is read and written
    /// by its share name in any case, while its neighbour and the same file by the server's
    /// other name are refused. Skipped where the drive's share can't be reached.
    #[cfg(windows)]
    #[test]
    fn a_folder_named_on_a_network_share_is_read_and_written() {
        let base = super::temp_dir().join(format!("solidcraft-vfs-share-{}", std::process::id()));
        std::fs::create_dir_all(base.join("jobs")).unwrap();
        std::fs::create_dir_all(base.join("private")).unwrap();
        std::fs::write(base.join("jobs").join("a.sc"), "a").unwrap();
        std::fs::write(base.join("private").join("b.sc"), "b").unwrap();
        let text = base.to_string_lossy().to_string();
        let (drive, below) = (&text[..1], &text[3..]);
        let share = |server: &str, drive: &str, rest: &str| format!(r"\\{server}\{drive}$\{below}\{rest}");
        let jobs = share("localhost", drive, "jobs");
        if std::fs::read_dir(&jobs).is_err() {
            eprintln!("skipped: {jobs} can't be reached");
            let _ = std::fs::remove_dir_all(&base);
            return;
        }
        let scope = super::PathScope::new([jobs.clone().into()]);
        assert!(scope.rejected().is_empty(), "{:?}", scope.rejected());
        let other_case = share("LOCALHOST", &drive.to_lowercase(), "jobs");
        for path in [format!(r"{jobs}\a.sc"), format!(r"{other_case}\a.sc"), format!(r"{jobs}\new.sc")] {
            scope.check(&path).and_then(|()| scope.check_write(&path)).unwrap_or_else(|e| panic!("{path}: {e}"));
        }
        scope.check_new(&format!(r"{jobs}\new\deep.sc")).unwrap();
        super::scoped(Some(scope.clone()), || {
            super::write(&format!(r"{jobs}\new.sc"), b"new").unwrap();
            assert_eq!(super::read(&format!(r"{jobs}\new.sc"), 100).unwrap(), b"new");
        });
        let outside = [
            share("localhost", drive, r"private\b.sc"),
            format!(r"{jobs}\..\private\b.sc"),
            format!(r"\\127.0.0.1\{drive}$\{below}\jobs\a.sc"),
            base.join("private").join("b.sc").to_string_lossy().to_string(),
        ];
        for path in outside {
            assert_eq!(scope.check(&path).unwrap_err().kind(), std::io::ErrorKind::PermissionDenied, "{path}");
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A folder named for an agent or granted to a plugin that a link takes to a share it does not
    /// name opens nothing there: neither a local folder nor one named on another share. The links are
    /// real ones; skipped where this account may not make them or the drive's share can't be reached.
    #[cfg(windows)]
    #[test]
    fn a_folder_that_a_link_takes_to_a_share_opens_nothing_there() {
        let base = super::temp_dir().join(format!("solidcraft-vfs-links-{}", std::process::id()));
        std::fs::create_dir_all(base.join("private")).unwrap();
        std::fs::write(base.join("private").join("b.sc"), "b").unwrap();
        let text = base.to_string_lossy().to_string();
        let on = |server: &str, rest: &str| format!(r"\\{server}\{}$\{}\{rest}", &text[..1], &text[3..]);
        let private = on("localhost", "private");
        let link = base.join("approved");
        if std::fs::read_dir(&private).is_err() || std::os::windows::fs::symlink_dir(&private, &link).is_err() {
            eprintln!("skipped: no link to {private} can be made");
            let _ = std::fs::remove_dir_all(&base);
            return;
        }
        let file = format!(r"{private}\b.sc");
        // The local folder that became a link, and the same link named through the share under the
        // server's other name. Windows follows a link that lies on a share itself only where it is
        // set to; elsewhere that folder is not there at all, and is turned down for that.
        for given in [link.clone(), on("127.0.0.1", "approved").into()] {
            let scope = super::PathScope::of_agent([], [given.clone()]);
            assert!(scope.roots().is_empty(), "{given:?}: {scope:?}");
            let why = &scope.rejected().first().unwrap_or_else(|| panic!("{given:?}: nothing says why")).reason;
            let followed = std::fs::read_dir(&given).is_ok();
            assert!(followed || given != link, "{given:?} is a link to a folder that can be read");
            assert_eq!(why.contains("leads to a network folder"), followed, "{given:?}: {why}");
            assert!(scope.check(&file).is_err(), "{given:?}");
        }
        let named = super::PathScope::of_agent([], [private.into()]);
        named.check(&file).expect("the folder named by its share");
        let _ = std::fs::remove_dir(&link);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A plugin names a file in a granted folder by the grant's name, judged from the text alone.
    #[test]
    fn grant_paths_name_a_file_in_a_granted_folder() {
        use super::grant_path;
        let outbox = std::path::Path::new("granted").join("outbox");
        let grants = [("outbox", outbox.as_path()), ("c", std::path::Path::new("elsewhere"))];
        let resolved = |p: &str| grant_path(p, &grants).expect("a grant path").expect("resolves");
        assert_eq!(resolved("grant:outbox/part.sc"), outbox.join("part.sc").to_string_lossy());
        assert_eq!(resolved("grant:outbox/sub/part.step"), outbox.join("sub/part.step").to_string_lossy());
        assert_eq!(resolved(r"grant:outbox\part.sc"), outbox.join("part.sc").to_string_lossy());
        assert_eq!(resolved("grant:outbox"), outbox.to_string_lossy());
        assert_eq!(resolved("grant:c/x.sc"), std::path::Path::new("elsewhere").join("x.sc").to_string_lossy(), "a one-letter grant is no drive");
        for refused in [
            "grant:outbox/../x.sc",
            "grant:outbox/sub/../../x.sc",
            "grant:outbox/./x.sc",
            "grant:outbox//etc/passwd",
            "grant:other/x.sc",
            "grant:/x.sc",
            "grant:Outbox/x.sc",
        ] {
            let e = grant_path(refused, &grants).expect("a grant path").unwrap_err();
            assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied, "{refused}: {e}");
            assert!(e.to_string().starts_with(refused), "{e}");
        }
        assert!(grant_path("grant:other/x.sc", &grants).unwrap().unwrap_err().to_string().contains("it may use: outbox, c"));
        assert!(grant_path("grant:outbox/x.sc", &[]).unwrap().unwrap_err().to_string().contains("it may use: none"));
        for ordinary in [
            r"C:\work\x.sc",
            "C:/work/x.sc",
            "C:x.sc",
            "c:/x.sc",
            r"\\server\share\x.sc",
            r"\\?\C:\x.sc",
            "/home/me/x.sc",
            "outbox/x.sc",
            "outbox:/x.sc",
            "{outbox}/x.sc",
            "file:///x.sc",
            "Grant:outbox/x.sc",
            "grants:outbox/x.sc",
            "",
        ] {
            assert!(grant_path(ordinary, &grants).is_none(), "{ordinary}");
        }
    }

    /// On Windows a drive, UNC, device or verbatim prefix after the grant's name would make `join`
    /// replace the granted folder, and `\` separates names as `/` does: all refused from the text.
    #[cfg(windows)]
    #[test]
    fn grant_paths_refuse_windows_prefixes_and_backslash_parents_after_the_name() {
        use super::grant_path;
        let grants = [("outbox", std::path::Path::new(r"C:\granted\outbox"))];
        for refused in [
            "grant:outbox/C:/x.sc",
            r"grant:outbox\C:\x.sc",
            "grant:outbox/C:x.sc",
            "grant:outbox/D:",
            r"grant:outbox/\\server\share\x.sc",
            "grant:outbox///server/share/x.sc",
            r"grant:outbox/\\?\C:\x.sc",
            r"grant:outbox/\\?\UNC\server\share\x.sc",
            r"grant:outbox/\\.\COM1",
            r"grant:outbox\..\x.sc",
            r"grant:outbox/sub\..\..\x.sc",
            r"grant:outbox\\x.sc",
        ] {
            let e = grant_path(refused, &grants).expect("a grant path").unwrap_err();
            assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied, "{refused}: {e}");
            assert!(e.to_string().contains("must stay inside that folder"), "{refused}: {e}");
        }
    }

    /// The short (8.3) spelling of an existing `path` as `cmd` gives it (`NAME~1.XYZ`), or `None`
    /// when it has no short name (the volume makes none).
    #[cfg(windows)]
    fn short_spelling(path: &std::path::Path) -> Option<std::path::PathBuf> {
        use std::os::windows::process::CommandExt;
        let out = std::process::Command::new("cmd").raw_arg(format!("/d /c for %I in (\"{}\") do @echo %~sI", path.display())).output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| s.split('\\').any(super::short_name)).map(Into::into)
    }

    /// The folders SolidCraft derives from the environment are spelled with long names: on Windows
    /// the temporary folder's path often has a short (8.3) name (the user folder's `NAME~1.XYZ`
    /// when its name is long), and the server's own folders in it were refused like an agent's
    /// short names. An agent's own short spelling of a folder it may use stays refused.
    #[cfg(windows)]
    #[test]
    fn derived_folders_are_spelled_with_long_names_and_short_names_from_agents_stay_refused() {
        use super::{PathScope, long_names, short_name, temp_dir};
        assert!(!temp_dir().iter().any(|n| short_name(&n.to_string_lossy())), "{}", temp_dir().display());
        let long = temp_dir().join(format!("solidcraft-vfs-long-names-{}", std::process::id()));
        std::fs::create_dir_all(&long).unwrap();
        let Some(short) = short_spelling(&long) else {
            eprintln!("skipped: {} has no short (8.3) name on this volume", long.display());
            let _ = std::fs::remove_dir_all(&long);
            return;
        };
        let expanded = long_names(&short);
        assert_eq!(std::fs::canonicalize(&expanded).unwrap(), std::fs::canonicalize(&long).unwrap());
        assert!(super::windows_refusal(&expanded.to_string_lossy()).is_none(), "{}", expanded.display());
        // What doesn't exist yet is kept as given; a path without a short name is left alone.
        assert_eq!(long_names(&short.join("new folder").join("part.step")), expanded.join("new folder").join("part.step"));
        assert_eq!(long_names(&long), long);
        // The folder through a scope: its long spelling is in reach, an agent's short one is not.
        let scope = PathScope::new([long.clone()]);
        assert!(scope.check(&expanded.join("part.step").to_string_lossy()).is_ok());
        let e = scope.check(&short.join("part.step").to_string_lossy()).unwrap_err();
        assert!(e.to_string().contains("short (8.3) names"), "{e}");
        let _ = std::fs::remove_dir_all(&long);
    }

    /// A folder an agent may use reaches files on this computer, also through links and junctions
    /// in it. A link to a network share is refused by where it says it leads, for a file that is
    /// there, a new one and a file's destination, however many links lead to it.
    #[cfg(windows)]
    #[test]
    fn links_in_an_allowed_folder_lead_to_local_files_and_not_to_a_share() {
        use super::{OTHER_SHARE, PathScope, destination, link_refusal, windows_refusal};
        use std::os::windows::{
            fs::{symlink_dir, symlink_file},
            process::CommandExt,
        };
        let temp = tempfile::tempdir().unwrap();
        let dir = std::fs::canonicalize(temp.path()).unwrap();
        // As a person writes it, without the `\\?\` in front.
        let dir = std::path::PathBuf::from(dir.to_string_lossy().trim_start_matches(r"\\?\"));
        std::fs::create_dir_all(dir.join(r"parts\deep")).unwrap();
        std::fs::write(dir.join(r"parts\a.step"), b"a").unwrap();
        // Junctions need no special rights.
        let junction =
            std::process::Command::new("cmd").raw_arg(format!("/d /c mklink /J \"{0}\\joined\" \"{0}\\parts\"", dir.display())).output().unwrap();
        assert!(junction.status.success(), "{junction:?}");
        let scope = PathScope::new([dir.clone()]);
        let text = |name: &str| dir.join(name).to_string_lossy().into_owned();
        let stays = |name: &str| {
            assert_eq!(link_refusal(&dir.join(name), windows_refusal), None, "{name}");
            scope.check(&text(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(destination(&text(name)).is_some(), "{name}");
        };
        stays(r"parts\a.step");
        stays(r"joined\a.step");
        scope.check_new(&text(r"joined\new.step")).unwrap();

        // Links need rights this account may lack (Windows without Developer Mode).
        if symlink_dir("parts", dir.join("near")).is_err() {
            eprintln!("skipped: this account may not make symbolic links");
            return;
        }
        symlink_dir(dir.join("parts"), dir.join("full")).unwrap();
        symlink_file(r"..\a.step", dir.join(r"parts\deep\up.step")).unwrap();
        for name in [r"near\a.step", r"full\a.step", r"near\deep\up.step", r"joined\deep\up.step"] {
            stays(name);
        }
        scope.check_new(&text(r"near\new.step")).unwrap();

        // No such share: a check that asked for it would find nothing and say something else.
        let share = r"\\localhost\solidcraft-test-no-such-share";
        symlink_dir(share, dir.join("far")).unwrap();
        symlink_file(format!(r"{share}\a.step"), dir.join("far.step")).unwrap();
        symlink_dir("far", dir.join("to-far")).unwrap();
        symlink_dir(r"\\?\UNC\localhost\solidcraft-test-no-such-share", dir.join("far-long")).unwrap();
        // Two links that lead to each other lead nowhere.
        symlink_dir("round-b", dir.join("round-a")).unwrap();
        symlink_dir("round-a", dir.join("round-b")).unwrap();
        for name in ["far", r"far\a.step", "far.step", r"to-far\a.step", r"far-long\a.step", r"joined\..\far\a.step", r"round-a\a.step"] {
            for judged in
                [scope.check(&text(name)), scope.check_new(&text(name)), scope.check(&format!(r"\\?\{}", text(name).replace(r"joined\..\", "")))]
            {
                let e = judged.unwrap_err();
                assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied, "{name}: {e}");
                assert!(e.to_string().contains(OTHER_SHARE), "{name}: {e}");
            }
            assert!(destination(&text(name)).is_none(), "{name}");
        }
        // Where the share is one the scope opens, a link to it is followed.
        let named = |place: &str| windows_refusal(place).filter(|_| !place.contains("no-such-share"));
        for name in ["far", r"far\a.step", "far.step", r"to-far\a.step", r"far-long\a.step"] {
            assert_eq!(link_refusal(&dir.join(name), named), None, "{name}");
        }
        assert_eq!(link_refusal(std::path::Path::new(&format!(r"{share}\a.step")), named), None);
        assert!(link_refusal(&dir.join(r"round-a\a.step"), named).is_some());
    }

    /// With no folder limit (the person's own window), a file a design names behind a link to a
    /// share follows the rule of the place the link leads to: that server is named, allowed once
    /// or by the design's own place, and local links stay files of this computer. A folder the
    /// person names, such as a library's, is theirs.
    #[cfg(windows)]
    #[test]
    fn a_design_path_behind_a_link_to_a_share_waits_for_that_server() {
        use super::{Remote, allowing_hosts, check_design_path, check_named_path, design_path_is_file, design_path_refusal, network_host, same_file};
        use std::os::windows::fs::{symlink_dir, symlink_file};
        let temp = tempfile::tempdir().unwrap();
        let dir = super::long_names(temp.path());
        std::fs::create_dir_all(dir.join("parts")).unwrap();
        std::fs::write(dir.join(r"parts\a.sc"), b"a").unwrap();
        // Links need rights this account may lack (Windows without Developer Mode).
        if symlink_dir("parts", dir.join("near")).is_err() {
            eprintln!("skipped: this account may not make symbolic links");
            return;
        }
        let share = r"\\files.invalid\cad";
        symlink_dir(share, dir.join("far")).unwrap();
        symlink_dir("far", dir.join("to-far")).unwrap();
        symlink_dir(r"\\?\UNC\files.invalid\cad", dir.join("far-long")).unwrap();
        symlink_file(format!(r"{share}\a.sc"), dir.join("far.sc")).unwrap();
        symlink_dir("round-b", dir.join("round-a")).unwrap();
        symlink_dir("round-a", dir.join("round-b")).unwrap();
        let text = |name: &str| dir.join(name).to_string_lossy().into_owned();
        let own = text("host.sc");
        for name in [r"parts\a.sc", r"near\a.sc", "missing.sc", r"missing\a.sc", r"round-a\a.sc"] {
            assert_eq!(network_host(&text(name)), None, "{name}");
            assert_eq!(design_path_refusal(&text(name), Some(&own)), None, "{name}");
        }
        assert_eq!(design_path_refusal(r"far\a.sc", None), None, "a relative path is judged where it is resolved");
        for name in [r"far\a.sc", r"to-far\a.sc", r"far-long\a.sc", "far.sc", r"near\..\far\a.sc"] {
            let path = text(name);
            assert_eq!(network_host(&path).as_deref(), Some("files.invalid"), "{name}");
            for design in [None, Some(own.as_str()), Some(r"\\other.invalid\cad\host.sc")] {
                assert_eq!(design_path_refusal(&path, design), Some(Remote::Network("files.invalid".into())), "{name}");
            }
            let e = check_design_path(&path, Some(&own)).unwrap_err();
            assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied, "{name}");
            assert!(e.to_string().starts_with(&path) && e.to_string().contains(r"\\files.invalid"), "{e}");
            assert_eq!(design_path_is_file(&path, Some(&own)), None, "{name}: unknown, not missing");
            assert!(!same_file(&path, &own), "{name}");
            // Allowed once, or the design is opened from that server, named or behind a link.
            allowing_hosts(&["FILES.invalid".to_string()], || assert_eq!(design_path_refusal(&path, None), None, "{name}"));
            for design in [format!(r"{share}\host.sc"), text(r"to-far\host.sc")] {
                assert_eq!(design_path_refusal(&path, Some(&design)), None, "{name} from {design}");
            }
            assert!(check_named_path(&path).is_ok(), "{name}: a folder the person named");
        }
        // A device stays out of reach through a link too, whatever is allowed.
        symlink_file(r"\\.\pipe\solidcraft-test", dir.join("pipe.sc")).unwrap();
        symlink_dir(r"\\?\GLOBALROOT\Device\Null", dir.join("device")).unwrap();
        for name in ["pipe.sc", r"device\a.sc"] {
            let path = text(name);
            assert_eq!(network_host(&path), None, "{name}");
            for design in [None, Some(own.as_str()), Some(path.as_str())] {
                assert_eq!(design_path_refusal(&path, design), Some(Remote::Device), "{name}");
            }
            allowing_hosts(&["files.invalid".to_string()], || assert_eq!(design_path_refusal(&path, None), Some(Remote::Device), "{name}"));
            assert_eq!(check_design_path(&path, Some(&own)).unwrap_err().kind(), std::io::ErrorKind::PermissionDenied, "{name}");
        }
        // The same server named straight, for a design opened through the link.
        assert_eq!(design_path_refusal(&format!(r"{share}\a.sc"), Some(&text(r"far\host.sc"))), None);
    }

    /// The open design's folder counts only when it is safe (#205): strictly inside home (or the
    /// temporary folder), not home itself, a folder above it, a root or a hidden folder; and
    /// hidden files inside it stay out of reach. Folders named on purpose reach everything.
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    #[test]
    fn the_designs_folder_counts_only_when_safe_and_never_reaches_hidden_files() {
        use super::{PathScope, design_folder_refusal_in as refusal};
        let base = std::env::temp_dir().join(format!("solidcraft-vfs-design-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let home = base.join("home");
        let (proj, dotdir) = (home.join("work/proj"), home.join(".config/x"));
        for d in [&proj.join("sub"), &dotdir, &home.join(".ssh"), &proj.join(".git")] {
            std::fs::create_dir_all(d).unwrap();
        }
        let sibling = base.join("homex");
        std::fs::create_dir_all(&sibling).unwrap();
        std::fs::write(home.join(".ssh/id_ed25519"), "key").unwrap();
        std::fs::write(proj.join(".env"), "x").unwrap();
        std::os::unix::fs::symlink(home.join(".ssh"), proj.join("keys")).unwrap();
        let h = Some(home.as_path());
        assert_eq!(refusal(&proj, h, None), None);
        assert_eq!(refusal(&home.join("work/../work/proj"), h, None), None);
        for (dir, why) in [
            (home.clone(), "home"),
            (base.clone(), "above home"),
            ("/".into(), "root"),
            (sibling.clone(), "a name that only starts like home"),
            (dotdir.clone(), "hidden"),
            (base.join("missing"), "doesn't exist"),
        ] {
            assert!(refusal(&dir, h, None).is_some(), "{why}: {}", dir.display());
        }
        assert!(refusal(&proj, None, None).is_some(), "no home known: nothing implicit");
        assert_eq!(refusal(&base.join("homex"), None, Some(&base)), None, "inside the temporary folder");
        assert!(refusal(&base, None, Some(&base)).is_some(), "the temporary folder itself");

        // Through a scope: the design's folder reaches its own files, never hidden ones, and
        // never a link that leads to them.
        let s = |p: std::path::PathBuf| p.to_string_lossy().to_string();
        let mut scope = PathScope::new([]);
        // `with_design` judges with the real home; build the folder list directly instead.
        scope.design_roots.push(std::fs::canonicalize(&proj).unwrap());
        assert!(scope.check(&s(proj.join("part.step"))).is_ok());
        assert!(scope.check(&s(proj.join("sub/../part.step"))).is_ok());
        for bad in
            [proj.join(".env"), proj.join(".git/config"), proj.join("keys/id_ed25519"), proj.join("../../.ssh/id_ed25519"), home.join(".bashrc")]
        {
            assert!(scope.check(&s(bad.clone())).is_err(), "{}", bad.display());
        }
        // Named on purpose, a folder reaches its hidden files too.
        assert!(PathScope::new([proj.clone()]).check(&s(proj.join(".env"))).is_ok());
        // A design saved at `/` or in a missing folder adds nothing.
        assert!(PathScope::new([]).with_design(Some("/part.solidcraft")).design_roots().is_empty());
        assert!(PathScope::new([]).with_design(Some(&s(base.join("missing/p.solidcraft")))).design_roots().is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn future_destinations_preserve_scope_and_do_not_create_directories() {
        let root = super::temp_dir().join(format!("solidcraft-vfs-new-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("plugins/sample/data/value.json");
        let scope = super::PathScope::new([root.clone()]);
        assert!(scope.check(&path.to_string_lossy()).is_err(), "ordinary I/O still requires its parent");
        assert!(scope.check_new(&path.to_string_lossy()).is_ok());
        super::scoped(Some(scope.clone()), || {
            assert!(super::check_new(&path.to_string_lossy()).is_ok());
            assert!(super::check_new(&root.join("../outside/value.json").to_string_lossy()).is_err());
        });
        assert!(!root.join("plugins").exists());
        let design = super::PathScope::default().with_design_folder(&root);
        assert!(design.check_new(&path.to_string_lossy()).is_ok());
        assert!(design.check_new(&root.join("plugins/sample/.private/value").to_string_lossy()).is_err());
        assert!(scope.check_new(&root.join("missing/../../outside").to_string_lossy()).is_err());
        assert!(super::PathScope::default().check_new(&path.to_string_lossy()).is_err());
        #[cfg(windows)]
        for alias in ["plugins/new/.. /.. /outside", "plugins/new/../outside.", "plugins/new/data "] {
            assert!(scope.check_new(&root.join(alias).to_string_lossy()).is_err(), "{alias}");
        }
        #[cfg(unix)]
        {
            let outside = root.with_extension("outside");
            std::fs::create_dir_all(&outside).unwrap();
            std::os::unix::fs::symlink(&outside, root.join("escape")).unwrap();
            std::os::unix::fs::symlink(root.join("absent"), root.join("dangling")).unwrap();
            assert!(scope.check_new(&root.join("escape/new/file").to_string_lossy()).is_err());
            assert!(scope.check_new(&root.join("dangling/new/file").to_string_lossy()).is_err());
            std::fs::remove_dir_all(outside).unwrap();
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Folders an agent opened or saved a design in (#7181) count as the open design's folder
    /// does, hidden ones never, and a scope keeps at most `MAX_DESIGN_FOLDERS`: the oldest gives
    /// way.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_scope_keeps_the_latest_design_folders() {
        use super::{MAX_DESIGN_FOLDERS, PathScope};
        let base = super::temp_dir().join(format!("solidcraft-vfs-design-folders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dirs: Vec<_> = (0..=MAX_DESIGN_FOLDERS).map(|i| base.join(format!("d{i}"))).collect();
        for d in dirs.iter().chain([&base.join(".hidden")]) {
            std::fs::create_dir_all(d).unwrap();
        }
        let scope = dirs
            .iter()
            .fold(PathScope::new([]), |s, d| s.with_design_folder(d))
            .with_design_folder(&dirs[1])
            .with_design_folder(&base.join(".hidden"));
        let canon = |d: &std::path::Path| std::fs::canonicalize(d).unwrap();
        assert_eq!(scope.design_roots().len(), MAX_DESIGN_FOLDERS, "{scope:?}");
        assert_eq!(scope.design_roots().last(), Some(&canon(&dirs[MAX_DESIGN_FOLDERS])), "{scope:?}");
        let file = |d: &std::path::Path| d.join("part.solidcraft").to_string_lossy().to_string();
        assert!(scope.check(&file(&dirs[1])).is_ok());
        assert!(scope.check(&file(&dirs[0])).is_err(), "the oldest gave way");
        assert!(scope.check(&file(&base.join(".hidden"))).is_err(), "a hidden folder never counts");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn path_scope_intersections_preserve_explicit_and_visible_descendant_permissions() {
        use super::PathScope;
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let base = (0_u64..)
            .find_map(|n| {
                let path = super::temp_dir().join(format!("solidcraft-vfs-intersection-{}-{n}", std::process::id()));
                match std::fs::create_dir(&path) {
                    Ok(()) => Some(path),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => None,
                    Err(e) => panic!("create fixture {}: {e}", path.display()),
                }
            })
            .unwrap();
        let _cleanup = Cleanup(base.clone());
        let root = base.join("project");
        let nested = root.join("nested");
        let hidden = root.join(".hidden");
        let other = base.join("other");
        let approved = base.join(".settings/AppData/granted");
        for dir in [&nested.join(".private"), &hidden.join(".private"), &root.join(".other"), &other, &approved.join(".private")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let check = |scope: &PathScope, path: std::path::PathBuf, allowed: bool| {
            assert_eq!(scope.check(&path.to_string_lossy()).is_ok(), allowed, "{} in {scope:?}", path.display());
        };
        let explicit = PathScope::new([root.clone()]);
        let automatic = PathScope::default().with_design_folder(&root);
        assert!(!automatic.design_roots().is_empty(), "fixture is an eligible automatic design folder");

        let disjoint = explicit.intersect(&PathScope::new([other.clone()]));
        check(&disjoint, root.join("new.sc"), false);
        check(&disjoint, other.join("new.sc"), false);

        let overlap = explicit.intersect(&PathScope::new([nested.clone()]));
        check(&overlap, nested.join("new.sc"), true);
        check(&overlap, nested.join(".private/new.sc"), true);
        check(&overlap, root.join("new.sc"), false);

        let restricted = explicit.intersect(&automatic);
        check(&restricted, root.join("new.sc"), true);
        check(&restricted, hidden.join("new.sc"), false);
        check(&restricted, root.join(".env"), false);
        let reverse = automatic.intersect(&explicit);
        check(&reverse, root.join("new.sc"), true);
        check(&reverse, hidden.join("new.sc"), false);

        let narrow_visible = PathScope::new([nested.clone()]).intersect(&automatic);
        check(&narrow_visible, nested.join("new.sc"), true);
        check(&narrow_visible, nested.join(".private/new.sc"), false);
        check(&narrow_visible, root.join("new.sc"), false);

        // A grant cannot override an automatic caller's hidden-folder refusal.
        let hidden_grant = PathScope::new([hidden.clone()]).intersect(&automatic);
        check(&hidden_grant, hidden.join("new.sc"), false);

        // An explicit caller exception survives intersection with a broader approved grant.
        let exception = PathScope::new([hidden.clone()]).with_design_folder(&root).intersect(&explicit);
        check(&exception, root.join("new.sc"), true);
        check(&exception, hidden.join("new.sc"), true);
        check(&exception, hidden.join(".private/new.sc"), true);
        check(&exception, root.join(".other/new.sc"), false);

        // Inferred design-folder eligibility must not reject an explicitly approved hidden root.
        let visible = PathScope::new([approved.clone()]).without_hidden();
        check(&visible, approved.join("new.sc"), true);
        check(&visible, approved.join(".private/new.sc"), false);
        check(&visible, base.join("other/new.sc"), false);
        let explicit_approved = PathScope::new([approved.clone()]);
        let approved_intersection = explicit_approved.intersect(&visible);
        check(&approved_intersection, approved.join("new.sc"), true);
        check(&approved_intersection, approved.join(".private/new.sc"), false);
    }

    /// The files beside an import and a caller's folders leave out the same names. CI runs this one
    /// on Windows too, where `AppData` is among them.
    #[test]
    fn hidden_beneath_a_folder_is_what_a_scope_without_hidden_names_refuses() {
        use std::path::Path;
        let base = super::temp_dir().join(format!("solidcraft-vfs-hidden-beneath-{}", std::process::id()));
        // The folder itself may lie in a hidden one.
        let folder = base.join(".settings/AppData/project");
        for dir in ["parts", ".private", "AppData/Local", "parts/appdata", "AppData2"] {
            std::fs::create_dir_all(folder.join(dir)).unwrap();
            std::fs::write(folder.join(dir).join("part.bin"), b"x").unwrap();
        }
        let scope = super::PathScope::new([folder.clone()]).without_hidden();
        for (path, hidden) in [
            ("parts/part.bin", false),
            ("AppData2/part.bin", false),
            (".private/part.bin", true),
            ("AppData/Local/part.bin", cfg!(windows)),
            ("parts/appdata/part.bin", cfg!(windows)),
        ] {
            assert_eq!(super::hidden_beneath(&folder, Path::new(path)), hidden, "{path}");
            assert_eq!(scope.check(&folder.join(path).to_string_lossy()).is_err(), hidden, "{path}");
        }
        assert!(!super::hidden_beneath(&folder, Path::new("parts/missing.bin")));
        assert_eq!(super::hidden_beneath(&folder, Path::new("AppData/missing.bin")), cfg!(windows));
        // Other spellings that open the same folder on Windows.
        #[cfg(windows)]
        {
            for path in ["AppData./Local/part.bin", "AppData /Local/part.bin", "AppData./missing.bin", "AppData::$INDEX_ALLOCATION/Local/part.bin"] {
                assert!(super::hidden_beneath(&folder, Path::new(path)), "{path}");
            }
            // Only where the drive makes short names.
            if folder.join("APPDAT~1/Local/part.bin").is_file() {
                assert!(super::hidden_beneath(&folder, Path::new("APPDAT~1/Local/part.bin")));
            }
            std::fs::write(folder.join("part~1.bin"), b"x").unwrap();
            assert!(!super::hidden_beneath(&folder, Path::new("part~1.bin")), "a file really named so is read");
        }
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn path_scope_intersection_keeps_hidden_names_out_when_either_scope_does() {
        use super::PathScope;
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let base = (0_u64..)
            .find_map(|n| {
                let path = super::temp_dir().join(format!("solidcraft-vfs-intersection-hidden-{}-{n}", std::process::id()));
                match std::fs::create_dir(&path) {
                    Ok(()) => Some(path),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => None,
                    Err(e) => panic!("create fixture {}: {e}", path.display()),
                }
            })
            .unwrap();
        let _cleanup = Cleanup(base.clone());
        let root = base.join("project");
        let sub = root.join("sub");
        for dir in [root.join(".hidden"), sub.join(".private")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let scopes = [
            ("named", PathScope::new([root.clone()])),
            ("named, hidden names out", PathScope::new([root.clone()]).without_hidden()),
            ("design folder", PathScope::default().with_design_folder(&root)),
            ("named sub, hidden names out", PathScope::new([sub.clone()]).without_hidden()),
            ("named sub", PathScope::new([sub.clone()])),
        ];
        assert!(!scopes[2].1.design_roots().is_empty(), "fixture is an eligible automatic design folder");
        let paths = [root.join("new.sc"), root.join(".hidden/new.sc"), sub.join("new.sc"), sub.join(".private/new.sc")];
        let allowed = |scope: &PathScope, path: &std::path::Path| scope.check(&path.to_string_lossy()).is_ok();
        // A path is in the intersection exactly when both scopes accept it, in either order.
        for (a_name, a) in &scopes {
            for (b_name, b) in &scopes {
                let both = a.intersect(b);
                for path in &paths {
                    assert_eq!(allowed(&both, path), allowed(a, path) && allowed(b, path), "{} in {a_name} and {b_name}", path.display());
                }
            }
        }
        let same_folder = PathScope::new([root.clone()]).intersect(&PathScope::new([root.clone()]).without_hidden());
        assert!(allowed(&same_folder, &root.join("new.sc")));
        assert!(!allowed(&same_folder, &root.join(".hidden/new.sc")));
    }

    /// A save follows a symbolic link to the file it points to (#845), so the link's target is
    /// what a scope judges: a link inside an allowed folder that leads out is refused, a chain of
    /// links that stays inside is fine.
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    #[test]
    fn a_link_is_judged_by_where_it_leads() {
        use super::PathScope;
        let base = std::env::temp_dir().join(format!("solidcraft-vfs-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (root, out) = (base.join("root"), base.join("out"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("part.solidcraft"), "outside").unwrap();
        std::fs::write(root.join("real.solidcraft"), "inside").unwrap();
        std::os::unix::fs::symlink(out.join("part.solidcraft"), root.join("part.solidcraft")).unwrap();
        std::os::unix::fs::symlink("real.solidcraft", root.join("a.solidcraft")).unwrap();
        std::os::unix::fs::symlink("a.solidcraft", root.join("b.solidcraft")).unwrap();
        std::os::unix::fs::symlink("../out/new.solidcraft", root.join("dangling.solidcraft")).unwrap();
        let scope = PathScope::new([root.clone()]);
        let s = |p: std::path::PathBuf| p.to_string_lossy().to_string();
        assert!(scope.check(&s(root.join("part.solidcraft"))).is_err());
        assert!(scope.check(&s(root.join("dangling.solidcraft"))).is_err());
        assert!(scope.check(&s(root.join("b.solidcraft"))).is_ok());
        super::scoped(Some(scope), || {
            let path = s(root.join("part.solidcraft"));
            let refused = super::check(&path).and_then(|()| crate::safe_write::write_atomic(std::path::Path::new(&path), b"agent", false));
            assert!(refused.is_err());
        });
        assert_eq!(std::fs::read_to_string(out.join("part.solidcraft")).unwrap(), "outside");
        assert!(!out.join("new.solidcraft").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A path a design names (a linked design, a font file) that leads to another computer or a
    /// device is refused from its text, on every platform, before any file call: on Windows even
    /// asking whether `\\host\share\x` exists connects to the host and may send it the user's
    /// sign-in. Local paths, absolute or relative, are unchanged.
    #[test]
    fn design_paths_on_network_locations_and_devices_are_refused_without_a_file_call() {
        use super::{Remote, check_design_path, design_path_is_file, design_path_refusal, read_design_path, remote};
        let net = |h: &str| Some(Remote::Network(h.into()));
        for (path, want) in [
            (r"\\server\share\part.solidcraft", net("server")),
            ("//server/share/part.solidcraft", net("server")),
            (r"\\Server.corp.example\share", net("Server.corp.example")),
            (r"\\10.0.0.5\c$\x.solidcraft", net("10.0.0.5")),
            (r"\\?\UNC\server\share\part.solidcraft", net("server")),
            (r"\\?\unc\server\share\part.solidcraft", net("server")),
            (r"\??\UNC\server\share\x", net("server")),
            ("//?/UNC/server/share/x", net("server")),
            (r"\\.\pipe\x", Some(Remote::Device)),
            ("//./pipe/x", Some(Remote::Device)),
            (r"\\.\COM1", Some(Remote::Device)),
            (r"\\?\Volume{0}\x", Some(Remote::Device)),
            (r"\\?\GLOBALROOT\Device\x", Some(Remote::Device)),
            (r"\??\C:\x", Some(Remote::Device)),
            (r"\\.", Some(Remote::Device)),
            ("CON", Some(Remote::Device)),
            ("nul", Some(Remote::Device)),
            ("NUL.solidcraft", Some(Remote::Device)),
            ("COM1", Some(Remote::Device)),
            ("com1.txt.solidcraft", Some(Remote::Device)),
            ("LPT9.ttf", Some(Remote::Device)),
            ("NUL:", Some(Remote::Device)),
            ("com1:.solidcraft", Some(Remote::Device)),
            (r"C:\work\Con :x.step", Some(Remote::Device)),
            (r"C:\work\aux.step", Some(Remote::Device)),
            ("parts/Con .solidcraft", Some(Remote::Device)),
            (r"\\?\C:\work\prn", Some(Remote::Device)),
            (r"\\?\C:\work\..\part.solidcraft", Some(Remote::Device)),
            ("//?/C:/work/../part.solidcraft", Some(Remote::Device)),
            (r"\\?/C:/work\.\part.solidcraft", Some(Remote::Device)),
            // Local: unchanged.
            (r"C:\work\part.solidcraft", None),
            ("C:/work/part.solidcraft", None),
            (r"\\?\C:\work\part.solidcraft", None),
            ("/home/me/parts/plate.solidcraft", None),
            ("parts/plate.solidcraft", None),
            ("../parts/plate.solidcraft", None),
            ("console.solidcraft", None),
            ("console:x.solidcraft", None),
            (r"C:\com10\x.solidcraft", None),
            (r"C:\work\..\part.solidcraft", None),
            ("C:/work/./part.solidcraft", None),
            ("//?/C:/work/part.solidcraft", None),
        ] {
            assert_eq!(remote(path), want, "{path}");
            assert_eq!(design_path_refusal(path, None), want, "{path}");
            if want.is_some() {
                let calls = super::file_calls();
                let e = check_design_path(path, None).unwrap_err();
                assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied, "{path}: {e}");
                assert!(read_design_path(path, None, 1 << 20).is_err(), "{path}");
                assert_eq!(design_path_is_file(path, None), None, "{path}");
                assert_eq!(super::file_calls(), calls, "{path}: refused, yet a file call was made");
                if let Some(Remote::Network(host)) = &want {
                    assert!(e.to_string().contains(&format!(r"network location \\{host}")), "{e}");
                } else {
                    assert!(e.to_string().contains("names a device"), "{e}");
                }
            }
        }
        // A local file is read as before.
        let dir = std::env::temp_dir().join(format!("solidcraft-vfs-design-path-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("part.solidcraft").to_string_lossy().to_string();
        super::write(&p, b"x").unwrap();
        assert_eq!(read_design_path(&p, None, 16).unwrap(), b"x");
        assert_eq!(design_path_is_file(&p, None), Some(true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A server is reached once allowed: for one action ([`allowing_hosts`], "Allow once"), by
    /// the preferences ([`NetworkPolicy`]) or because the design itself was opened from it. A
    /// device path never is.
    #[test]
    fn an_allowed_network_host_passes_and_only_that_one() {
        use super::{NetworkPolicy, Remote, allowing_hosts, design_path_refusal};
        let unc = r"\\files.corp\cad\part.solidcraft";
        assert!(design_path_refusal(unc, None).is_some());
        allowing_hosts(&["FILES.corp".into()], || {
            assert_eq!(design_path_refusal(unc, None), None);
            assert_eq!(design_path_refusal(r"\\?\UNC\files.corp\cad\x", None), None);
            assert_eq!(design_path_refusal(r"\\evil\share\x", None), Some(Remote::Network("evil".into())));
            assert_eq!(design_path_refusal(r"\\.\pipe\x", None), Some(Remote::Device));
        });
        assert!(design_path_refusal(unc, None).is_some(), "allowed for that action only");
        // The design was opened from that server: its links beside it are reached.
        assert_eq!(design_path_refusal(unc, Some(r"\\Files.Corp\cad\asm.solidcraft")), None);
        assert!(design_path_refusal(unc, Some(r"\\other\cad\asm.solidcraft")).is_some());
        assert!(design_path_refusal(unc, Some("/home/me/asm.solidcraft")).is_some());
        let listed = NetworkPolicy { allow_all: false, hosts: vec![r"\\Files.corp".into()] };
        assert!(listed.allows("files.corp") && !listed.allows("evil") && !listed.allows(""));
        assert!(NetworkPolicy { allow_all: true, hosts: vec![] }.allows("anything"));
        assert!(!NetworkPolicy::default().allows("files.corp"), "empty by default");
    }

    #[test]
    fn installed_font_folders_grant_only_contained_font_reads() {
        let root = super::temp_dir().join(format!("solidcraft-font-scope-{}", std::process::id()));
        let fonts = root.join("Fonts");
        std::fs::create_dir_all(&fonts).unwrap();
        let font = fonts.join("Bold.ttf");
        let outside = root.join("Outside.ttf");
        std::fs::write(&font, b"font").unwrap();
        std::fs::write(&outside, b"outside").unwrap();
        super::scoped(Some(super::PathScope::new([])), || {
            let dirs = || vec![fonts.clone()];
            assert!(super::check_font_path(&font.to_string_lossy(), dirs()).is_ok());
            assert!(super::check(&font.to_string_lossy()).is_err());
            assert!(super::check_font_path(&outside.to_string_lossy(), dirs()).is_err());
            assert!(super::check_font_path(&fonts.join("../Outside.ttf").to_string_lossy(), dirs()).is_err());
            assert!(super::check_font_path(r"\\evil.example\fonts\Bold.ttf", dirs()).is_err());
            #[cfg(unix)]
            {
                let link = fonts.join("Escape.ttf");
                std::os::unix::fs::symlink(&outside, &link).unwrap();
                assert!(super::check_font_path(&link.to_string_lossy(), dirs()).is_err());
            }
        });
        std::fs::remove_dir_all(root).unwrap();
    }

    /// An installed-font folder on a network share, or linked to one, opens no font there: it is the
    /// program's own folder, and nobody named the share for the agent. Named, it opens (#42449
    /// review). Skipped where the drive's share can't be reached; the link only where this account
    /// may make one.
    #[cfg(windows)]
    #[test]
    fn an_installed_font_folder_on_a_share_opens_no_font_there() {
        let base = super::temp_dir().join(format!("solidcraft-font-share-{}", std::process::id()));
        let fonts = base.join("Fonts");
        std::fs::create_dir_all(&fonts).unwrap();
        std::fs::write(fonts.join("Bold.ttf"), b"font").unwrap();
        let text = fonts.to_string_lossy().to_string();
        let shared = std::path::PathBuf::from(format!(r"\\localhost\{}$\{}", &text[..1], &text[3..]));
        if std::fs::read_dir(&shared).is_err() {
            eprintln!("skipped: {} can't be reached", shared.display());
            let _ = std::fs::remove_dir_all(&base);
            return;
        }
        let link = base.join("Linked");
        let mut folders = vec![shared.clone()];
        if std::os::windows::fs::symlink_dir(&shared, &link).is_ok() {
            folders.push(link.clone());
        }
        // The server itself is allowed, so that only the folders decide.
        super::allowing_hosts(&["localhost".into()], || {
            let asked = |scope: super::PathScope, folder: &std::path::Path| {
                super::scoped(Some(scope), || super::check_font_path(&folder.join("Bold.ttf").to_string_lossy(), vec![folder.into()]))
            };
            for folder in &folders {
                let refused = asked(super::PathScope::new([]), folder).expect_err("nobody named the share");
                assert_eq!(refused.kind(), std::io::ErrorKind::PermissionDenied, "{folder:?}: {refused}");
            }
            asked(super::PathScope::of_agent([], [shared.clone()]), &shared).expect("the share is named for the agent");
            asked(super::PathScope::new([]), &fonts).expect("the same folder on this computer");
        });
        let _ = std::fs::remove_dir(&link);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// An agent reads the fonts of the font folders, on every system (#29975). The folder is
    /// named in a process of its own, so no other test sees the variable.
    #[test]
    fn an_agent_reads_a_font_from_a_font_folder() {
        const CHILD: &str = "SOLIDCRAFT_TEST_FONT_FOLDER";
        if let Some(folder) = std::env::var_os(CHILD) {
            let font = std::path::Path::new(&folder).join("Copy.ttf");
            super::install_checks();
            super::scoped(Some(super::PathScope::new([])), || {
                let read = solidcraft_doc::sketch::font_data(Some(&font.to_string_lossy()));
                assert!(read.is_ok(), "{font:?}: {:?}", read.err());
                assert!(super::check(&font.to_string_lossy()).is_err());
                // By family name, as a sketch text asks for it: a family only that folder has.
                let named = solidcraft_doc::sketch::font_data(Some("SolidCraft Drawing Symbols"));
                let symbols = std::path::Path::new(&folder).join("Symbols.ttf");
                assert_eq!(named.ok().and_then(|data| data.path().map(std::path::Path::to_path_buf)), Some(symbols));
            });
            return;
        }
        let root = super::temp_dir().join(format!("solidcraft-agent-font-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("Copy.ttf"), include_bytes!("../../sketch/assets/fonts/liberation-sans/LiberationSans-Regular.ttf")).unwrap();
        std::fs::write(root.join("Symbols.ttf"), include_bytes!("../../sketch/assets/fonts/drawing-symbols/SolidCraftDrawingSymbols.ttf")).unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("an_agent_reads_a_font_from_a_font_folder")
            .env("SOLIDCRAFT_FONT_DIRS", &root)
            .env(CHILD, &root)
            .output()
            .unwrap();
        std::fs::remove_dir_all(root).unwrap();
        let said = String::from_utf8_lossy(&child.stdout);
        assert!(child.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&child.stderr));
    }

    /// The font file a design's sketch text names follows the same rule.
    #[test]
    fn a_design_font_file_on_a_network_location_is_refused() {
        super::install_checks();
        let calls = super::file_calls();
        let e = solidcraft_doc::sketch::font_data(Some(r"\\evil.example\fonts\x.ttf")).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains(r"network location \\evil.example"), "{e}");
        assert_eq!(super::file_calls(), calls);
    }

    /// Components evaluated side by side on worker threads keep the caller's scope: in an empty
    /// one, the font file each component's sketch text names is refused on every worker, as it
    /// is on the calling thread.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn worker_threads_keep_the_callers_file_scope() {
        use solidcraft_doc::{Document, FeatureKind, Model, PlaneRef};
        let dir = super::temp_dir().join(format!("solidcraft-vfs-worker-scope-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let font = dir.join("Outside.ttf");
        let bundled = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../sketch/assets/fonts/liberation-sans/LiberationSans-Regular.ttf");
        std::fs::copy(&bundled, &font).unwrap();
        let font = font.to_string_lossy().replace('\\', "/");
        let mut doc = Document::new("worker scope");
        for k in 0..4 {
            let comp = doc.add_component(Some(&format!("C{k}")), 0).unwrap();
            let json = format!(
                r#"{{"points": [], "curves": [], "constraints": [], "links": [{{"id": "j1", "kind": "text", "source": {{"type": "text", "text": "A{k}", "at": [0, 0], "height": 6, "angle": 0, "font": "{font}"}}}}]}}"#
            );
            let sketch = serde_json::from_str(&json).unwrap();
            let id =
                doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }, Some(&format!("Text{k}"))).unwrap();
            doc.feature_mut(id).unwrap().component = comp;
        }
        let said = |m: &Model| m.results.iter().map(|r| format!("{:?} {:?}", r.error, r.warning)).collect::<Vec<_>>();
        // Unconfined, the font is read.
        let mut open = Model::new();
        open.evaluate(&doc);
        assert!(said(&open).iter().all(|s| !s.contains("font file")), "{:?}", said(&open));
        // In an empty scope, no worker reads it.
        let mut confined = Model::new();
        super::scoped(Some(super::PathScope::default()), || confined.evaluate(&doc));
        let said = said(&confined);
        assert_eq!(said.len(), 4, "{said:?}");
        assert!(said.iter().all(|s| s.contains("font file")), "a worker read a file outside the scope: {said:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A directory is not a file either.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn directories_are_not_files() {
        let dir = std::env::temp_dir().to_string_lossy().to_string();
        assert!(super::read(&dir, 1024).is_err());
    }
    /// The retained-heap estimate counts real path and vector capacities and leaves the scope unchanged.
    #[test]
    fn retained_scope_heap_counts_actual_path_and_vector_capacities_without_exposing_or_changing_roots() {
        let mut root = std::path::PathBuf::new();
        root.reserve(512);
        root.push("/owned/root");
        let mut design = std::path::PathBuf::new();
        design.reserve(256);
        design.push("/owned/design");
        let mut roots = Vec::with_capacity(4);
        roots.push(root);
        let mut design_roots = Vec::with_capacity(3);
        design_roots.push(design);
        let expected = ((roots.capacity() + design_roots.capacity()) * std::mem::size_of::<std::path::PathBuf>()
            + roots[0].capacity()
            + design_roots[0].capacity()) as u64;
        let scope = super::PathScope {
            roots,
            design_roots,
            share_roots: Vec::new(),
            rejected: Vec::new(),
            roots_skip_hidden: false,
            follow_open_design: false,
            read_only: Vec::new(),
            assistant: false,
            strict_roots: false,
            strict_aliases: Vec::new(),
        };
        let before = scope.clone();
        assert_eq!(scope.retained_heap_bytes().unwrap(), expected);
        assert_eq!(scope, before);
        assert_eq!(super::PathScope::default().retained_heap_bytes().unwrap(), 0);
    }

    /// A file removed between a folder's listing and the read of its details is left out of the
    /// listing; it doesn't make the whole folder fail as missing.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_file_removed_since_its_folder_was_listed_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let gone = super::imp::still_there(std::fs::symlink_metadata(dir.path().join("gone.json")));
        assert!(gone.is_ok_and(|meta| meta.is_none()));
        let held: std::io::Result<()> = Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "held"));
        assert!(super::imp::still_there(held).is_err(), "any other failure is the listing's");
    }

    /// A design saved on a secondary local Windows drive counts as an implicit design folder when
    /// it sits at least two folders below the drive root, outside system and hidden folders
    /// (#20326). Judged from resolved path text so every platform runs these checks.
    #[test]
    fn secondary_windows_drive_design_folders_count_only_when_safe() {
        use std::path::Path;
        let check = |dir: &str, home: Option<&str>, sys: Option<u8>| super::secondary_drive_design_refusal(Path::new(dir), home.map(Path::new), sys);
        let home = Some(r"\\?\C:\Users\alice");
        for ok in [r"D:\Projects\CAD", r"\\?\E:\Work\Assembly\Sub", r"e:\work\part_v2", "D:/Projects/CAD/Parts"] {
            assert_eq!(check(ok, home, Some(b'C')), None, "{ok}");
        }
        // Same drive as home or system drive, drive roots, top-level folders, system folders,
        // hidden folders, non-local paths, Unix paths, and unknown home stay refused.
        for (dir, h, sys, want_substr) in [
            (r"C:\Projects\CAD", home, Some(b'C'), "not inside your home folder"),
            (r"\\?\c:\Projects\CAD", home, Some(b'C'), "not inside your home folder"),
            (r"C:\Projects\CAD", Some(r"D:\Users\alice"), Some(b'C'), "not inside your home folder"),
            (r"D:\", home, Some(b'C'), "drive or file-system root"),
            (r"\\?\E:\", home, Some(b'C'), "drive or file-system root"),
            (r"D:\Projects", home, Some(b'C'), "top-level folder on another drive"),
            (r"\\?\E:\CAD", home, Some(b'C'), "top-level folder on another drive"),
            (r"D:\Windows\System32", home, Some(b'C'), "system folder"),
            (r"D:\Program Files\App", home, Some(b'C'), "system folder"),
            (r"D:\Program Files (x86)\App", home, Some(b'C'), "system folder"),
            (r"D:\ProgramData\Vendor", home, Some(b'C'), "system folder"),
            (r"D:\Users\bob\Documents", home, Some(b'C'), "system folder"),
            (r"D:\System Volume Information\x", home, Some(b'C'), "system folder"),
            (r"D:\$Recycle.Bin\S-1-5-21", home, Some(b'C'), "system folder"),
            (r"D:\Projects\$temp\CAD", home, Some(b'C'), "system folder"),
            (r"D:\Recovery\WindowsRE", home, Some(b'C'), "system folder"),
            (r"D:\Projects\.git\objects", home, Some(b'C'), "hidden folder"),
            (r"D:\.hidden\CAD", home, Some(b'C'), "hidden folder"),
            (r"D:\Projects\AppData\CAD", home, Some(b'C'), "hidden folder"),
            (r"\\server\share\Projects\CAD", home, Some(b'C'), "not inside your home folder"),
            (r"\\?\UNC\server\share\Projects\CAD", home, Some(b'C'), "not inside your home folder"),
            (r"D:\PROGRA~1\App", home, Some(b'C'), "not inside your home folder"),
            (r"D:\Projects\..\Windows\System32", home, Some(b'C'), "not inside your home folder"),
            (r"D:\Projects\CAD", None, Some(b'C'), "not inside your home folder"),
            ("/mnt/data/projects/cad", Some("/home/alice"), None, "not inside your home folder"),
        ] {
            let err = check(dir, h, sys).unwrap_or_else(|| panic!("expected refusal for {dir}"));
            assert!(err.contains(want_substr), "{dir}: got `{err}`, expected `{want_substr}`");
        }

        // A temporary folder located on a secondary drive must still be refused itself, while
        // strict descendants of temp and regular project folders on that drive stay eligible.
        let temp = Some(Path::new(r"\\?\D:\Scratch\Temp"));
        let home_p = home.map(Path::new);
        let err = super::design_folder_refusal_resolved(Path::new(r"\\?\D:\Scratch\Temp"), home_p, temp, Some(b'C'))
            .expect("the temporary folder itself on a secondary drive must stay refused");
        assert!(err.contains("temporary folder"), "{err}");
        assert_eq!(super::design_folder_refusal_resolved(Path::new(r"\\?\D:\Scratch\Temp\project"), home_p, temp, Some(b'C')), None);
        assert_eq!(super::design_folder_refusal_resolved(Path::new(r"\\?\D:\Projects\CAD"), home_p, temp, Some(b'C')), None);
    }

    /// #39798: a file added to read is read and never written, and nothing beside it is
    /// reached; a folder and a missing file add nothing, and a link put in the file's place after
    /// its destination was taken is not followed.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_file_added_to_read_brings_nothing_else_into_reach() {
        let root = tempfile::tempdir().unwrap();
        let (mine, design) = (root.path().join("mine"), root.path().join("design"));
        std::fs::create_dir_all(&mine).unwrap();
        std::fs::create_dir_all(&design).unwrap();
        for name in ["shot.png", "beside.txt"] {
            std::fs::write(design.join(name), b"keep").unwrap();
        }
        let text = |p: &std::path::Path| p.to_string_lossy().into_owned();
        let scope = super::PathScope::new([mine.clone()]).without_hidden();
        let shot = text(&design.join("shot.png"));
        let at = super::destination(&shot).unwrap();
        super::scoped(Some(scope.clone().with_file_to_read(&at)), || {
            assert_eq!(super::read(&shot, 16).unwrap(), b"keep");
            assert!(super::write(&shot, b"lost").is_err() && super::remove(&shot).is_err());
            assert!(super::read(&text(&design.join("beside.txt")), 16).is_err());
            super::write(&text(&mine.join("out.txt")), b"ok").unwrap();
        });
        assert_eq!(std::fs::read(design.join("shot.png")).unwrap(), b"keep");
        assert!(super::destination("shot.png").is_none(), "a relative path has no destination");
        let missing = super::destination(&text(&design.join("missing.png"))).unwrap();
        for nothing in [super::destination(&text(&design)).unwrap(), missing] {
            let same = scope.clone().with_file_to_read(&nothing);
            assert!(same.check(&shot).is_err() && same.check(&text(&design.join("beside.txt"))).is_err(), "{nothing:?}");
        }
        #[cfg(unix)]
        {
            std::fs::remove_file(design.join("shot.png")).unwrap();
            std::os::unix::fs::symlink(design.join("beside.txt"), design.join("shot.png")).unwrap();
            // Swapped before the file joins, and after.
            let joined_before = {
                std::fs::rename(design.join("shot.png"), design.join("link")).unwrap();
                std::fs::write(design.join("shot.png"), b"keep").unwrap();
                let joined = scope.clone().with_file_to_read(&at);
                std::fs::rename(design.join("link"), design.join("shot.png")).unwrap();
                joined
            };
            for swapped in [scope.clone().with_file_to_read(&at), joined_before] {
                assert!(super::scoped(Some(swapped), || super::read(&shot, 16)).is_err());
            }
        }
    }

    /// A folder named for reading is let in and held read-only from one look at it (#42449 review), and
    /// one that is also named for writing stays writable.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn every_folder_let_in_for_reading_is_held_read_only() {
        let base = super::temp_dir().join(format!("sc-read-only-once-{}", std::process::id()));
        let (rw, ro) = (base.join("rw"), base.join("ro"));
        for folder in [&rw, &ro] {
            std::fs::create_dir_all(folder).unwrap();
        }
        let scope = super::PathScope::of_agent([], [rw.clone()]).and_read_only([ro.clone(), rw.clone(), base.join("missing")]);
        let (rw, ro) = (super::canonical(&rw).unwrap(), super::canonical(&ro).unwrap());
        assert_eq!(scope.roots, [rw, ro.clone()]);
        assert_eq!(scope.read_only, [ro], "the folder also granted for writing stays writable");
        assert_eq!(scope.rejected.len(), 1, "{:?}", scope.rejected);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A folder granted for reading only (a plugin's) is read, but nothing in it is written,
    /// replaced, removed or made, by any file call here, unless a writable folder of the scope
    /// holds the path. Writable folders of the same scope are written as before.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn read_only_folders_are_read_but_never_written() {
        let root = super::temp_dir().join(format!("solidcraft-vfs-read-only-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (ro, rw, nested) = (root.join("ro"), root.join("rw"), root.join("ro/inner"));
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::create_dir_all(&rw).unwrap();
        std::fs::write(ro.join("source.step"), b"keep").unwrap();
        let text = |p: &std::path::Path| p.to_string_lossy().into_owned();
        let scope = super::PathScope::new([ro.clone(), rw.clone(), nested.clone()]).without_hidden().with_read_only([ro.clone()]);
        let read_only = |r: super::Result<()>| matches!(&r, Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && e.to_string().contains("needs write access to"));
        super::scoped(Some(scope.clone()), || {
            assert_eq!(super::read(&text(&ro.join("source.step")), 16).unwrap(), b"keep", "a read-only folder is read");
            assert!(super::check_new_read(&text(&ro.join("missing/x.sc"))).is_ok(), "a path there is resolved");
            assert!(read_only(super::write(&text(&ro.join("source.step")), b"lost")), "an existing file is not replaced");
            assert!(read_only(super::write(&text(&ro.join("new.sc")), b"x")), "a new file is not made");
            assert!(read_only(super::remove(&text(&ro.join("source.step")))), "a file is not removed");
            assert!(read_only(super::create_dir_all(&text(&ro.join("made")))));
            assert!(read_only(super::create_new_dir_all(&text(&ro.join("made/deeper")))));
            assert!(read_only(super::check_new(&text(&ro.join("split/part.sc")))), "a destination there is refused");
            assert!(read_only(super::check_write(&text(&ro.join("source.step")))));
            assert!(read_only(super::check_not_read_only(&text(&ro.join("part.sc")))));
            // Writable folders, one of them inside the read-only one, are written as before.
            super::write(&text(&rw.join("out.sc")), b"ok").unwrap();
            super::write(&text(&nested.join("out.sc")), b"ok").unwrap();
            super::create_new_dir_all(&text(&rw.join("made"))).unwrap();
            assert!(
                super::check_not_read_only(&text(&super::temp_dir().join("app-own.tmp"))).is_ok(),
                "a folder the scope does not name is left to the caller"
            );
        });
        assert_eq!(std::fs::read(ro.join("source.step")).unwrap(), b"keep");
        assert!(!ro.join("new.sc").exists() && !ro.join("made").exists() && !ro.join("split").exists());
        assert!(rw.join("out.sc").is_file() && nested.join("out.sc").is_file());
        // Narrowed by a caller's scope either way, a folder stays read-only.
        let caller = super::PathScope::new([root.clone()]);
        for narrowed in [scope.intersect(&caller), caller.intersect(&scope)] {
            assert!(narrowed.check(&text(&ro.join("source.step"))).is_ok());
            assert!(read_only(narrowed.check_new(&text(&ro.join("x.sc")))), "{narrowed:?}");
            assert!(narrowed.check_new(&text(&rw.join("x.sc"))).is_ok() && narrowed.check_new(&text(&nested.join("x.sc"))).is_ok());
        }
        let caller_read_only = super::PathScope::new([root.clone()]).with_read_only([root.clone()]);
        assert!(
            read_only(super::PathScope::new([rw.clone()]).intersect(&caller_read_only).check_new(&text(&rw.join("x.sc")))),
            "the caller's read-only folder holds"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Fail-closed automation roots validate every supplied root at construction, separate read
    /// and write access, disable implicit scope expansion and font/library fallbacks, and refuse
    /// relative, traversal, symlink, sibling-prefix, and out-of-root paths.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn automation_roots_fail_closed_and_refuse_escapes() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().join("solidcraft-vfs-automation");
        let ro = base.join("ro");
        let rw = base.join("rw");
        let ro_nested_rw = ro.join("out");
        let sibling = base.join("ro-other");
        let outside = base.join("outside");
        for d in [&ro, &rw, &ro_nested_rw, &sibling, &outside] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(ro.join("in.step"), b"input").unwrap();
        std::fs::write(outside.join("secret.txt"), b"secret").unwrap();
        std::fs::write(sibling.join("other.txt"), b"other").unwrap();
        let regular_file = ro.join("in.step");

        // Construction rejects empty set, empty path, relative path, traversal, missing dir, and file.
        assert!(super::PathScope::automation([], []).is_err());
        assert!(super::PathScope::automation([std::path::PathBuf::from("")], []).is_err());
        assert!(super::PathScope::automation([std::path::PathBuf::from("relative/dir")], []).is_err());
        assert!(super::PathScope::automation([ro.join("../outside")], []).is_err());
        assert!(super::PathScope::automation([base.join("missing")], []).is_err());
        assert!(super::PathScope::automation([regular_file.clone()], []).is_err());

        #[cfg(unix)]
        let (sym_root, sym_file_out, sym_file_in, sym_dir, sym_dangling) = {
            let sym_root = base.join("sym-root");
            let sym_file_out = ro.join("link-out.txt");
            let sym_file_in = rw.join("link-in.txt");
            let sym_dir = rw.join("link-dir");
            let sym_dangling = rw.join("dangling.txt");
            std::os::unix::fs::symlink(&outside, &sym_root).unwrap();
            std::os::unix::fs::symlink(outside.join("secret.txt"), &sym_file_out).unwrap();
            std::os::unix::fs::symlink(&regular_file, &sym_file_in).unwrap();
            std::os::unix::fs::symlink(&outside, &sym_dir).unwrap();
            std::os::unix::fs::symlink(outside.join("never.txt"), &sym_dangling).unwrap();
            assert!(super::PathScope::automation([sym_root.clone()], []).is_err(), "symlink root refused");
            assert!(
                super::PathScope::automation([std::path::PathBuf::from(format!("{}/", sym_root.display()))], []).is_err(),
                "symlink root with trailing slash refused"
            );
            assert!(
                super::PathScope::automation([std::path::PathBuf::from(format!("{}/.", sym_root.display()))], []).is_err(),
                "symlink root with dot suffix refused"
            );
            (sym_root, sym_file_out, sym_file_in, sym_dir, sym_dangling)
        };

        let text = |p: &std::path::Path| p.to_string_lossy().into_owned();
        let scope = super::PathScope::automation([ro.clone()], [rw.clone(), ro_nested_rw.clone()]).unwrap();
        assert!(scope.is_strict());
        assert!(!scope.follows_open_design());
        let denied = |r: super::Result<()>| matches!(&r, Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied);

        // Intersecting with a hidden-name restriction keeps visible paths reachable under strict roots.
        let hidden_scope = scope.clone().intersect(&super::PathScope::new([ro.clone()]).without_hidden());
        super::write(&text(&ro.join("visible.step")), b"visible").unwrap();
        super::write(&text(&ro.join(".hidden.step")), b"hidden").unwrap();
        super::scoped(Some(hidden_scope.clone()), || {
            assert!(super::check(&text(&ro.join("visible.step"))).is_ok());
            assert!(denied(super::check(&text(&ro.join(".hidden.step")))));
        });

        // A supplied root through a symlinked parent keeps its spelling after strict intersection.
        #[cfg(unix)]
        {
            let parent_alias = base.join("parent-alias");
            std::os::unix::fs::symlink(&base, &parent_alias).unwrap();
            let alias_root = parent_alias.join("ro");
            let alias_scope = super::PathScope::automation([alias_root.clone()], []).unwrap();
            let narrowed_alias = alias_scope.intersect(&super::PathScope::new([ro.clone()]).without_hidden());
            super::scoped(Some(narrowed_alias), || assert!(super::check(&text(&alias_root.join("visible.step"))).is_ok()));

            // Intersecting keeps only `out` (a descendant of the canonical root): its supplied spelling survives,
            // while files outside the surviving descendant stay refused.
            super::write(&text(&ro_nested_rw.join("alias-visible.step")), b"alias").unwrap();
            let narrowed_descendant = super::PathScope::automation([alias_root.clone()], [])
                .unwrap()
                .intersect(&super::PathScope::new([ro_nested_rw.clone()]).without_hidden());
            super::scoped(Some(narrowed_descendant), || {
                assert!(super::check(&text(&alias_root.join("out/alias-visible.step"))).is_ok());
                assert!(denied(super::check(&text(&alias_root.join("in.step")))));
            });
        }

        let expanded = scope
            .clone()
            .with_design(Some(&text(&outside.join("secret.txt"))))
            .with_design_file(&text(&outside.join("secret.txt")))
            .with_design_folder(&outside)
            .with_file_to_read(&outside.join("secret.txt"));
        assert_eq!(expanded.roots(), scope.roots(), "automation scope never expands");
        assert!(expanded.design_roots().is_empty());

        super::scoped(Some(scope.clone()), || {
            // Read root is readable, never writable.
            assert_eq!(super::read(&text(&ro.join("in.step")), 64).unwrap(), b"input");
            assert!(denied(super::write(&text(&ro.join("in.step")), b"clobber")));
            assert!(denied(super::write(&text(&ro.join("new.step")), b"new")));
            assert!(denied(super::remove(&text(&ro.join("in.step")))));
            assert!(denied(super::create_dir_all(&text(&ro.join("sub")))));
            assert!(denied(super::check_write(&text(&ro.join("in.step")))));
            assert!(denied(super::check_not_read_only(&text(&ro.join("new.step")))));

            // Write root and nested write root are readable and writable.
            super::write(&text(&rw.join("out.step")), b"ok").unwrap();
            assert_eq!(super::read(&text(&rw.join("out.step")), 64).unwrap(), b"ok");
            super::write(&text(&ro_nested_rw.join("nested.step")), b"nested").unwrap();
            assert!(super::check_new(&text(&rw.join("future/dir/part.step"))).is_ok());

            // Relative paths, traversal (even staying inside root), sibling prefix, outside paths refused.
            assert!(denied(super::check("in.step")));
            assert!(denied(super::check("./in.step")));
            assert!(denied(super::check(&format!("{}/../outside/secret.txt", ro.display()))));
            assert!(denied(super::check(&format!("{}/../ro/in.step", ro.display()))));
            assert!(denied(super::check(&text(&sibling.join("other.txt")))));
            assert!(denied(super::check(&text(&outside.join("secret.txt")))));
            assert!(denied(super::check_not_read_only(&text(&outside.join("escape.step")))));
            assert!(denied(super::check("")));
            assert!(denied(super::check(&format!("{}\0x", ro.display()))));

            // Windows drops trailing dots and spaces, so `in.step.` reaches `in.step`: refused for reads too.
            #[cfg(windows)]
            {
                assert!(denied(super::check(&format!("{}.", text(&ro.join("in.step"))))));
                assert!(denied(super::check(&format!("{} ", text(&ro.join("in.step"))))));
            }

            // Symlinks (to outside, to inside, dir, dangling) are all refused.
            #[cfg(unix)]
            {
                assert!(denied(super::check(&text(&sym_root.join("secret.txt")))));
                assert!(denied(super::check(&text(&sym_file_out))));
                assert!(denied(super::check(&text(&sym_file_in))));
                assert!(denied(super::check(&text(&sym_dir.join("secret.txt")))));
                assert!(denied(super::check_new(&text(&sym_dir.join("new.txt")))));
                assert!(denied(super::check_new(&text(&sym_dangling))));
            }

            // Library and font fallbacks do not bypass automation roots.
            assert!(super::read_in_library(&text(&outside.join("secret.txt")), &[outside.clone()], &["txt"], 64).is_none());
            assert!(super::judge_font_path(&text(&outside.join("secret.txt")), vec![outside.clone()]).is_err());

            // Intersection retains strictness.
            let narrowed = scope.intersect(&super::PathScope::new([base.clone()]));
            assert!(narrowed.is_strict());
            assert!(denied(narrowed.check(&format!("{}/../outside/secret.txt", ro.display()))));
        });
    }
}
