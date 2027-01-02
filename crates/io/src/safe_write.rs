//! Crash-safe file writes: the new content goes to a temporary file next to the target, is
//! flushed to disk, and replaces the target in one rename. A crash or power cut at any moment
//! leaves the old file or the new one, never a torn mix. The previous version can be kept as
//! `<file>.bak`: the old file itself under that name (a hard link) where the file system allows,
//! else a copy written the same way. Where Windows lets a file be written but not deleted, no
//! rename can replace it: a file saved with a backup is backed up first and then written in place
//! ([`replace_in_place`]), and any other write is refused.

use crate::design_lock::{FileStamp, path_changed_since};
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};

/// The longest name a file system takes: 255 bytes, on Windows 255 UTF-16 units.
const NAME_LIMIT: usize = 255;

/// How much of [`NAME_LIMIT`] `name` takes.
fn name_len(name: &std::ffi::OsStr) -> usize {
    #[cfg(windows)]
    return std::os::windows::ffi::OsStrExt::encode_wide(name).count();
    #[cfg(not(windows))]
    name.as_encoded_bytes().len()
}

/// What [`short_name`] adds to the start of a name: `~` and eight hex digits.
const HASH_BYTES: usize = 9;

/// The start of `name`, at most `bytes` bytes of it cut between characters, and a hash of the
/// whole name, so that two long names with the same start stay apart. The hash is FNV-1a, which
/// gives the same name in every build.
pub(crate) fn short_name(name: &str, bytes: usize) -> String {
    let mut cut = name.len().min(bytes);
    while !name.is_char_boundary(cut) {
        cut -= 1;
    }
    let hash = name.bytes().fold(0x811c_9dc5_u32, |hash, b| (hash ^ u32::from(b)).wrapping_mul(0x0100_0193));
    format!("{}~{hash:08x}", name.get(..cut).unwrap_or_default())
}

/// Whether the name of the file at `path` is longer than a file system takes.
pub fn name_too_long(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name_len(name) > NAME_LIMIT)
}

/// `<prefix><name><suffix>` beside `path`, with the name cut ([`short_name`]) where the whole of
/// it would be longer than a file system takes.
pub fn name_beside(path: &Path, prefix: &str, suffix: &str) -> PathBuf {
    let name = path.file_name().unwrap_or_else(|| std::ffi::OsStr::new("file"));
    let around = prefix.len() + suffix.len();
    let mut full = std::ffi::OsString::from(prefix);
    if name_len(name) + around > NAME_LIMIT {
        full.push(short_name(&name.to_string_lossy(), NAME_LIMIT.saturating_sub(around + HASH_BYTES)));
    } else {
        full.push(name);
    }
    full.push(suffix);
    path.with_file_name(full)
}

/// The backup of a file written with `backup: true`: `<file>.bak`, with the file's name cut
/// short where that would be too long a name.
pub fn backup_path(path: &Path) -> PathBuf {
    if path.file_name().is_some_and(|name| name_len(name) + ".bak".len() > NAME_LIMIT) {
        return name_beside(path, "", ".bak");
    }
    let mut s = path.as_os_str().to_owned();
    s.push(".bak");
    PathBuf::from(s)
}

/// SolidCraft's per-user data folder: `%LOCALAPPDATA%\SolidCraft`,
/// `~/Library/Application Support/SolidCraft`, or `$XDG_DATA_HOME/solidcraft`
/// (`~/.local/share/solidcraft`).
pub fn data_dir() -> Option<PathBuf> {
    let env = |k: &str| std::env::var_os(k).filter(|d| !d.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        Some(env("LOCALAPPDATA")?.join("SolidCraft"))
    } else if cfg!(target_os = "macos") {
        Some(env("HOME")?.join("Library/Application Support/SolidCraft"))
    } else {
        Some(env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local/share")))?.join("solidcraft"))
    }
}

/// Where the backup of a design in the document portal goes: `backups/<grant>/<file>.bak` in the
/// data folder, as the portal takes no file beside the design. `None` when `path` is not there, or
/// there is no data folder.
fn portal_backup_path(path: &Path) -> Option<PathBuf> {
    let (relative, data) = portal_file(path)?;
    // Only names: a `..` would lead out of the folder.
    if relative.as_os_str().is_empty() || !relative.components().all(|c| matches!(c, std::path::Component::Normal(_))) {
        return None;
    }
    Some(backup_path(&data?.join("backups").join(relative)))
}

/// The path of a document portal file below the portal's folder, and the data folder.
fn portal_file(path: &Path) -> Option<(&Path, Option<PathBuf>)> {
    #[cfg(test)]
    if tests::SIMULATE_PORTAL.with(std::cell::Cell::get) {
        // The test's own folder stands for the grant.
        return Some((path.strip_prefix(path.parent()?.parent()?).ok()?, Some(tests::test_data_dir())));
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR");
    Some((document_portal_subpath(path, runtime.as_deref().map(Path::new))?, data_dir()))
}

/// The backup a save of a design to `path` makes: beside the file a link at `path` leads to, or in
/// the data folder for the document portal. `None` when no file is there to keep. Ask before the
/// save, and check that the backup exists after it.
pub fn backup_of_next_save(path: &Path) -> Option<PathBuf> {
    let target = atomic_write_path(path).ok().filter(|target| target.is_file())?;
    if is_document_portal(&target) { portal_backup_path(&target) } else { Some(backup_path(&target)) }
}

/// Most bytes of a file's name that its temporary files repeat: with the dot, the tag, the process
/// id, the time and `.tmp` around them, a temporary name stays under the 255 bytes a file system
/// allows, however long the file's own name is.
const TEMP_STEM_BYTES: usize = 200;

/// What `name`'s temporary files repeat of it: the whole of a short name, else its start and a
/// hash of the whole ([`short_name`]).
fn temp_stem(name: &str) -> std::borrow::Cow<'_, str> {
    if name.len() <= TEMP_STEM_BYTES { name.into() } else { short_name(name, TEMP_STEM_BYTES).into() }
}

fn temp_beside(path: &Path, tag: &str) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".into());
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    path.with_file_name(format!(".{}.{tag}.{}.{nanos}.tmp", temp_stem(&name), std::process::id()))
}

/// Bytes written between checks for Cancel and reports of how far the write is.
const CHUNK: usize = 1 << 20;

/// What a write its watch cancelled returns: the file it was to replace, and its backup, are as
/// they were.
pub fn cancelled_error() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Interrupted, "save cancelled")
}

/// The watch over this thread's work asked it to stop.
pub(crate) fn cancelled() -> bool {
    solidcraft_kernel::watch::current().is_some_and(|w| w.cancelled())
}

/// Write `bytes` to a new file at `path` and flush it, a piece at a time: a watched write
/// ([`solidcraft_kernel::watch`]) reports how far it is (`report`) and stops when cancelled. A write
/// that fails or is cancelled removes the file it made; a name it could not create (`create_new`
/// refuses anything already there) is left as it is.
/// `like`: the permissions of the file it will replace. The new file takes them before a byte is
/// written (on Unix it is created no more open than they are), so a private design is never
/// readable by others part way through a save; failing to set them fails the write.
fn write_synced(path: &Path, bytes: &[u8], report: bool, like: Option<&fs::Permissions>) -> std::io::Result<fs::File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if let Some(p) = like {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        options.mode(p.mode() & 0o777);
    }
    #[cfg(not(unix))]
    let _ = like;
    // A failed file closes before it is removed. On success the caller can stamp this file.
    let written = {
        let mut f = options.open(path)?;
        // Unix: exactly the old mode (the umask may have narrowed it), through the open handle.
        // A filesystem that refuses chmod (such as SMB/CIFS without unix extensions or a gvfs
        // mount) returns EPERM (1) or ENOTSUP/EOPNOTSUPP: best-effort keeps the save working (#20552).
        #[cfg(unix)]
        let kept = like.map_or(Ok(()), |p| match set_file_permissions(&f, p) {
            Err(e) if refused_by_the_drive(&e) => {
                log::debug!("ignoring permission copy refused by filesystem: {e}");
                Ok(())
            }
            r => r,
        });
        #[cfg(not(unix))]
        let kept = Ok(());
        kept.and_then(|_| write_chunks(&mut f, bytes, report, Destination::NewFile)).and_then(|_| flush(&f)).map(|()| f)
    };
    if written.is_err() {
        let _ = fs::remove_file(path);
    }
    written
}

enum Destination {
    NewFile,
    /// Its first `written` bytes, less than a [`CHUNK`], are left out: the caller writes them.
    InPlace {
        written: usize,
    },
}

/// Both destinations report progress. Only a new file can be discarded on Cancel.
fn write_chunks(f: &mut fs::File, bytes: &[u8], report: bool, destination: Destination) -> std::io::Result<()> {
    let watch = solidcraft_kernel::watch::current();
    let mut done = 0usize;
    bytes.chunks(CHUNK).try_for_each(|chunk| {
        if matches!(destination, Destination::NewFile) && watch.as_ref().is_some_and(|w| w.cancelled()) {
            return Err(cancelled_error());
        }
        #[cfg(test)]
        if report && matches!(destination, Destination::InPlace { .. }) {
            tests::in_place_write_fails()?;
        }
        let skip = match destination {
            Destination::InPlace { written } if done == 0 => written,
            _ => 0,
        };
        f.write_all(chunk.get(skip..).unwrap_or_default())?;
        done = done.saturating_add(chunk.len());
        if report && let Some(w) = &watch {
            w.progress("writing", done, bytes.len());
        }
        Ok(())
    })
}

#[cfg(unix)]
fn set_file_permissions(f: &fs::File, p: &fs::Permissions) -> std::io::Result<()> {
    #[cfg(test)]
    if tests::CHMOD_REFUSED.with(std::cell::Cell::get) {
        return Err(std::io::Error::from_raw_os_error(1));
    }
    f.set_permissions(p.clone())
}

/// Flush a written file to the disk. On Apple systems `sync_all` asks the drive itself to flush
/// (`F_FULLFSYNC`), which a network share refuses (an SMB share: "Operation not supported", os
/// error 45), so a save there failed before it replaced anything. The plain `fsync` the share
/// does offer is used then, as SQLite and git do.
fn flush(f: &fs::File) -> std::io::Result<()> {
    flush_with(f, fs::File::sync_all)
}

fn flush_with(f: &fs::File, full: impl FnOnce(&fs::File) -> std::io::Result<()>) -> std::io::Result<()> {
    let flushed = match full(f) {
        #[cfg(target_vendor = "apple")]
        Err(e) if e.kind() == std::io::ErrorKind::Unsupported || e.raw_os_error() == Some(45) => rustix::fs::fsync(f).map_err(std::io::Error::from),
        r => r,
    };
    match flushed {
        Err(e) if flush_refused(&e) => {
            log::debug!("ignoring flush refused by filesystem: {e}");
            Ok(())
        }
        r => r,
    }
}

/// Whether `error` says the filesystem has no flush at all, not that this flush failed. A FUSE
/// bridge to a network share (KDE's kio-fuse) answers `fsync` with "Inappropriate ioctl for device"
/// (ENOTTY, os error 25), and `fsync` documents EINVAL (22) for a file that cannot be synchronised;
/// a save there failed before it replaced anything (#25302). The bytes are written by then, and
/// the file still replaces the old one in one rename, so the save goes on without the flush. A
/// failed write-back (EIO), a full drive or a refusal of this file still fails it.
fn flush_refused(error: &std::io::Error) -> bool {
    (refused_by_the_drive(error) && error.raw_os_error() != Some(1)) || (cfg!(unix) && error.raw_os_error() == Some(22))
}

/// Flush the directory entry (the rename) to disk where the platform allows it.
fn sync_dir(path: &Path) {
    #[cfg(unix)]
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty())
        && let Ok(d) = fs::File::open(dir)
    {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Steps of a save, so tests can stop one part way (as a crash would).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Step {
    TempWritten,
    BackupWritten,
    #[allow(dead_code)] // stopping after the last step is a whole save (tests name it)
    Replaced,
}

/// Most links followed before a path is called a loop.
const MAX_LINK_HOPS: usize = 40;

/// The file a save has to replace: `path`, or where a symbolic link at `path` (or a chain of
/// them) leads, so a design linked into a project from a synced folder is saved there and the
/// link survives. A link whose target is missing resolves to the place the target would be.
fn resolve_links(path: &Path) -> std::io::Result<PathBuf> {
    let mut at = path.to_path_buf();
    for _ in 0..MAX_LINK_HOPS {
        if !fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink()) {
            return Ok(at);
        }
        let to = fs::read_link(&at)?;
        at = if to.is_absolute() { to } else { at.parent().map(|d| d.join(&to)).unwrap_or(to) };
    }
    Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("{}: too many levels of symbolic links", path.display())))
}

/// The path an atomic save writes after following any final symlinks. In the
/// browser the path is a storage key and has no symlinks.
pub fn atomic_write_path(path: &Path) -> std::io::Result<PathBuf> {
    if cfg!(target_arch = "wasm32") { Ok(path.to_path_buf()) } else { resolve_links(path) }
}

/// Give the file that replaces `old` the permissions `old` had (a private `0600` design must not
/// come back readable by everyone, a group's `0664` must not lose the group's write access). On
/// Unix [`write_synced`] already gave them; elsewhere (a read-only attribute) they are set once the
/// file is written. An error fails the save, which then replaces nothing.
fn keep_permissions(old: &Option<fs::Permissions>, new: &Path) -> std::io::Result<()> {
    match old {
        Some(p) if cfg!(not(unix)) => match set_path_permissions(new, p) {
            Err(e) if refused_by_the_drive(&e) => {
                log::debug!("ignoring permission copy refused by filesystem: {e}");
                Ok(())
            }
            r => r,
        },
        _ => Ok(()),
    }
}

fn set_path_permissions(p: &Path, perms: &fs::Permissions) -> std::io::Result<()> {
    #[cfg(test)]
    if tests::CHMOD_REFUSED.with(std::cell::Cell::get) {
        return Err(std::io::Error::from_raw_os_error(1));
    }
    fs::set_permissions(p, perms.clone())
}

// Retrying only the already-synced atomic rename avoids rewriting a large image
// or deleting/truncating its existing target. ACL/read-only/other permanent
// refusals still fail. No file lock is broken and no security setting is changed.
fn replace_synced(source: &Path, destination: &Path) -> std::io::Result<()> {
    replace_expected(source, destination, None)
}

/// [`replace_synced`], for a destination that must still be the file stamped `expected`. Asked
/// before each attempt: the program Windows waits for may be the one writing the file.
fn replace_expected(source: &Path, destination: &Path, expected: Option<&FileStamp>) -> std::io::Result<()> {
    // A read-only target is refused for good: fail at once rather than wait for it.
    let read_only = fs::metadata(destination).is_ok_and(|m| m.permissions().readonly());
    let windows = cfg!(windows);
    let rename = || check_expected(destination, expected).and_then(|()| fs::rename(source, destination));
    rename_with_retry(rename, windows && !read_only, std::thread::sleep).map_err(|error| explain_refusal(error, windows, read_only))
}

/// The waits between attempts at a rename Windows refuses: doubling from 1 ms, then 250 ms at a
/// time, about 2 s in all. An antivirus or indexer scanning a file written a moment earlier can
/// hold it for several hundred milliseconds when the machine is busy (#8104); 127 ms was too short.
const RENAME_WAITS_MS: [u64; 15] = [1, 2, 4, 8, 16, 32, 64, 128, 250, 250, 250, 250, 250, 250, 250];

/// Whether `error` is Windows refusing a rename (access denied, os error 5, or a sharing
/// violation, os error 32): another program has the file open, or it is read-only or denied.
fn refused_by_windows(error: &std::io::Error) -> bool {
    matches!(error.raw_os_error(), Some(5 | 32))
}

/// Say why Windows would not replace the file rather than only the bare "Access is denied", and
/// keep the system's own words.
fn explain_refusal(error: std::io::Error, windows: bool, read_only: bool) -> std::io::Error {
    if !windows || !refused_by_windows(&error) {
        return error;
    }
    let why =
        if read_only { "the file is read-only" } else { "Windows would not replace the file: another program may have it open, or it is read-only" };
    std::io::Error::new(error.kind(), format!("{why} ({error})"))
}

fn rename_with_retry(
    mut rename: impl FnMut() -> std::io::Result<()>,
    windows: bool,
    mut wait: impl FnMut(std::time::Duration),
) -> std::io::Result<()> {
    // Windows can refuse rename while an independently opened handle withholds
    // FILE_SHARE_DELETE. Access denied may also be permanent, so keep an attempt
    // bound and the last error. Requested sleeps total 2005 ms; scheduling/OS
    // operation time is not a wall-clock latency guarantee.
    let mut result = rename();
    if !windows {
        return result;
    }
    for milliseconds in RENAME_WAITS_MS {
        if !result.as_ref().is_err_and(refused_by_windows) {
            return result;
        }
        wait(std::time::Duration::from_millis(milliseconds));
        result = rename();
    }
    result
}

/// Keep the file a save is about to replace as its backup without copying it: a second name for
/// the same file (a hard link) under a temporary name beside it, renamed over the old backup in
/// one step. The target keeps its name at every moment, and a save never writes into a file it
/// replaces (it renames a new one over it), so the backup stays the version it was. `Ok(false)`:
/// this file system refuses links (FAT and exFAT drives, many network shares and synced cloud
/// folders) or the old file could not be flushed first; the caller copies it then, as before. A
/// refused rename fails the save, as it does for a copy.
///
/// What differs from a copy: the backup is the old file itself, so it keeps that file's
/// modification time (the previous save's, where a copy has the time of this save), its owner
/// and its permissions (a copy is given the same permissions), and until the target is replaced
/// the two names share one file.
fn link_backup(path: &Path, expected: Option<&FileStamp>) -> std::io::Result<bool> {
    #[cfg(test)]
    if tests::LINKS_REFUSED.with(std::cell::Cell::get) {
        return Ok(false);
    }
    // Flushed first, as a copy is: data still only in memory would be lost with it in a power cut.
    if open_to_flush(path).and_then(|f| flush(&f)).is_err() {
        return Ok(false);
    }
    let bak_tmp = temp_beside(path, "bak");
    if fs::hard_link(path, &bak_tmp).is_err() {
        return Ok(false);
    }
    if let Err(e) = check_expected(path, expected).and_then(|()| replace_synced(&bak_tmp, &backup_path(path))) {
        // Only the second name this call just made: the old file keeps its own.
        let _ = fs::remove_file(&bak_tmp);
        return Err(e);
    }
    Ok(true)
}

/// Open the file a save replaces so it can be flushed. Windows flushes only a file opened for
/// writing (nothing is written, and it is not truncated); elsewhere reading is enough.
fn open_to_flush(path: &Path) -> std::io::Result<fs::File> {
    OpenOptions::new().read(true).write(cfg!(windows)).open(path)
}

/// Whether `path` is within an XDG document portal (`/run/user/<uid>/doc/*`, `$XDG_RUNTIME_DIR/doc/*`,
/// or `/run/flatpak/doc/*` inside the Flatpak sandbox).
/// The document portal FUSE filesystem exposes only the exact authorized document in its folder
/// and refuses creating temporary files or backups beside it (#23097).
fn is_document_portal(path: &Path) -> bool {
    #[cfg(test)]
    if tests::SIMULATE_PORTAL.with(std::cell::Cell::get) {
        return true;
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR");
    document_portal_subpath(path, runtime.as_deref().map(Path::new)).is_some()
}

#[cfg(unix)]
fn document_portal_subpath<'a>(path: &'a Path, runtime_dir: Option<&Path>) -> Option<&'a Path> {
    if let Some(runtime_dir) = runtime_dir
        && let Ok(relative) = path.strip_prefix(runtime_dir.join("doc"))
    {
        return Some(relative);
    }
    if let Ok(relative) = path.strip_prefix("/run/flatpak/doc") {
        return Some(relative);
    }
    let mut components = path.strip_prefix("/run/user").ok()?.components();
    let uid = components.next()?.as_os_str().to_str()?;
    if uid.is_empty() || !uid.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    components.as_path().strip_prefix("doc").ok()
}

#[cfg(not(unix))]
fn document_portal_subpath<'a>(_path: &'a Path, _runtime_dir: Option<&Path>) -> Option<&'a Path> {
    None
}

#[cfg(all(unix, feature = "test-support"))]
thread_local! {
    static TEST_PORTAL_RUNTIME_DIR: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Use `runtime_dir` for grant-parent checks on this thread while `test` runs.
#[cfg(all(unix, feature = "test-support"))]
pub fn with_test_document_portal_runtime_dir<T>(runtime_dir: &Path, test: impl FnOnce() -> T) -> T {
    struct Restore(Option<PathBuf>);

    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_PORTAL_RUNTIME_DIR.set(self.0.take());
        }
    }

    let _restore = Restore(TEST_PORTAL_RUNTIME_DIR.replace(Some(runtime_dir.to_path_buf())));
    test()
}

/// Whether this is a Document Portal grant's synthetic parent (doc/<id>). A directory
/// grant exposes the real directory one level below that parent. Files created directly
/// in the synthetic parent can appear under temporary names on the host.
pub fn is_document_portal_grant_parent(path: &Path) -> bool {
    #[cfg(unix)]
    {
        #[cfg(feature = "test-support")]
        if let Some(is_grant) =
            TEST_PORTAL_RUNTIME_DIR.with(|runtime| runtime.borrow().as_deref().map(|dir| document_portal_grant_parent(path, Some(dir))))
        {
            return is_grant;
        }
        let runtime = std::env::var_os("XDG_RUNTIME_DIR");
        document_portal_grant_parent(path, runtime.as_deref().map(Path::new))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

#[cfg(unix)]
fn document_portal_grant_parent(path: &Path, runtime_dir: Option<&Path>) -> bool {
    let path = if path.as_os_str().is_empty() { Path::new(".") } else { path };
    let is_grant = |path: &Path| {
        document_portal_subpath(path, runtime_dir).is_some_and(|relative| {
            let mut components = relative.components();
            matches!(components.next(), Some(std::path::Component::Normal(_))) && components.next().is_none()
        })
    };
    is_grant(path) || path.canonicalize().is_ok_and(|resolved| is_grant(&resolved))
}

/// Decide atomically with Cancel that a write in place starts: from here it can't be cancelled.
fn begin_commit() -> std::io::Result<()> {
    if solidcraft_kernel::watch::current().is_some_and(|watch| !watch.begin_commit()) {
        return Err(cancelled_error());
    }
    Ok(())
}

/// Write `bytes` directly to a new file at `path`, for virtual filesystems like the XDG document
/// portal that refuse creating temporary files beside the target (#23097). A file already there is
/// refused, never emptied: [`replace_in_place`] writes over one.
fn write_in_place(path: &Path, bytes: &[u8], report: bool) -> std::io::Result<fs::File> {
    begin_commit()?;
    let mut f = OpenOptions::new().write(true).create_new(true).open(path)?;
    write_chunks(&mut f, bytes, report, Destination::InPlace { written: 0 })?;
    f.set_len(bytes.len() as u64)?;
    flush(&f)?;
    Ok(f)
}

/// Why a file without a backup is not replaced where [`delete_refused`].
const NOT_REPLACEABLE: &str = "Windows does not let you delete or replace files in this folder; save under another name or in another folder";

/// Whether Windows refuses to delete the file at `path`, for good: neither the file nor its folder
/// grants the right. A rename over a file, or of it, needs that right, so no save by rename can go
/// through there, though the file may still be written (#37107). Asked by opening the file for
/// deletion, which deletes nothing. A file another program holds answers with a sharing violation
/// (os error 32) instead, and is left to [`rename_with_retry`].
fn delete_refused(path: &Path) -> bool {
    #[cfg(test)]
    if tests::DELETE_REFUSED.with(std::cell::Cell::get) {
        return path.is_file();
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        /// The `DELETE` access right.
        const DELETE: u32 = 0x0001_0000;
        OpenOptions::new().access_mode(DELETE).open(path).is_err_and(|e| e.raw_os_error() == Some(5))
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

/// How many names (hard links) the open file `f` has.
fn names_of(f: &fs::File) -> std::io::Result<u64> {
    #[cfg(unix)]
    return f.metadata().map(|m| std::os::unix::fs::MetadataExt::nlink(&m));
    #[cfg(windows)]
    return winapi_util::file::information(f).map(|i| i.number_of_links());
    #[cfg(not(any(unix, windows)))]
    f.metadata().map(|_| 1)
}

/// The start of a file being written in place, until the rest of it is on the disk. No design
/// starts so (a container starts with `PK`, JSON with text), so a file that does was torn by a
/// crash or a failed write.
const TORN: [u8; 8] = [0; 8];

/// The first bytes of a zip file.
const ZIP_START: &[u8] = b"PK\x03\x04";

/// The length of a zip file's closing record without its comment.
const ZIP_END: usize = 22;

/// Whether `file` can't be a whole design: it is empty, it starts with [`TORN`] (also what a drive
/// that lost the content leaves), or it is a container that doesn't end with its closing record,
/// which the reader refuses (`solidcraft_format`'s container). Only the ends are read.
fn is_damaged(mut file: impl Read + Seek) -> std::io::Result<bool> {
    let len = file.seek(std::io::SeekFrom::End(0))?;
    file.rewind()?;
    let mut head = Vec::new();
    file.by_ref().take(TORN.len() as u64).read_to_end(&mut head)?;
    // Nothing at all, or a container cut off within its first four bytes.
    if ZIP_START.starts_with(&head) || head == TORN {
        return Ok(true);
    }
    if !head.starts_with(ZIP_START) {
        return Ok(false);
    }
    // The record and the longest comment it takes.
    let most = (ZIP_END + usize::from(u16::MAX)) as u64;
    file.seek(std::io::SeekFrom::Start(len.saturating_sub(most)))?;
    let mut tail = Vec::new();
    file.take(most).read_to_end(&mut tail)?;
    let end = tail.windows(4).rposition(|w| w == b"PK\x05\x06").and_then(|at| tail.get(at..)).unwrap_or_default();
    let comment = end.get(20..ZIP_END).map(|n| n.iter().rev().fold(0, |sum, b| sum * 256 + usize::from(*b)));
    Ok(comment.is_none_or(|comment| end.len() != ZIP_END + comment))
}

/// Whether a save over `path`, which holds `now`, leaves its backup `bak` as it is: the file is damaged
/// and the backup is not, so the backup may be the only good version left. A file that can't be
/// read isn't said to be damaged.
fn keeps_backup(path: &Path, bak: &Path, now: impl Read + Seek) -> bool {
    let keeps = bak.is_file() && is_damaged(now).unwrap_or(false) && !fs::File::open(bak).and_then(is_damaged).unwrap_or(false);
    if keeps {
        log::warn!("{} is damaged: saving over it leaves its backup {} as it is", path.display(), bak.display());
    }
    keeps
}

/// Save over a file that can be written but not replaced by a rename: it can't be deleted
/// ([`delete_refused`]), or it is in the document portal. The old version is whole and flushed in
/// `bak` before the file changes (or, if it is damaged, the backup there already is the good one,
/// [`keeps_backup`]), so a crash at any moment leaves one of the two whole; a write that fails puts
/// the old content back. The file is opened first, so a save it refuses leaves the backup as it
/// was, and no temporary file is made, as that might not go again either.
/// `bak`: `None` for a file without a backup (an export), which only a failed write puts back.
fn replace_in_place(path: &Path, bytes: &[u8], bak: Option<&Path>, stop: Option<Step>, expected: Option<&FileStamp>) -> std::io::Result<fs::File> {
    // A program that shares neither writing nor deleting: say so, as for a refused rename.
    let held = |e: std::io::Error| if e.raw_os_error() == Some(32) { explain_refusal(e, true, false) } else { e };
    let mut opened = None;
    let open = || OpenOptions::new().read(true).write(true).open(path).map(|f| opened = Some(f));
    rename_with_retry(open, cfg!(windows), std::thread::sleep).map_err(held)?;
    let Some(mut f) = opened else { return Err(std::io::ErrorKind::NotFound.into()) };
    let mut old = Vec::new();
    f.read_to_end(&mut old)?;
    check_expected(path, expected)?;
    // The last moment Cancel stops it: nothing has changed yet.
    begin_commit()?;
    // A torn file never replaces the backup: that holds the last whole version. Nor does an empty
    // one, which is no version: a file chooser can make it, or a stopped save of an older release.
    // Nor does any other damaged one, where the backup is whole.
    let whole = !old.is_empty() && !old.starts_with(&TORN);
    if let Some(bak) = bak.filter(|bak| whole && !keeps_backup(path, bak, std::io::Cursor::new(&old))) {
        back_up_in_place(bak, &old)?;
    }
    if stop == Some(Step::BackupWritten) {
        return Ok(f);
    }
    // Asked again: writing and flushing the whole backup can take a while.
    check_expected(path, expected)?;
    if let Err(e) = overwrite(&mut f, bytes, true) {
        return Err(match (overwrite(&mut f, &old, false), bak) {
            (Ok(()), _) => e,
            (Err(_), Some(bak)) if bak.is_file() => std::io::Error::new(e.kind(), format!("{e}; the previous version is kept in {}", bak.display())),
            (Err(_), _) => std::io::Error::new(e.kind(), format!("{e}; the file is incomplete")),
        });
    }
    Ok(f)
}

/// [`portal_backup_path`], with its folder made. Only the user may read what is in the folder: the
/// design it copies may be private.
fn portal_backup_folder(path: &Path) -> std::io::Result<PathBuf> {
    let no_place = |why: String| std::io::Error::other(format!("no backup of the previous version can be kept, so the file was not changed: {why}"));
    let bak = portal_backup_path(path).ok_or_else(|| no_place("the app's data folder was not found".into()))?;
    if let Some(folder) = bak.parent() {
        let mut directory = fs::DirBuilder::new();
        directory.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            directory.mode(0o700);
        }
        directory.create(folder).map_err(|e| no_place(format!("{}: {e}", folder.display())))?;
    }
    Ok(bak)
}

/// Write `old`, what the saved file holds, to its backup `bak` without a rename: a new file, or
/// over the backup already there.
fn back_up_in_place(bak: &Path, old: &[u8]) -> std::io::Result<()> {
    let refuse = |why: &str| Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("the backup {} {why}", bak.display())));
    match fs::symlink_metadata(bak) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return write_synced(bak, old, false, None).map(drop),
        Err(e) => return Err(e),
        // Never through a link, to a file elsewhere.
        Ok(m) if !m.is_file() => return refuse("is not a regular file"),
        Ok(_) => {}
    }
    let mut f = OpenOptions::new().write(true).open(bak)?;
    // Writing a file writes it under all its names. One may be the design itself: a save by rename
    // that stopped between its two steps leaves the backup as a second name for it.
    if names_of(&f)? > 1 {
        return refuse("is a hard link that shares its content with another file; save under another name");
    }
    overwrite(&mut f, old, false)
}

/// Replace the content of the open file `f` with `bytes` and flush it. The file starts with
/// [`TORN`] from before anything else changes until the rest is on the disk, so one left part way
/// is known.
fn overwrite(f: &mut fs::File, bytes: &[u8], report: bool) -> std::io::Result<()> {
    let head = bytes.get(..TORN.len()).unwrap_or(bytes);
    f.rewind()?;
    f.write_all(&TORN)?;
    flush(f)?;
    // The whole space at once: a full drive refuses it before the rest of the old content goes.
    f.set_len(bytes.len().max(TORN.len()) as u64)?;
    write_chunks(f, bytes, report, Destination::InPlace { written: TORN.len() })?;
    flush(f)?;
    f.rewind()?;
    f.write_all(head)?;
    f.set_len(bytes.len() as u64)?;
    flush(f)
}

/// `expected`: the version the save may replace (`None`: any). It is checked before the backup is
/// replaced, so a save refused there leaves that as it was too, and again right before the file is.
/// A save refused by that last check has already renewed the backup. The older one is not put back:
/// the other program may be another SolidCraft, which has just made its own.
fn write_steps(
    path: &Path,
    bytes: &[u8],
    backup: bool,
    stop: Option<Step>,
    expected: Option<&FileStamp>,
    written: impl FnOnce(&fs::File),
) -> std::io::Result<()> {
    if is_document_portal(path) {
        check_expected(path, expected)?;
        if !path.is_file() {
            return write_in_place(path, bytes, true).map(|file| written(&file));
        }
        // Never write over the only copy: without a place for the backup, the save is refused.
        let bak = if backup { Some(portal_backup_folder(path)?) } else { None };
        return replace_in_place(path, bytes, bak.as_deref(), stop, expected).map(|file| written(&file));
    }
    let permissions = fs::metadata(path).ok().filter(|m| m.is_file()).map(|m| m.permissions());
    // Windows never replaces a read-only file (Unix does). Refused before anything is written, so
    // the backup is not refreshed (or made read-only) by a save that can't go through.
    if cfg!(windows) && permissions.as_ref().is_some_and(fs::Permissions::readonly) {
        return Err(explain_refusal(std::io::Error::from_raw_os_error(5), true, true));
    }
    if permissions.is_some() && delete_refused(path) {
        // Without a backup a crash part way would lose both versions, so the file stays as it is.
        if !backup {
            return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, NOT_REPLACEABLE));
        }
        return replace_in_place(path, bytes, Some(&backup_path(path)), stop, expected).map(|file| written(&file));
    }
    let tmp = temp_beside(path, "new");
    if let Err(e) =
        write_synced(&tmp, bytes, true, permissions.as_ref()).map(|file| written(&file)).and_then(|_| keep_permissions(&permissions, &tmp))
    {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if stop == Some(Step::TempWritten) {
        return Ok(());
    }
    // The temp file is written; nothing has been replaced yet. The write's flush can take a while
    // on a slow disk, so Cancel gets its last check here, before the backup (and the target) go:
    // a cancelled save refreshes neither.
    if cancelled() {
        let _ = fs::remove_file(&tmp);
        return Err(cancelled_error());
    }
    // A damaged file never replaces a good backup.
    let backup = backup && !(path.is_file() && fs::File::open(path).is_ok_and(|now| keeps_backup(path, &backup_path(path), now)));
    let linked = if backup && path.is_file() { link_backup(path, expected) } else { Ok(false) };
    let linked = match linked {
        Ok(linked) => linked,
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
    };
    if backup && !linked && path.is_file() {
        // Copy (not move) the old file, so the target exists at every moment.
        let old = fs::read(path);
        let bak_tmp = temp_beside(path, "bak");
        // The last moment Cancel stops it: nothing has been replaced yet.
        let r = old
            .and_then(|old| write_synced(&bak_tmp, &old, false, permissions.as_ref()))
            .map(drop)
            .and_then(|_| keep_permissions(&permissions, &bak_tmp))
            .and_then(|_| if cancelled() { Err(cancelled_error()) } else { Ok(()) })
            .and_then(|_| check_expected(path, expected))
            .and_then(|_| replace_synced(&bak_tmp, &backup_path(path)));
        if let Err(e) = r {
            let _ = fs::remove_file(&bak_tmp);
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
    }
    if stop == Some(Step::BackupWritten) {
        return Ok(());
    }
    // Without a backup to keep, the last moment Cancel stops it; once the backup is replaced the
    // save goes through to the end.
    if !(backup && path.is_file()) && cancelled() {
        let _ = fs::remove_file(&tmp);
        return Err(cancelled_error());
    }
    if let Err(e) = replace_expected(&tmp, path, expected) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    sync_dir(path);
    remove_old_temps(path);
    Ok(())
}

/// Temporary files of saves that crashed part way (a minute old or more) go.
fn remove_old_temps(path: &Path) {
    for t in temps_beside(path) {
        if fs::symlink_metadata(&t).and_then(|m| m.modified()).ok().and_then(|m| m.elapsed().ok()).is_some_and(|age| age.as_secs() >= 60) {
            let _ = fs::remove_file(t);
        }
    }
}

/// What every [`WriteDenied`] message says, so a caller holding only the text can tell a refused
/// save from any other failure.
pub const WRITE_DENIED: &str = "it is read-only or you don't have permission";

/// A save the file or its folder refuses: no permission to write there. It travels
/// inside an `io::Error` of kind `PermissionDenied`, so a caller can tell it from any other
/// failure and show its message as it is (it already names the file).
#[derive(Debug)]
pub struct WriteDenied {
    path: PathBuf,
}

impl std::fmt::Display for WriteDenied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "can't write {}: {WRITE_DENIED}", self.path.display())
    }
}

impl std::error::Error for WriteDenied {}

/// Whether `error` is a [`WriteDenied`].
pub fn is_write_denied(error: &std::io::Error) -> bool {
    error.get_ref().is_some_and(|inner| inner.is::<WriteDenied>())
}

/// The file a design's save was about to replace is not the version the save expected. It travels
/// inside an `io::Error`, as [`WriteDenied`] does.
#[derive(Debug, thiserror::Error)]
#[error("the file was changed by another program or computer while it was being saved")]
struct ChangedOnDisk;

/// Whether `error` is a save refused because the file is no longer the version it expected.
pub fn is_changed_on_disk(error: &std::io::Error) -> bool {
    error.get_ref().is_some_and(|inner| inner.is::<ChangedOnDisk>())
}

/// Refuse to go on when `path` is no longer the file stamped `expected` (`None`: any file will do).
fn check_expected(path: &Path, expected: Option<&FileStamp>) -> std::io::Result<()> {
    match expected {
        Some(known) if path_changed_since(path, known) => Err(std::io::Error::other(ChangedOnDisk)),
        _ => Ok(()),
    }
}

/// A failed write to a name Windows keeps for a device (`NUL`, `COM1:`) says so, before the
/// system's own words, which speak of another disk drive. Not for `NUL.step`: Windows 11 writes
/// an ordinary file of that name, so its save failed for another reason.
fn explain_device(error: std::io::Error, path: &Path, windows: bool) -> std::io::Error {
    let text = path.to_string_lossy();
    let name = text.rsplit(['/', '\\']).next().unwrap_or("");
    let plain_file = name.contains('.') && !name.contains(':');
    if !windows || plain_file || !crate::vfs::device_name(name) {
        return error;
    }
    std::io::Error::new(error.kind(), format!("Windows keeps the name `{name}` for a device: give the file another name ({error})"))
}

/// The bare "Permission denied (os error 13)" of a refused save becomes a [`WriteDenied`] naming
/// the file. A refusal already explained (the Windows one) and any other error stay as they are.
fn explain_denied(error: std::io::Error, path: &Path) -> std::io::Error {
    let error = explain_device(error, path, cfg!(windows));
    if error.kind() == std::io::ErrorKind::PermissionDenied && error.raw_os_error().is_some() {
        log::debug!("save of {} refused: {error}", path.display());
        return std::io::Error::new(std::io::ErrorKind::PermissionDenied, WriteDenied { path: path.to_path_buf() });
    }
    error
}

/// Write `bytes` to `path` atomically; with `backup`, the file being replaced is kept as
/// `<path>.bak` first, unless it is damaged and the backup there isn't. A symbolic link at `path` is followed (the file it points to is replaced,
/// the link stays), and the file keeps the permissions it had. The app's own folders (autosave,
/// crash reports) write through this without a [`crate::vfs::PathScope`]; a command writing a
/// path it was given calls [`crate::vfs::check`] first, which judges where the link leads.
pub fn write_atomic(path: &Path, bytes: &[u8], backup: bool) -> std::io::Result<()> {
    write_atomic_with(path, bytes, backup, None, |_| {})
}

/// Whether `path` is a file marked read-only on disk: no write permission for anyone on Unix, the
/// read-only attribute on Windows. Never in the browser, where the host stores files.
pub fn is_read_only_on_disk(path: &Path) -> bool {
    !cfg!(target_arch = "wasm32") && fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().readonly())
}

/// Save a design with its backup. Capture the stamp of the file just written, before another
/// writer can replace the destination. A browser design has no disk stamp.
///
/// `expected`: the version of the file this save may replace. If something else wrote the file
/// since, even while `bytes` were being made or written, nothing is replaced and the error is one
/// [`is_changed_on_disk`] knows. `None` replaces whatever is there.
pub fn write_design_atomic(path: &Path, bytes: &[u8], expected: Option<&FileStamp>) -> std::io::Result<Option<FileStamp>> {
    write_expected_atomic(path, bytes, true, expected)
}

/// [`write_design_atomic`], with a `backup` or without.
pub fn write_expected_atomic(path: &Path, bytes: &[u8], backup: bool, expected: Option<&FileStamp>) -> std::io::Result<Option<FileStamp>> {
    let mut stamp = None;
    write_atomic_with(path, bytes, backup, expected, |file| stamp = FileStamp::from_file(file))?;
    Ok(stamp.map(|s| s.with_bytes(bytes)))
}

fn write_atomic_with(path: &Path, bytes: &[u8], backup: bool, expected: Option<&FileStamp>, written: impl FnOnce(&fs::File)) -> std::io::Result<()> {
    // In the browser the host stores files (one write is already atomic there).
    if cfg!(target_arch = "wasm32") {
        let _ = backup;
        return crate::vfs::write(&path.to_string_lossy(), bytes);
    }
    // A folder the active scope may only read is never written, by any writer (a plugin's
    // read-only grant); the caller's own check judges every other path.
    crate::vfs::check_not_read_only(&path.to_string_lossy())?;
    atomic_write_path(path).and_then(|target| write_steps(&target, bytes, backup, None, expected, written)).map_err(|e| explain_denied(e, path))
}

/// Write validated relative files into a folder. Every file is written through the atomic
/// writer in a private staging directory beside the target. Existing files are hard-linked
/// (or copied where links are unavailable), so replacing a staged file never alters the old
/// one. Only after every write succeeds is the completed directory moved into place.
/// Existing links and special files are refused; unrelated regular files are preserved.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_files_atomic(path: &Path, files: &[crate::safe_zip::File], overwrite: bool) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    crate::vfs::check(&path.to_string_lossy())?;
    crate::vfs::check_not_read_only(&path.to_string_lossy())?;
    for file in files {
        crate::safe_zip::checked_path(&file.path).map_err(|e| Error::new(ErrorKind::InvalidInput, e))?;
        crate::vfs::check_new(&path.join(&file.path).to_string_lossy())?;
    }
    let existing = match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => true,
        Ok(_) => return Err(Error::new(ErrorKind::InvalidInput, "the export target is not a regular folder")),
        Err(e) if e.kind() == ErrorKind::NotFound => false,
        Err(e) => return Err(e),
    };
    // A guard owns only a directory created by this call, including on an early return.
    struct Staging(PathBuf);
    impl Drop for Staging {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let staging_path = temp_beside(path, "files");
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut directory = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        directory.mode(0o700);
    }
    directory.create(&staging_path)?;
    let staging = Staging(staging_path);
    let staged_from = if existing { stage_existing(path, &staging.0)? } else { Vec::new() };
    for file in files {
        if cancelled() {
            return Err(cancelled_error());
        }
        let target = staging.0.join(&file.path);
        if !overwrite && fs::symlink_metadata(&target).is_ok() {
            return Err(Error::new(ErrorKind::AlreadyExists, format!("{} already exists; pass overwrite: true to replace it", file.path)));
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        write_atomic_no_follow(&target, &file.bytes)?;
    }
    #[cfg(test)]
    tests::after_staging();
    if cancelled() {
        return Err(cancelled_error());
    }
    if existing {
        let old = temp_beside(path, "previous");
        // Never replace a sibling left by another operation.
        if fs::symlink_metadata(&old).is_ok() {
            return Err(Error::new(ErrorKind::AlreadyExists, "the export backup folder already exists"));
        }
        fs::rename(path, &old)?;
        // Put the old folder back, naming both failures if that fails too.
        let restore = |error: Error| match fs::rename(&old, path) {
            Ok(()) => error,
            Err(restore) => Error::new(restore.kind(), format!("{error}; restoring {} failed: {restore}", old.display())),
        };
        // Something saved into the folder after it was copied is not in the staged copy. The
        // folder is now out of reach of other writers, so check it is what was copied: if not,
        // put it back untouched rather than publish the stale copy over it.
        match seen_in(&old) {
            Ok(now) if now == staged_from => {}
            Ok(_) => {
                return Err(restore(Error::other("the folder changed while the export was being prepared; nothing was replaced, export again")));
            }
            Err(error) => return Err(restore(error)),
        }
        if let Err(error) = fs::rename(&staging.0, path) {
            return Err(restore(error));
        }
        // All new bytes are committed; backup cleanup cannot turn a successful export into a
        // reported write failure. The old directory contains no links or special files.
        let _ = fs::remove_dir_all(old);
    } else {
        fs::rename(&staging.0, path)?;
    }
    sync_dir(path);
    Ok(())
}

/// What was seen of one entry: its path, size, modification time and staged content digest.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Seen {
    path: PathBuf,
    len: u64,
    modified: Option<std::time::SystemTime>,
    digest: Option<[u8; 32]>,
}

/// Hash file bytes with fixed memory, including cancellation checks for large files.
pub(crate) fn content_digest(mut file: impl std::io::Read) -> std::io::Result<[u8; 32]> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        if cancelled() {
            return Err(cancelled_error());
        }
        let count = match file.read(&mut buffer) {
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if count == 0 {
            return Ok(hash.finalize().into());
        }
        hash.update(&buffer[..count]);
    }
}

/// Visit every entry below `source` without following links, with bounded traversal and stack
/// use, as `(folder relative to source, entry)`. A link or special file is refused.
#[cfg(not(target_arch = "wasm32"))]
fn walk(source: &Path, mut each: impl FnMut(&Path, &fs::DirEntry, bool) -> std::io::Result<()>) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    let mut pending = vec![(source.to_path_buf(), PathBuf::new())];
    let mut count = 0usize;
    while let Some((folder, relative)) = pending.pop() {
        for entry in fs::read_dir(&folder)? {
            if cancelled() {
                return Err(cancelled_error());
            }
            count += 1;
            // A 10,000-file export can also create up to 64 parent folders per path.
            if count > 650_000 {
                return Err(Error::new(ErrorKind::InvalidInput, "the destination folder has more than 650,000 entries"));
            }
            let entry = entry?;
            let kind = entry.file_type()?;
            if !kind.is_dir() && !kind.is_file() {
                return Err(Error::new(ErrorKind::InvalidInput, "the destination folder contains a link or special file"));
            }
            each(&relative, &entry, kind.is_dir())?;
            if kind.is_dir() {
                pending.push((entry.path(), relative.join(entry.file_name())));
            }
        }
    }
    Ok(())
}

/// Copy the directory structure of `source` into the empty `destination`, and return what was
/// seen of it (sorted), so a change made meanwhile can be told.
#[cfg(not(target_arch = "wasm32"))]
fn stage_existing(source: &Path, destination: &Path) -> std::io::Result<Vec<Seen>> {
    copy_permissions(destination, &fs::metadata(source)?.permissions())?;
    let mut seen = Vec::new();
    walk(source, |relative, entry, directory| {
        let target = destination.join(relative).join(entry.file_name());
        let meta = entry.metadata()?;
        if directory {
            fs::create_dir(&target)?;
            copy_permissions(&target, &meta.permissions())?;
        } else if fs::hard_link(entry.path(), &target).is_err() {
            fs::copy(entry.path(), &target)?;
        }
        seen.push(Seen {
            path: relative.join(entry.file_name()),
            len: if directory { 0 } else { meta.len() },
            modified: meta.modified().ok().filter(|_| !directory),
            // Hash the bytes actually staged, including the copy fallback.
            digest: if directory { None } else { Some(content_digest(fs::File::open(&target)?)?) },
        });
        Ok(())
    })?;
    seen.sort();
    Ok(seen)
}

/// What is in the folder `root` now, in the form [`stage_existing`] returns it.
#[cfg(not(target_arch = "wasm32"))]
fn seen_in(root: &Path) -> std::io::Result<Vec<Seen>> {
    let mut seen = Vec::new();
    walk(root, |relative, entry, directory| {
        let meta = entry.metadata()?;
        seen.push(Seen {
            path: relative.join(entry.file_name()),
            len: if directory { 0 } else { meta.len() },
            modified: meta.modified().ok().filter(|_| !directory),
            digest: if directory { None } else { Some(content_digest(fs::File::open(entry.path())?)?) },
        });
        Ok(())
    })?;
    seen.sort();
    Ok(seen)
}

/// Give `path` the permissions of the folder it copies. A share that refuses a permission change
/// (EPERM, or not supported) keeps its own, as saving a file there does.
#[cfg(not(target_arch = "wasm32"))]
fn copy_permissions(path: &Path, permissions: &fs::Permissions) -> std::io::Result<()> {
    match set_path_permissions(path, permissions) {
        Err(e) if refused_by_the_drive(&e) => {
            log::debug!("ignoring permission copy refused by filesystem: {e}");
            Ok(())
        }
        result => result,
    }
}

/// Write `bytes` to the file named `path` itself, atomically: a link at `path` is never followed,
/// and what it points to is never touched. Anything there that isn't a regular file is refused. For
/// the app's own small files beside a design, which never live anywhere else.
pub fn write_atomic_no_follow(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_no_follow_if(path, bytes, || Ok(()))
}

/// [`write_atomic_no_follow`] that asks `still` once the new content is written and flushed beside
/// `path`, just before it takes the name: an error from `still` leaves `path` as it is. For a
/// change that must find the file as it was read, checked as late as the write allows.
pub(crate) fn write_atomic_no_follow_if(path: &Path, bytes: &[u8], still: impl FnOnce() -> std::io::Result<()>) -> std::io::Result<()> {
    write_atomic_no_follow_mode(path, bytes, still, false)
}

/// [`write_atomic_no_follow`] for a file only its owner may read: on Unix the new file is created
/// `0600` (the mode is given at creation, not set after the write, and the umask never widens it),
/// whatever the file it replaces had. Elsewhere it is the same as [`write_atomic_no_follow`]. For
/// the app's own caches of a user's designs.
pub fn write_atomic_no_follow_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_no_follow_mode(path, bytes, || Ok(()), true)
}

fn write_atomic_no_follow_mode(path: &Path, bytes: &[u8], still: impl FnOnce() -> std::io::Result<()>, private: bool) -> std::io::Result<()> {
    if cfg!(target_arch = "wasm32") {
        still()?;
        return crate::vfs::write(&path.to_string_lossy(), bytes);
    }
    crate::vfs::check_not_read_only(&path.to_string_lossy())?;
    let there = fs::symlink_metadata(path).ok();
    if there.as_ref().is_some_and(|m| !m.is_file()) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("{}: not a regular file", path.display())));
    }
    let tmp = temp_beside(path, "new");
    let permissions = there.map(|m| m.permissions());
    #[cfg(unix)]
    let permissions = if private {
        use std::os::unix::fs::PermissionsExt;
        Some(fs::Permissions::from_mode(0o600))
    } else {
        permissions
    };
    #[cfg(not(unix))]
    let _ = private;
    if let Err(e) = write_synced(&tmp, bytes, false, permissions.as_ref()).map(drop).and_then(|_| keep_permissions(&permissions, &tmp)) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    #[cfg(test)]
    meanwhile::write(path);
    // A rename replaces the name itself, so a link put there since the check above goes, and the
    // file it pointed to stays as it was.
    if let Err(e) = still().and_then(|()| replace_synced(&tmp, path)) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    sync_dir(path);
    remove_old_temps(path);
    Ok(())
}

/// Publish a complete new file without replacing an existing destination, even if another
/// writer creates it after this call starts. The whole file is written beside it, then moved to
/// the name in one step that fails if anything has the name, so the name only ever holds the whole
/// file. Only a drive without that step (`refused_by_the_drive`) gets the file written in place
/// with `create_new`: it still never replaces or follows anything at the name, but a crash part way
/// can leave a short file there. Any other refusal is reported, after the waits a save gives a file
/// another program holds on Windows.
pub fn create_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if cfg!(target_arch = "wasm32") {
        let name = path.to_string_lossy();
        if crate::vfs::exists(&name) {
            return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "destination already exists"));
        }
        return crate::vfs::write(&name, bytes);
    }
    crate::vfs::check_not_read_only(&path.to_string_lossy())?;
    if is_document_portal(path) {
        // A selected-sheet export creates each file exclusively. It must finish an open
        // file, but cancellation still applies to the remaining sheets in the same job.
        // Never put the whole batch into the irreversible replacement state.
        if cancelled() {
            return Err(cancelled_error());
        }
        let mut f = OpenOptions::new().write(true).create_new(true).open(path)?;
        write_chunks(&mut f, bytes, false, Destination::InPlace { written: 0 })?;
        return flush(&f);
    }
    let tmp = temp_beside(path, "create");
    write_synced(&tmp, bytes, false, None)?;
    // From here the temporary file is the rename's: moved to the name, or removed when refused.
    let result = match rename_no_replace(&tmp, path) {
        // Written at the name itself; `create_new` refuses a file, folder or link already there.
        Err(e) if refused_by_the_drive(&e) => write_synced(path, bytes, false, None).map(drop),
        published => published.map_err(|e| explain_refusal(e, cfg!(windows), false)),
    };
    if result.is_ok() {
        sync_dir(path);
    }
    result
}

/// Move the file at `from` to the name `to`, never replacing anything there: a second name for the
/// file (a hard link, which fails if `to` is taken, as [`link_backup`] makes one), then `from` goes.
/// Not tempfile's rename: on Windows it resets the file's attributes first, and marks it temporary
/// when refused. A stop between the two steps leaves both names, never neither. A drive without
/// links (`refused_by_the_drive`) gets a copy published with [`create_atomic`]. Either way `from`
/// goes only while it still holds what `to` holds: a file another program put at `from` meanwhile
/// stays, with both names kept, and the move is refused. If `from` can't go, `to` goes again and
/// the move is refused.
pub(crate) fn move_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    if cfg!(target_arch = "wasm32") {
        // The browser's store is one map on one thread: the check, read, write and remove can't interleave.
        let (from, to) = (from.to_string_lossy(), to.to_string_lossy());
        if crate::vfs::exists(&to) {
            return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "destination already exists"));
        }
        let bytes = crate::vfs::read(&from, usize::MAX)?;
        crate::vfs::write(&to, &bytes)?;
        return crate::vfs::remove(&from);
    }
    crate::vfs::check_not_read_only(&from.to_string_lossy())?;
    crate::vfs::check_not_read_only(&to.to_string_lossy())?;
    // Windows keeps a read-only file where it is (its other name would be read-only too): refused before any step.
    if cfg!(windows) && fs::metadata(from).is_ok_and(|m| m.permissions().readonly()) {
        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, format!("{}: the file is read-only", from.display())));
    }
    match hard_link(from, to) {
        Err(e) if refused_by_the_drive(&e) => create_atomic(to, &fs::read(from)?)?,
        linked => linked?,
    }
    #[cfg(test)]
    meanwhile::write(from);
    if fs::read(from)? != fs::read(to)? {
        return Err(std::io::Error::other("the file changed while it was moved; both copies were kept"));
    }
    // Windows refuses the removal while another program holds the file, as it refuses a save's rename.
    if let Err(e) = rename_with_retry(|| fs::remove_file(from), cfg!(windows), std::thread::sleep) {
        let _ = fs::remove_file(to);
        return Err(e);
    }
    sync_dir(to);
    sync_dir(from);
    Ok(())
}

/// [`fs::hard_link`]; tests can make the drive refuse links, as a FAT drive does.
fn hard_link(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    if tests::LINKS_REFUSED.with(std::cell::Cell::get) {
        return Err(std::io::ErrorKind::Unsupported.into());
    }
    fs::hard_link(from, to)
}

/// Whether `error` says the drive lacks the step itself (the no-replace rename, or the hard link
/// tempfile tries where the system lacks the rename's flag), not that it refuses this file now: the
/// system's "not supported" (`Unsupported`: ENOSYS), EOPNOTSUPP or ENOTSUP, Windows'
/// ERROR_NOT_SUPPORTED, ENOTTY from a FUSE bridge without the call, and os error 1 (EPERM from Linux's `link` on a file system without links,
/// ERROR_INVALID_FUNCTION from a Windows share without the call). A held file, a missing folder or a
/// full or read-only drive are not.
fn refused_by_the_drive(error: &std::io::Error) -> bool {
    // EOPNOTSUPP on Linux and Android; ENOTSUP on Apple systems and the BSDs; ERROR_NOT_SUPPORTED.
    const NOT_SUPPORTED: i32 = if cfg!(any(target_os = "linux", target_os = "android")) {
        95
    } else if cfg!(unix) {
        45
    } else {
        50
    };
    // ENOTTY ("Inappropriate ioctl for device", 25 on every Unix): a FUSE bridge to a network share
    // without the call, such as KDE's kio-fuse (#25302). On Windows 25 is a seek error.
    let not_a_tty = cfg!(unix) && error.raw_os_error() == Some(25);
    not_a_tty || error.kind() == std::io::ErrorKind::Unsupported || matches!(error.raw_os_error(), Some(1 | NOT_SUPPORTED))
}

/// Give `tmp` the name `path` in one step that fails if anything has the name: tempfile's
/// no-replace rename (`MoveFileExW` without replacing on Windows, `renameat2(RENAME_NOREPLACE)` on
/// Linux and Android, `renameatx_np(RENAME_EXCL)` on Apple systems, a hard link where those are
/// missing). A rename needs no hard link, so exFAT, FAT32 and ReFS drives take it (#16243). A
/// rename Windows refuses while another program holds the file is tried again, as a save's is
/// ([`rename_with_retry`]). The temporary file is moved, or removed when the rename is refused (the
/// last refusal's `TempPath` is dropped).
#[cfg(not(target_arch = "wasm32"))]
fn rename_no_replace(tmp: &Path, path: &Path) -> std::io::Result<()> {
    let mut pending = Some(tempfile::TempPath::try_from_path(tmp).inspect_err(|_| {
        let _ = fs::remove_file(tmp);
    })?);
    // A refused attempt hands the temporary file back, so the next one can try again.
    let attempt = || -> std::io::Result<()> {
        let Some(tmp) = pending.take() else { return Err(std::io::ErrorKind::NotFound.into()) };
        #[cfg(test)]
        if let Some(e) = tests::no_replace_fails() {
            pending = Some(tmp);
            return Err(e);
        }
        tmp.persist_noclobber(path).map_err(|refused| {
            pending = Some(refused.path);
            refused.error
        })
    };
    rename_with_retry(attempt, cfg!(windows), std::thread::sleep)
}

/// The browser's host stores files itself; [`create_atomic`] never gets here.
#[cfg(target_arch = "wasm32")]
fn rename_no_replace(tmp: &Path, _: &Path) -> std::io::Result<()> {
    let _ = fs::remove_file(tmp);
    Err(std::io::ErrorKind::Unsupported.into())
}

/// Leftover temporary files of saves that never finished (a crash part way), next to `path`
/// (next to the file a link at `path` points to, where a save puts them).
pub fn stale_temps(path: &Path) -> Vec<PathBuf> {
    temps_beside(&resolve_links(path).unwrap_or_else(|_| path.to_path_buf()))
}

/// The leftover temporary files of the file named `path` itself.
fn temps_beside(path: &Path) -> Vec<PathBuf> {
    let Some(name) = path.file_name().map(|n| n.to_string_lossy().to_string()) else { return Vec::new() };
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    // A long name's temporary files from before they were cut repeat the whole of it.
    let prefixes = [format!(".{}.", temp_stem(&name)), format!(".{name}.")];
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .is_some_and(|n| prefixes.iter().any(|prefix| n.starts_with(prefix)) && n.ends_with(".tmp"))
        })
        .collect()
}

/// Tests: another program's write to a file, just before a write's last step takes or frees the
/// name (the rename over it, or a move's removal of the old name).
#[cfg(test)]
pub(crate) mod meanwhile {
    use std::path::Path;

    thread_local! {
        static WRITER: std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
    }

    /// The next last step on this thread runs `writer` on its file first, once.
    pub(crate) fn before_the_last_step(writer: fn(&Path)) {
        WRITER.with(|w| w.set(Some(writer)));
    }

    pub(super) fn write(path: &Path) {
        if let Some(writer) = WRITER.with(std::cell::Cell::take) {
            writer(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// This thread's saves find hard links refused ([`link_backup`]), as on a FAT drive: the
        /// backup is copied, exactly as it is there.
        pub(super) static LINKS_REFUSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// This thread's permission sets fail with EPERM, as on an SMB or gvfs mount without unix extensions (#20552).
        pub(super) static CHMOD_REFUSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// This thread's saves simulate an XDG document portal path (#23097).
        pub(super) static SIMULATE_PORTAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// This thread's writes in place fail as on a full drive, once the file's old content is going.
        static IN_PLACE_WRITE_FAILS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// This thread's saves find deleting refused, as in a Windows folder that lets files be written only (#37107).
        pub(super) static DELETE_REFUSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// A file this thread's folder export saves into the folder just after copying it, as another program would.
        pub(super) static LATE_FILE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
        /// Replace an existing file with equal-length bytes and preserve its modification time.
        static REPLACED_FILE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
        /// This thread's no-replace renames ([`create_atomic`]) fail this many times in a row, with
        /// this error, before the drive is asked: as on a drive that takes neither the rename nor a
        /// hard link, or while another program holds the new file. Set with [`fail_no_replace`].
        static NO_REPLACE_FAILS: std::cell::Cell<(u32, fn() -> std::io::Error)> =
            const { std::cell::Cell::new((0, drive_refuses as fn() -> std::io::Error)) };
    }

    /// The next `times` no-replace renames on this thread fail with `error` (`u32::MAX`: all of them).
    fn fail_no_replace(times: u32, error: fn() -> std::io::Error) {
        NO_REPLACE_FAILS.with(|f| f.set((times, error)));
    }

    /// The hook [`write_chunks`] calls before it writes a piece of a file in place.
    pub(super) fn in_place_write_fails() -> std::io::Result<()> {
        if IN_PLACE_WRITE_FAILS.with(std::cell::Cell::get) { Err(std::io::ErrorKind::StorageFull.into()) } else { Ok(()) }
    }

    /// The data folder of saves to the simulated portal: never the user's own.
    pub(super) fn test_data_dir() -> PathBuf {
        std::env::temp_dir().join(format!("solidcraft-safe-write-data-{}", std::process::id()))
    }

    /// `test` with this thread's files in a simulated document portal.
    fn in_portal<T>(test: impl FnOnce() -> T) -> T {
        SIMULATE_PORTAL.with(|p| p.set(true));
        let result = test();
        SIMULATE_PORTAL.with(|p| p.set(false));
        result
    }

    /// The hook's next failure, while any are left.
    pub(super) fn no_replace_fails() -> Option<std::io::Error> {
        NO_REPLACE_FAILS.with(|f| {
            let (times, error) = f.get();
            (times > 0).then(|| {
                f.set((times - 1, error));
                error()
            })
        })
    }

    /// The hook [`write_files_atomic`] calls after copying the folder.
    pub(super) fn after_staging() {
        if let Some(path) = REPLACED_FILE.with(|p| p.borrow_mut().take()) {
            let modified = fs::metadata(&path).unwrap().modified().unwrap();
            write_atomic_no_follow(&path, b"late").unwrap();
            fs::File::options().write(true).open(path).unwrap().set_modified(modified).unwrap();
        }
        if let Some(late) = LATE_FILE.with(|l| l.borrow_mut().take()) {
            fs::write(late, b"late").unwrap();
        }
    }

    /// What a drive that takes neither a no-replace rename nor a hard link answers.
    fn drive_refuses() -> std::io::Error {
        std::io::Error::new(std::io::ErrorKind::Unsupported, "this drive refuses a no-replace rename")
    }

    /// A new, empty folder of its own for one test (nothing in it is removed).
    fn fresh_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let d = std::env::temp_dir().join(format!("solidcraft-safe-write-{tag}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// The time of a save with its backup, the backup linked against the backup copied (links
    /// refused, as before hard links were used), taking turns. The file saved is
    /// `SOLIDCRAFT_SAVE_BENCH_FILE` (a design), in a new folder in `SOLIDCRAFT_SAVE_BENCH_DIR`
    /// (on the drive to measure; else the temporary folder). Run with `--ignored --nocapture`.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn folder_exports_stage_all_files_and_preserve_existing_files_on_failure() {
        let dir = std::env::temp_dir().join(format!("sc-folder-export-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        let target = dir.join("sheets");
        let files = vec![
            crate::safe_zip::File { path: "parts/side.dxf".into(), bytes: b"side".to_vec() },
            crate::safe_zip::File { path: "cutlist.csv".into(), bytes: b"list".to_vec() },
        ];
        write_files_atomic(&target, &files, false).unwrap();
        fs::write(target.join("keep.txt"), b"keep").unwrap();
        fs::write(target.join("parts/side.dxf"), b"old").unwrap();
        assert!(write_files_atomic(&target, &files, false).is_err());
        assert_eq!(fs::read(target.join("parts/side.dxf")).unwrap(), b"old");
        let mut broken = files.clone();
        broken.push(crate::safe_zip::File { path: "keep.txt/child".into(), bytes: b"fail".to_vec() });
        assert!(write_files_atomic(&target, &broken, true).is_err());
        assert_eq!(fs::read(target.join("parts/side.dxf")).unwrap(), b"old");
        assert_eq!(fs::read(target.join("keep.txt")).unwrap(), b"keep");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "no staging folders remain");
        let invalid = vec![
            crate::safe_zip::File { path: "a".into(), bytes: b"one".to_vec() },
            crate::safe_zip::File { path: "a/child".into(), bytes: b"two".to_vec() },
        ];
        assert!(write_files_atomic(&dir.join("new"), &invalid, false).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "a failed first export leaves no folder");
        write_files_atomic(&target, &files, true).unwrap();
        assert_eq!(fs::read(target.join("parts/side.dxf")).unwrap(), b"side");
        assert_eq!(fs::read(target.join("keep.txt")).unwrap(), b"keep");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_folder_export_keeps_what_another_program_saved_meanwhile_and_stops() {
        let dir = fresh_dir("folder-late");
        let target = dir.join("sheets");
        let files = vec![crate::safe_zip::File { path: "cutlist.csv".into(), bytes: b"list".to_vec() }];
        fs::create_dir(&target).unwrap();
        fs::write(target.join("keep.txt"), b"keep").unwrap();
        LATE_FILE.with(|l| *l.borrow_mut() = Some(target.join("late.txt")));
        let error = write_files_atomic(&target, &files, true).unwrap_err();
        assert!(error.to_string().contains("changed while the export was being prepared"), "{error}");
        assert_eq!(fs::read(target.join("late.txt")).unwrap(), b"late", "the other program's file is where it put it");
        assert_eq!(fs::read(target.join("keep.txt")).unwrap(), b"keep");
        assert!(!target.join("cutlist.csv").exists(), "nothing was published");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "no staging or backup folder remains");
        write_files_atomic(&target, &files, true).unwrap();
        assert_eq!(fs::read(target.join("late.txt")).unwrap(), b"late");
        assert_eq!(fs::read(target.join("cutlist.csv")).unwrap(), b"list");
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_folder_export_detects_same_size_same_mtime_replacements() {
        // Check both an unrelated file and a file the export intends to overwrite.
        for name in ["keep.txt", "cutlist.csv"] {
            let dir = fresh_dir("folder-same-metadata");
            let target = dir.join("sheets");
            fs::create_dir(&target).unwrap();
            fs::write(target.join("keep.txt"), b"keep").unwrap();
            fs::write(target.join("cutlist.csv"), b"list").unwrap();
            let replaced = target.join(name);
            let before = fs::metadata(&replaced).unwrap();
            REPLACED_FILE.with(|p| *p.borrow_mut() = Some(replaced.clone()));
            let files = vec![crate::safe_zip::File { path: "cutlist.csv".into(), bytes: b"exported".to_vec() }];
            let error = write_files_atomic(&target, &files, true).unwrap_err();
            assert!(error.to_string().contains("changed while the export was being prepared"), "{error}");
            let after = fs::metadata(&replaced).unwrap();
            assert_eq!(after.len(), before.len());
            assert_eq!(after.modified().unwrap(), before.modified().unwrap());
            assert_eq!(fs::read(&replaced).unwrap(), b"late");
            let other = if name == "keep.txt" { "cutlist.csv" } else { "keep.txt" };
            assert_eq!(fs::read(target.join(other)).unwrap(), if other == "keep.txt" { b"keep" } else { b"list" });
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "only the restored folder remains");
            fs::remove_dir_all(dir).unwrap();
        }
    }

    #[cfg(all(unix, not(target_arch = "wasm32")))]
    #[test]
    fn a_folder_export_works_where_the_filesystem_refuses_chmod() {
        let dir = fresh_dir("folder-chmod");
        let target = dir.join("sheets");
        fs::create_dir_all(target.join("parts")).unwrap();
        fs::write(target.join("parts/old.dxf"), b"old").unwrap();
        let files = vec![crate::safe_zip::File { path: "cutlist.csv".into(), bytes: b"list".to_vec() }];
        CHMOD_REFUSED.with(|r| r.set(true));
        let result = write_files_atomic(&target, &files, true);
        CHMOD_REFUSED.with(|r| r.set(false));
        result.unwrap();
        assert_eq!(fs::read(target.join("parts/old.dxf")).unwrap(), b"old");
        assert_eq!(fs::read(target.join("cutlist.csv")).unwrap(), b"list");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[ignore = "manual save measurement"]
    fn save_time_with_the_backup_linked_or_copied() {
        let Some(file) = std::env::var_os("SOLIDCRAFT_SAVE_BENCH_FILE") else { return };
        let bytes = fs::read(file).unwrap();
        let base = std::env::var_os("SOLIDCRAFT_SAVE_BENCH_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let d = base.join(format!("save-bench-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let p = d.join("design.solidcraft");
        write_atomic(&p, &bytes, true).unwrap();
        let rounds: usize = std::env::var("SOLIDCRAFT_SAVE_BENCH_ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(11);
        let mut times = [Vec::new(), Vec::new()];
        for round in 0..2 * rounds {
            let refused = round % 2 == 1;
            LINKS_REFUSED.with(|r| r.set(refused));
            let t = std::time::Instant::now();
            write_atomic(&p, &bytes, true).unwrap();
            times[usize::from(refused)].push(t.elapsed().as_secs_f64() * 1000.0);
        }
        LINKS_REFUSED.with(|r| r.set(false));
        for (name, mut t) in ["linked", "copied"].into_iter().zip(times) {
            t.sort_by(f64::total_cmp);
            println!(
                "SAVEBENCH bytes={} backup={name} median_ms={:.2} min_ms={:.2} max_ms={:.2} n={}",
                bytes.len(),
                t[t.len() / 2],
                t[0],
                t[t.len() - 1],
                t.len()
            );
        }
    }

    /// Saves keep the previous version as the backup, stopped after any step or not, whether the
    /// file system links the old file as the backup or refuses links (a FAT drive, a share) so it
    /// is copied: the design file is the old version or the new one, whole, and the backup is
    /// the version before it, never the one being written.
    #[test]
    fn the_backup_is_the_previous_version_linked_or_copied_and_a_stopped_save_keeps_both() {
        for refused in [false, true] {
            LINKS_REFUSED.with(|r| r.set(refused));
            let d = fresh_dir(if refused { "bak-copied" } else { "bak-linked" });
            let p = d.join("a.solidcraft");
            write_atomic(&p, b"one", true).unwrap();
            write_atomic(&p, b"two", true).unwrap();
            assert_eq!((fs::read(&p).unwrap(), fs::read(backup_path(&p)).unwrap()), (b"two".to_vec(), b"one".to_vec()), "refused {refused}");
            for stop in [Step::TempWritten, Step::BackupWritten] {
                write_steps(&p, b"three", true, Some(stop), None, |_| {}).unwrap();
                assert_eq!(fs::read(&p).unwrap(), b"two", "{stop:?}, refused {refused}");
                let bak = fs::read(backup_path(&p)).unwrap();
                let want: &[u8] = if stop == Step::TempWritten { b"one" } else { b"two" };
                assert_eq!(bak, want, "{stop:?}, refused {refused}");
                assert!(!stale_temps(&p).is_empty(), "the stopped save's temporary file is left over");
            }
            write_atomic(&p, b"four", true).unwrap();
            write_atomic(&p, b"five", true).unwrap();
            assert_eq!((fs::read(&p).unwrap(), fs::read(backup_path(&p)).unwrap()), (b"five".to_vec(), b"four".to_vec()), "refused {refused}");
        }
        LINKS_REFUSED.with(|r| r.set(false));
    }

    /// #5467: a lock is someone else's while it is refreshed; one left by a crash goes stale, and
    /// this app's own lock never counts as the design being open elsewhere. Writing a design's
    /// file changes its stamp.
    #[test]
    fn a_fresh_lock_from_another_app_holds_the_design_and_a_stale_or_own_one_does_not() {
        use crate::design_lock as lock;
        let d = dir("design-lock");
        let design = d.join("Bracket.solidcraft");
        std::fs::write(&design, b"one").unwrap();
        assert_eq!(lock::lock_path(&design), d.join(".~Bracket.solidcraft.lock"));
        assert!(!crate::is_design_path(&lock::lock_path(&design).to_string_lossy()), "never listed as a design");

        let now = lock::now_secs();
        let theirs = lock::Lock { host: "WORKSHOP-PC".into(), pid: std::process::id().wrapping_add(1), ..lock::Lock::mine(now - 600) };
        lock::write(&design, &lock::Lock { refreshed: now - 30, ..theirs.clone() }).unwrap();
        assert_eq!(lock::held_elsewhere(&design, now).map(|l| l.host), Some("WORKSHOP-PC".into()));
        // Not refreshed for longer than three refreshes: left behind, ignored.
        lock::write(&design, &lock::Lock { refreshed: now - lock::STALE_SECS - 1, ..theirs.clone() }).unwrap();
        assert!(lock::held_elsewhere(&design, now).is_none());
        lock::remove(&design);
        assert!(lock::lock_path(&design).exists(), "another app's lock is left alone");
        // This app's own lock: not "elsewhere", and removed on close.
        lock::write(&design, &lock::Lock::mine(now)).unwrap();
        assert!(lock::held_elsewhere(&design, now).is_none());
        lock::remove(&design);
        assert!(!lock::lock_path(&design).exists());

        let known = lock::stamp(&design.to_string_lossy()).unwrap();
        assert!(!lock::changed_since(&design.to_string_lossy(), &known));
        std::fs::write(&design, b"written elsewhere").unwrap();
        assert!(lock::changed_since(&design.to_string_lossy(), &known));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A lock written on this computer by a process that has ended is ignored at once; one whose
    /// process is still running, and one from another computer, still hold the design.
    #[cfg(unix)]
    #[test]
    fn a_lock_from_a_process_that_has_ended_on_this_computer_is_ignored() {
        use crate::design_lock as lock;
        let d = dir("design-lock-dead-pid");
        let design = d.join("Bracket.solidcraft");
        std::fs::write(&design, b"one").unwrap();
        let now = lock::now_secs();

        let mut child = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let held = lock::Lock { pid: child.id(), ..lock::Lock::mine(now) };
        lock::write(&design, &held).unwrap();
        assert!(lock::held_elsewhere(&design, now).is_some(), "a running process holds it");
        let _ = child.kill();
        let _ = child.wait();
        assert!(lock::held_elsewhere(&design, now).is_none(), "an ended process no longer does");
        // The same pid on another computer says nothing about that computer's process.
        lock::write(&design, &lock::Lock { host: "WORKSHOP-PC".into(), ..held.clone() }).unwrap();
        assert!(lock::held_elsewhere(&design, now).is_some());
        // Nor does another user's: their processes may be hidden from this one.
        lock::write(&design, &lock::Lock { user: "someone-else".into(), ..held }).unwrap();
        assert!(lock::held_elsewhere(&design, now).is_some(), "another user's process may be hidden");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A link at the lock's path is neither written through nor read through, and closing the
    /// design leaves it alone. A save still follows a link at the design's own path.
    #[cfg(unix)]
    #[test]
    fn a_link_at_the_lock_path_is_never_followed() {
        use crate::design_lock as lock;
        use std::os::unix::fs::symlink;
        let d = dir("design-lock-link");
        let design = d.join("Bracket.solidcraft");
        std::fs::write(&design, b"one").unwrap();
        let lock_file = lock::lock_path(&design);
        let now = lock::now_secs();
        let mine = lock::Lock::mine(now);

        let victim = d.join("victim.txt");
        std::fs::write(&victim, b"keep me").unwrap();
        symlink(&victim, &lock_file).unwrap();
        assert!(lock::write(&design, &mine).is_err());
        assert_eq!(std::fs::read(&victim).unwrap(), b"keep me");
        assert!(std::fs::symlink_metadata(&lock_file).unwrap().file_type().is_symlink(), "the link is refused, not replaced");
        std::fs::remove_file(&lock_file).unwrap();

        // A link to a place with nothing there doesn't make the file either.
        let missing = d.join("made-by-the-link.txt");
        symlink(&missing, &lock_file).unwrap();
        assert!(lock::write(&design, &mine).is_err());
        assert!(!missing.exists());
        std::fs::remove_file(&lock_file).unwrap();

        // A link to a real lock is no lock: nothing is read through it, and closing leaves it.
        let elsewhere = d.join("elsewhere.lock");
        std::fs::write(&elsewhere, serde_json::to_vec(&mine).unwrap()).unwrap();
        symlink(&elsewhere, &lock_file).unwrap();
        assert!(lock::read(&design).is_none());
        lock::remove(&design);
        assert!(std::fs::symlink_metadata(&lock_file).is_ok() && elsewhere.exists());
        std::fs::remove_file(&lock_file).unwrap();

        // A hard link is a regular file: its name is replaced, the other name keeps its content.
        let other_name = d.join("other-name.txt");
        std::fs::write(&other_name, b"keep me too").unwrap();
        std::fs::hard_link(&other_name, &lock_file).unwrap();
        lock::write(&design, &mine).unwrap();
        assert_eq!(std::fs::read(&other_name).unwrap(), b"keep me too");
        assert!(lock::read(&design).is_some_and(|l| l.is_mine()));
        std::fs::remove_file(&lock_file).unwrap();

        // Nothing there, and no temporary file left: a plain lock is still written.
        lock::write(&design, &mine).unwrap();
        assert_eq!(lock::read(&design), Some(mine));
        assert!(stale_temps(&lock_file).is_empty());

        // The design's own link is still followed by a save.
        let real = d.join("real.solidcraft");
        std::fs::write(&real, b"old").unwrap();
        let linked = d.join("linked.solidcraft");
        symlink(&real, &linked).unwrap();
        write_atomic(&linked, b"new", false).unwrap();
        assert_eq!(std::fs::read(&real).unwrap(), b"new");
        assert!(std::fs::symlink_metadata(&linked).unwrap().file_type().is_symlink());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A lock path that isn't a regular file is ignored at once. Read on a thread, so a regression
    /// fails here rather than holding up the test run.
    #[cfg(unix)]
    #[test]
    fn a_lock_path_that_is_not_a_regular_file_is_ignored_at_once() {
        use crate::design_lock as lock;
        use std::os::unix::fs::symlink;
        let d = dir("design-lock-special");
        let design = d.join("Bracket.solidcraft");
        let lock_file = lock::lock_path(&design);
        let read_soon = |design: &Path| {
            let (tx, rx) = std::sync::mpsc::channel();
            let design = design.to_path_buf();
            std::thread::spawn(move || {
                let _ = tx.send(lock::read(&design));
            });
            rx.recv_timeout(std::time::Duration::from_secs(10)).expect("read returned")
        };
        let cases: [&dyn Fn(&Path); 3] = [&|p| symlink("/dev/zero", p).unwrap(), &|p| std::fs::create_dir(p).unwrap(), &|p| {
            assert!(std::process::Command::new("mkfifo").arg(p).status().unwrap().success())
        }];
        for make in cases {
            make(&lock_file);
            assert!(read_soon(&design).is_none());
            assert!(lock::held_elsewhere(&design, lock::now_secs()).is_none());
            assert!(lock::write(&design, &lock::Lock::mine(lock::now_secs())).is_err());
            assert!(std::fs::symlink_metadata(&lock_file).is_ok(), "left where it is");
            let _ = std::fs::remove_file(&lock_file).or_else(|_| std::fs::remove_dir(&lock_file));
        }
        // A regular file too large to be a lock is not read either.
        std::fs::write(&lock_file, vec![b' '; 4097]).unwrap();
        assert!(read_soon(&design).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn create_does_not_replace_an_existing_destination() {
        let d = dir("create");
        let p = d.join("render.png");
        create_atomic(&p, b"first complete image").unwrap();
        assert_eq!(create_atomic(&p, b"replacement").unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&p).unwrap(), b"first complete image");
        assert!(stale_temps(&p).is_empty());
        fs::remove_dir_all(d).unwrap();
    }

    /// A move never replaces what has the new name, and a refused one leaves the file where it was,
    /// whether the drive takes links or the file is copied (as on a FAT drive).
    #[test]
    fn a_move_never_replaces_the_destination_and_a_refused_one_keeps_the_file() {
        for refused in [false, true] {
            LINKS_REFUSED.with(|l| l.set(refused));
            let d = dir(if refused { "move-copied" } else { "move" });
            let (from, taken, free) = (d.join("Steel.json"), d.join("bin.json"), d.join("bin (2).json"));
            fs::write(&from, b"steel").unwrap();
            fs::write(&taken, b"in the bin").unwrap();
            assert_eq!(move_no_replace(&from, &taken).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
            assert_eq!((fs::read(&from).unwrap(), fs::read(&taken).unwrap()), (b"steel".to_vec(), b"in the bin".to_vec()));
            move_no_replace(&from, &free).unwrap();
            assert!(!from.exists());
            assert_eq!(fs::read(&free).unwrap(), b"steel");
            assert!(stale_temps(&free).is_empty());
            LINKS_REFUSED.with(|l| l.set(false));
            fs::remove_dir_all(d).unwrap();
        }
    }

    /// A file another program puts at the old name while the move runs (after the second name is
    /// made) stays: the move is refused and both files are kept, whether the drive takes links or
    /// the file is copied.
    #[test]
    fn a_move_never_removes_a_file_put_at_the_old_name_meanwhile() {
        fn theirs(path: &Path) {
            let tmp = path.with_extension("theirs");
            fs::write(&tmp, b"their change").unwrap();
            fs::rename(&tmp, path).unwrap();
        }
        for refused in [false, true] {
            LINKS_REFUSED.with(|l| l.set(refused));
            let d = dir(if refused { "move-meanwhile-copied" } else { "move-meanwhile" });
            let (from, to) = (d.join("Steel.json"), d.join("bin.json"));
            fs::write(&from, b"steel").unwrap();
            meanwhile::before_the_last_step(theirs);
            let err = move_no_replace(&from, &to).unwrap_err();
            assert!(err.to_string().contains("changed while it was moved"), "{err}");
            assert_eq!((fs::read(&from).unwrap(), fs::read(&to).unwrap()), (b"their change".to_vec(), b"steel".to_vec()));
            LINKS_REFUSED.with(|l| l.set(false));
            fs::remove_dir_all(d).unwrap();
        }
    }

    /// Windows keeps a read-only file where it is: the move is refused at once, with nothing left at the new name.
    #[cfg(windows)]
    #[test]
    fn a_read_only_file_is_not_moved_on_windows() {
        let d = dir("move-read-only");
        let (from, to) = (d.join("Steel.json"), d.join("bin.json"));
        fs::write(&from, b"steel").unwrap();
        let mut read_only = fs::metadata(&from).unwrap().permissions();
        read_only.set_readonly(true);
        fs::set_permissions(&from, read_only.clone()).unwrap();
        let started = std::time::Instant::now();
        let err = move_no_replace(&from, &to).unwrap_err();
        assert!(err.to_string().contains("read-only") && started.elapsed() < std::time::Duration::from_secs(1), "{err}");
        assert!(from.exists() && !to.exists());
        #[allow(clippy::permissions_set_readonly_false)]
        read_only.set_readonly(false);
        fs::set_permissions(&from, read_only).unwrap();
        fs::remove_dir_all(d).unwrap();
    }

    /// Two creators at once publish one whole file, the other told it exists, whether the drive
    /// takes a no-replace rename or the file is written in place.
    #[test]
    fn concurrent_creators_publish_exactly_one_whole_file() {
        for refused in [false, true] {
            let d = dir(if refused { "create-race-in-place" } else { "create-race" });
            let p = d.join("render.png");
            let gate = std::sync::Arc::new(std::sync::Barrier::new(2));
            let workers: Vec<_> = [b"first image".as_slice(), b"second image".as_slice()]
                .into_iter()
                .map(|bytes| {
                    let gate = gate.clone();
                    let p = p.clone();
                    std::thread::spawn(move || {
                        fail_no_replace(if refused { u32::MAX } else { 0 }, drive_refuses);
                        gate.wait();
                        create_atomic(&p, bytes)
                    })
                })
                .collect();
            let results: Vec<_> = workers.into_iter().map(|w| w.join().unwrap()).collect();
            assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1, "refused {refused}");
            assert_eq!(results.iter().filter_map(|r| r.as_ref().err()).next().unwrap().kind(), std::io::ErrorKind::AlreadyExists);
            let bytes = fs::read(&p).unwrap();
            assert!(bytes == b"first image" || bytes == b"second image");
            assert!(stale_temps(&p).is_empty());
            fs::remove_dir_all(d).unwrap();
        }
    }

    /// #16243: a drive that takes neither a hard link nor a no-replace rename (exFAT or FAT32 where
    /// the rename is refused too) still gets the new file, written in place: whole, with no
    /// temporary file left, and never in place of a file, a folder or a link already at the name.
    /// It is told so in each of the ways such a drive says it: the system's "not supported" by kind
    /// (ENOSYS) or by number (EOPNOTSUPP, ENOTSUP, ERROR_NOT_SUPPORTED), and os error 1 (EPERM from
    /// Linux's `link` on a file system without links, ERROR_INVALID_FUNCTION on Windows).
    #[test]
    fn create_works_where_the_drive_refuses_links_and_no_replace_renames() {
        const NOT_SUPPORTED: i32 = if cfg!(windows) {
            50
        } else if cfg!(any(target_os = "linux", target_os = "android")) {
            95
        } else {
            45
        };
        #[cfg(unix)]
        let refusals: [fn() -> std::io::Error; 4] = [
            drive_refuses,
            || std::io::Error::from_raw_os_error(NOT_SUPPORTED),
            || std::io::Error::from_raw_os_error(1),
            || std::io::Error::from_raw_os_error(25),
        ];
        #[cfg(not(unix))]
        let refusals: [fn() -> std::io::Error; 3] =
            [drive_refuses, || std::io::Error::from_raw_os_error(NOT_SUPPORTED), || std::io::Error::from_raw_os_error(1)];
        for (i, refusal) in refusals.into_iter().enumerate() {
            fail_no_replace(u32::MAX, refusal);
            let d = dir(&format!("create-in-place-{i}"));
            let p = d.join("library.json");
            create_atomic(&p, b"whole library").unwrap();
            assert_eq!(fs::read(&p).unwrap(), b"whole library", "refusal {i}");
            assert_eq!(create_atomic(&p, b"replacement").unwrap_err().kind(), std::io::ErrorKind::AlreadyExists, "refusal {i}");
            assert_eq!(fs::read(&p).unwrap(), b"whole library", "refusal {i}");
            let folder = d.join("folder.json");
            fs::create_dir(&folder).unwrap();
            assert!(create_atomic(&folder, b"x").is_err(), "refusal {i}");
            assert!(folder.is_dir() && fs::read_dir(&folder).unwrap().next().is_none(), "the folder is as it was, refusal {i}");
            #[cfg(unix)]
            {
                let theirs = d.join("elsewhere.json");
                fs::write(&theirs, b"theirs").unwrap();
                let link = d.join("link.json");
                std::os::unix::fs::symlink(&theirs, &link).unwrap();
                assert!(create_atomic(&link, b"ours").is_err(), "refusal {i}");
                assert_eq!(fs::read(&theirs).unwrap(), b"theirs", "the file a link names is never written, refusal {i}");
            }
            assert!(stale_temps(&p).is_empty() && stale_temps(&folder).is_empty(), "no temporary file is left, refusal {i}");
            fs::remove_dir_all(d).unwrap();
        }
        fail_no_replace(0, drive_refuses);
    }

    /// A rename Windows refuses while another program holds the new file for a moment (an antivirus
    /// or indexer, #8104) is tried again, as a save's is, and the file is published whole in one
    /// step: never written in place, which would give up the crash safety on a drive that has it.
    /// Held for good, it is reported in a save's words. Elsewhere the same numbers are other errors
    /// (EIO, EPIPE), reported as they are.
    #[test]
    fn create_tries_a_held_rename_again_and_never_writes_it_in_place() {
        let held: [fn() -> std::io::Error; 2] = [|| std::io::Error::from_raw_os_error(5), || std::io::Error::from_raw_os_error(32)];
        for (code, error) in [5, 32].into_iter().zip(held) {
            let d = dir(&format!("create-held-{code}"));
            let p = d.join("render.exr");
            fail_no_replace(2, error);
            let result = create_atomic(&p, b"whole image");
            let left = NO_REPLACE_FAILS.with(|f| f.get().0);
            if cfg!(windows) {
                assert!(result.is_ok() && left == 0, "os error {code}: {result:?}, {left} refusals not tried again");
                assert_eq!(fs::read(&p).unwrap(), b"whole image");
            } else {
                assert_eq!(result.map_err(|e| e.raw_os_error()), Err(Some(code)));
                assert!(!p.exists(), "nothing written in place, os error {code}");
            }
            assert!(stale_temps(&p).is_empty(), "no temporary file is left, os error {code}");
            fs::remove_dir_all(d).unwrap();
        }
        #[cfg(windows)]
        {
            let d = dir("create-held-for-good");
            let p = d.join("render.exr");
            fail_no_replace(u32::MAX, held[1]);
            let result = create_atomic(&p, b"whole image");
            assert!(result.as_ref().is_err_and(|e| e.to_string().contains("another program may have it open")), "{result:?}");
            assert!(!p.exists() && stale_temps(&p).is_empty(), "nothing at the name, no temporary file");
            fs::remove_dir_all(d).unwrap();
        }
        fail_no_replace(0, drive_refuses);
    }

    /// Any other refused rename (here the temporary file gone, os error 2 on every system) is
    /// reported as it is: the file is not written in place instead.
    #[test]
    fn create_reports_any_other_refused_rename() {
        let d = dir("create-other-error");
        let p = d.join("library.json");
        fail_no_replace(1, || std::io::Error::from_raw_os_error(2));
        let result = create_atomic(&p, b"whole library");
        fail_no_replace(0, drive_refuses);
        assert_eq!(result.map_err(|e| e.kind()), Err(std::io::ErrorKind::NotFound));
        assert!(!p.exists(), "nothing written in place");
        assert!(stale_temps(&p).is_empty(), "no temporary file is left");
        fs::remove_dir_all(d).unwrap();
    }

    /// A new file whose watch asks it to stop (Cancel on a large render export) stops at the next
    /// piece, as a save does: refused as cancelled, nothing at the name and no temporary file left.
    #[test]
    fn create_cancelled_while_it_writes_makes_no_file() {
        let d = dir("create-cancelled");
        let p = d.join("render.exr");
        let watch = watched(usize::MAX);
        watch.cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
        let result = solidcraft_kernel::watch::watching(watch, || create_atomic(&p, &vec![5u8; 2 * CHUNK]));
        assert_eq!(result.map_err(|e| e.kind()), Err(std::io::ErrorKind::Interrupted));
        assert!(!p.exists(), "nothing has the name");
        assert!(stale_temps(&p).is_empty(), "no temporary file is left");
        fs::remove_dir_all(d).unwrap();
    }

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("solidcraft-safe-write-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// A watch for the tests: how far the write said it is, and Cancel once `cancel_at` bytes are
    /// reported written.
    struct TestWatch {
        reported: std::sync::Mutex<Vec<(&'static str, usize, usize)>>,
        cancel_at: usize,
        cancelled: std::sync::atomic::AtomicBool,
    }

    impl solidcraft_kernel::watch::Watch for TestWatch {
        fn cancelled(&self) -> bool {
            self.cancelled.load(std::sync::atomic::Ordering::Relaxed)
        }
        fn progress(&self, stage: &'static str, done: usize, total: usize) {
            if done >= self.cancel_at {
                self.cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            if let Ok(mut r) = self.reported.lock() {
                r.push((stage, done, total));
            }
        }
    }

    fn watched(cancel_at: usize) -> std::sync::Arc<TestWatch> {
        std::sync::Arc::new(TestWatch { reported: Default::default(), cancel_at, cancelled: Default::default() })
    }

    /// A watched save reports how far it has written, a piece at a time, up to the whole file;
    /// cancelled part way, it stops: the file and its backup are as they were, and no temporary
    /// file is left behind.
    #[test]
    fn a_watched_write_reports_its_progress_and_cancelled_leaves_the_file_and_its_backup() {
        let d = dir("watched");
        let path = d.join("Plate.solidcraft");
        fs::write(&path, b"version one").unwrap();
        write_atomic(&path, b"version two", true).unwrap();
        let big = vec![7u8; 3 * CHUNK + 5];
        // Written to the end: each piece reported, the last the whole file.
        let watch = watched(usize::MAX);
        solidcraft_kernel::watch::watching(watch.clone(), || write_atomic(&path, &big, true)).unwrap();
        let reported = watch.reported.lock().unwrap().clone();
        assert_eq!(reported.len(), 4, "{reported:?}");
        assert_eq!(reported.last(), Some(&("writing", big.len(), big.len())));
        assert_eq!(fs::read(&path).unwrap(), big);
        assert_eq!(fs::read(backup_path(&path)).unwrap(), b"version two");
        // Cancelled after the first piece: refused as cancelled, nothing replaced.
        let watch = watched(1);
        let newer = vec![9u8; 3 * CHUNK];
        let e = solidcraft_kernel::watch::watching(watch.clone(), || write_atomic(&path, &newer, true)).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::Interrupted);
        assert_eq!(watch.reported.lock().unwrap().len(), 1, "stopped at the next piece");
        assert_eq!(fs::read(&path).unwrap(), big, "the file is as it was");
        assert_eq!(fs::read(backup_path(&path)).unwrap(), b"version two", "and its backup");
        assert!(stale_temps(&path).is_empty(), "no temporary file left");
        // A new file (nothing to back up) cancelled is never created.
        let fresh = d.join("New.solidcraft");
        let e = solidcraft_kernel::watch::watching(watched(1), || write_atomic(&fresh, &newer, true)).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::Interrupted);
        assert!(!fresh.exists() && stale_temps(&fresh).is_empty());
        let _ = fs::remove_dir_all(&d);
    }

    /// Cancelled after its temporary file is written, a save stops before the backup and the
    /// target change: the last moment before anything is replaced is honoured, even when the
    /// backup would be linked rather than copied.
    #[test]
    fn cancelled_between_the_temp_write_and_the_backup_changes_nothing() {
        for refused in [false, true] {
            LINKS_REFUSED.with(|r| r.set(refused));
            let d = fresh_dir(if refused { "cancel-before-bak-copied" } else { "cancel-before-bak-linked" });
            let path = d.join("a.solidcraft");
            fs::write(&path, b"old").unwrap();
            write_atomic(&path, b"backed up", true).unwrap();
            // The watch asks to stop exactly when the temp file's last piece is reported: after
            // its write and before the backup is linked or copied.
            let bytes = b"new file";
            let e = solidcraft_kernel::watch::watching(watched(bytes.len()), || write_atomic(&path, bytes, true)).unwrap_err();
            assert_eq!(e.kind(), std::io::ErrorKind::Interrupted);
            assert_eq!(fs::read(&path).unwrap(), b"backed up", "the target is as it was, refused {refused}");
            assert_eq!(fs::read(backup_path(&path)).unwrap(), b"old", "and the backup was not refreshed, refused {refused}");
            assert!(stale_temps(&path).is_empty(), "no temporary file left, refused {refused}");
            let _ = fs::remove_dir_all(&d);
        }
        LINKS_REFUSED.with(|r| r.set(false));
    }

    /// A design's file written by another program since `expected` was taken is not replaced, nor is
    /// its backup, whichever way the backup is made and where the file is written in place.
    #[test]
    fn a_design_save_replaces_only_the_version_it_expects() {
        for (links_refused, portal, delete_refused) in [(false, false, false), (true, false, false), (false, true, false), (false, false, true)] {
            let d = fresh_dir("expected");
            let path = d.join("a.sc");
            write_design_atomic(&path, b"one", None).unwrap();
            let known = write_design_atomic(&path, b"two", None).unwrap().unwrap();
            fs::write(&path, b"theirs").unwrap();
            LINKS_REFUSED.with(|r| r.set(links_refused));
            SIMULATE_PORTAL.with(|p| p.set(portal));
            DELETE_REFUSED.with(|r| r.set(delete_refused));
            let refused = write_design_atomic(&path, b"mine", Some(&known));
            let kept = (fs::read(&path).unwrap(), fs::read(backup_path(&path)).unwrap());
            fs::remove_file(&path).unwrap();
            let gone = write_design_atomic(&path, b"mine", Some(&known));
            LINKS_REFUSED.with(|r| r.set(false));
            SIMULATE_PORTAL.with(|p| p.set(false));
            DELETE_REFUSED.with(|r| r.set(false));
            assert!(is_changed_on_disk(&refused.unwrap_err()));
            assert_eq!(
                kept,
                (b"theirs".to_vec(), b"one".to_vec()),
                "links refused {links_refused}, portal {portal}, delete refused {delete_refused}"
            );
            gone.expect("a file that is gone is written again");
            assert_eq!(fs::read(&path).unwrap(), b"mine");
            assert!(stale_temps(&path).is_empty(), "no temporary file is left");
            fs::remove_dir_all(d).unwrap();
        }
    }

    /// A design's file written in place is not replaced either when another program writes it after
    /// the first check, while the backup is made.
    #[test]
    fn a_design_saved_in_place_is_checked_again_once_its_backup_is_made() {
        /// The other program: writes the file as the save commits, after its first check.
        struct Meanwhile(PathBuf);
        impl solidcraft_kernel::watch::Watch for Meanwhile {
            fn cancelled(&self) -> bool {
                false
            }
            fn begin_commit(&self) -> bool {
                fs::write(&self.0, b"theirs").unwrap();
                true
            }
            fn progress(&self, _: &'static str, _: usize, _: usize) {}
        }
        let d = fresh_dir("expected-in-place");
        let path = d.join("a.sc");
        write_design_atomic(&path, b"one", None).unwrap();
        let known = write_design_atomic(&path, b"two", None).unwrap().unwrap();
        let watch = std::sync::Arc::new(Meanwhile(path.clone()));
        let refused = without_deleting(|| solidcraft_kernel::watch::watching(watch, || write_design_atomic(&path, b"mine", Some(&known))));
        assert_eq!(fs::read(&path).unwrap(), b"theirs");
        assert!(is_changed_on_disk(&refused.unwrap_err()));
        assert_eq!(fs::read(backup_path(&path)).unwrap(), b"two", "the backup is whole: the version this save was made from");
        fs::remove_dir_all(d).unwrap();
    }

    /// The file checked is the one replaced, also where a link leads to a name that is not UTF-8.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_design_linked_to_a_name_that_is_not_utf8_is_checked_too() {
        use std::os::unix::ffi::OsStrExt;
        let d = fresh_dir("expected-not-utf8");
        let (link, target) = (d.join("a.sc"), d.join(std::ffi::OsStr::from_bytes(b"\xff.sc")));
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let known = write_design_atomic(&link, b"one", None).unwrap().unwrap();
        fs::write(&target, b"theirs").unwrap();
        let refused = write_design_atomic(&link, b"mine", Some(&known));
        assert_eq!(fs::read(&target).unwrap(), b"theirs");
        assert!(is_changed_on_disk(&refused.unwrap_err()));
        fs::remove_dir_all(d).unwrap();
    }

    /// A network share (SMB on macOS) refuses the drive flush `sync_all` asks for with "Operation
    /// not supported" (os error 45). The file is then flushed the plain way and the save goes on;
    /// any other failure still fails the save.
    #[test]
    fn a_share_that_refuses_the_full_flush_gets_a_plain_one() {
        let d = dir("flush");
        let p = d.join("a.solidcraft");
        fs::write(&p, b"saved").unwrap();
        let f = fs::File::open(&p).unwrap();
        let refused = |_: &fs::File| Err(std::io::Error::from_raw_os_error(45));
        #[cfg(target_vendor = "apple")]
        flush_with(&f, refused).unwrap();
        #[cfg(not(target_vendor = "apple"))]
        assert!(flush_with(&f, refused).is_err(), "elsewhere sync_all is the plain flush already");
        let unsupported = |_: &fs::File| Err(std::io::Error::from(std::io::ErrorKind::Unsupported));
        flush_with(&f, unsupported).unwrap();
        let broken = |_: &fs::File| Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        assert_eq!(flush_with(&f, broken).unwrap_err().kind(), std::io::ErrorKind::PermissionDenied);
        flush_with(&f, |_| Ok(())).unwrap();
        drop(f);
        let _ = fs::remove_dir_all(&d);
    }

    /// A FUSE bridge to a network share (KDE's kio-fuse) answers calls it lacks with "Inappropriate
    /// ioctl for device" (ENOTTY, 25), and `fsync` documents EINVAL (22) for a file it cannot
    /// synchronise. Those skip the optional step, so the save still succeeds (#25302); a failed
    /// write-back, a full drive or a refused file still fail it.
    #[test]
    fn a_fuse_share_without_a_flush_or_rename_flag_still_saves() {
        let os = std::io::Error::from_raw_os_error;
        assert_eq!(flush_refused(&os(25)), cfg!(unix), "ENOTTY");
        assert_eq!(flush_refused(&os(22)), cfg!(unix), "EINVAL from fsync");
        assert_eq!(refused_by_the_drive(&os(25)), cfg!(unix), "a rename flag or chmod the bridge lacks");
        assert!(flush_refused(&std::io::Error::from(std::io::ErrorKind::Unsupported)));
        for code in [5, 28, 13] {
            assert!(!flush_refused(&os(code)), "os error {code} still fails the save");
        }
        assert!(!flush_refused(&os(1)), "EPERM is a refusal of this file, not a missing flush");
        #[cfg(unix)]
        {
            let d = dir("fuse-flush");
            let p = d.join("a.solidcraft");
            fs::write(&p, b"saved").unwrap();
            let f = fs::File::open(&p).unwrap();
            flush_with(&f, |_| Err(os(25))).unwrap();
            assert_eq!(flush_with(&f, |_| Err(os(5))).unwrap_err().raw_os_error(), Some(5));
            drop(f);
            let _ = fs::remove_dir_all(&d);
        }
    }

    #[test]
    fn replaces_and_keeps_a_backup() {
        let d = dir("bak");
        let p = d.join("a.solidcraft");
        write_atomic(&p, b"one", true).unwrap();
        assert!(!backup_path(&p).exists(), "nothing to back up the first time");
        write_atomic(&p, b"two", true).unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"two");
        assert_eq!(fs::read(backup_path(&p)).unwrap(), b"one");
        write_atomic(&p, b"three", false).unwrap();
        assert_eq!(fs::read(backup_path(&p)).unwrap(), b"one");
        assert!(stale_temps(&p).is_empty());
        let _ = fs::remove_dir_all(&d);
    }

    /// A file name the file system allows (up to 255 bytes) saves and saves again, with its
    /// backup: the temporary files and, past 251 bytes, the backup repeat only the start of the
    /// name, so their names stay within the 255 bytes too, and a leftover one is still found.
    #[test]
    fn a_file_with_a_very_long_name_saves_again_and_again() {
        let d = dir("long-name");
        for stem in ["o".repeat(202), "a".repeat(240), "b".repeat(246), "c".repeat(249), "d".repeat(252), "é".repeat(126)] {
            let p = d.join(format!("{stem}.sc"));
            let len = p.file_name().map_or(0, |n| n.len());
            write_atomic(&p, b"one", true).unwrap_or_else(|e| panic!("first save of a {len}-byte name: {e}"));
            write_atomic(&p, b"two", true).unwrap_or_else(|e| panic!("second save of a {len}-byte name: {e}"));
            assert_eq!(fs::read(&p).unwrap(), b"two");
            assert_eq!(fs::read(backup_path(&p)).unwrap(), b"one");
            assert!(stale_temps(&p).is_empty());
            // A temporary file a crashed save left is found by the same stem.
            let left = temp_beside(&p, "new");
            fs::write(&left, b"half").unwrap();
            assert_eq!(stale_temps(&p), std::slice::from_ref(&left));
            fs::remove_file(left).unwrap();
            // As is one from a save made before the name was cut, where its name fitted.
            if len <= 230 {
                let old = d.join(format!(".{stem}.sc.new.1.2.tmp"));
                fs::write(&old, b"half").unwrap();
                assert_eq!(stale_temps(&p), std::slice::from_ref(&old));
                fs::remove_file(old).unwrap();
            }
        }
        // Two names that differ only past the cut keep their own backups and temporary files.
        let [p, q] = ["x", "y"].map(|end| d.join(format!("{}{end}.sc", "e".repeat(251))));
        for (path, first) in [(&p, b"p1"), (&q, b"q1")] {
            write_atomic(path, first, true).unwrap();
            write_atomic(path, b"next", true).unwrap();
        }
        assert_eq!((fs::read(backup_path(&p)).unwrap(), fs::read(backup_path(&q)).unwrap()), (b"p1".to_vec(), b"q1".to_vec()));
        let left = temp_beside(&p, "new");
        fs::write(&left, b"half").unwrap();
        assert!(stale_temps(&q).is_empty());
        // A name that fits keeps the backup name it always had.
        assert_eq!(backup_path(&d.join("plate.sc")), d.join("plate.sc.bak"));
        let _ = fs::remove_dir_all(&d);
    }

    /// A save stopped after any step leaves the old file whole (or the new one).
    #[test]
    fn a_save_stopped_part_way_keeps_the_old_file() {
        let d = dir("stop");
        let p = d.join("a.solidcraft");
        write_atomic(&p, b"old", true).unwrap();
        for stop in [Step::TempWritten, Step::BackupWritten, Step::Replaced] {
            write_steps(&p, b"new content", true, Some(stop), None, |_| {}).unwrap();
            let now = fs::read(&p).unwrap();
            assert!(now == b"old" || now == b"new content", "{stop:?}: {now:?}");
            if stop < Step::Replaced {
                assert_eq!(now, b"old");
                assert!(!stale_temps(&p).is_empty(), "the unfinished save's temporary file is left over");
                for t in stale_temps(&p) {
                    fs::remove_file(t).unwrap();
                }
            }
            write_atomic(&p, b"old", false).unwrap();
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_failed_write_leaves_the_target() {
        let d = dir("fail");
        let p = d.join("missing-dir").join("a.solidcraft");
        assert!(write_atomic(&p, b"x", true).is_err());
        assert!(!p.exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    mod unix {
        use super::*;
        use std::os::unix::fs::{PermissionsExt, symlink};

        fn mode(p: &Path) -> u32 {
            fs::metadata(p).unwrap().permissions().mode() & 0o777
        }

        /// saving through a link replaces the file it points to and leaves the link.
        #[test]
        fn a_save_through_a_link_updates_the_target() {
            let d = dir("link");
            fs::create_dir_all(d.join("cloud")).unwrap();
            fs::create_dir_all(d.join("work")).unwrap();
            let target = d.join("cloud").join("a.solidcraft");
            let link = d.join("work").join("a.solidcraft");
            write_atomic(&target, b"one", false).unwrap();
            symlink(&target, &link).unwrap();
            write_atomic(&link, b"two", true).unwrap();
            assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink(), "the link stays a link");
            assert_eq!(fs::read(&target).unwrap(), b"two");
            assert_eq!(fs::read(&link).unwrap(), b"two");
            assert_eq!(fs::read(backup_path(&target)).unwrap(), b"one", "the backup sits beside the real file");
            assert!(!backup_path(&link).exists());
            let _ = fs::remove_dir_all(&d);
        }

        #[test]
        fn relative_and_chained_links_are_followed() {
            let d = dir("chain");
            fs::create_dir_all(d.join("real")).unwrap();
            fs::create_dir_all(d.join("mid")).unwrap();
            let target = d.join("real").join("a.solidcraft");
            write_atomic(&target, b"one", false).unwrap();
            symlink("../real/a.solidcraft", d.join("mid").join("b")).unwrap();
            symlink("mid/b", d.join("c")).unwrap();
            write_atomic(&d.join("c"), b"two", false).unwrap();
            assert_eq!(fs::read(&target).unwrap(), b"two");
            assert!(fs::symlink_metadata(d.join("c")).unwrap().file_type().is_symlink());
            assert!(fs::symlink_metadata(d.join("mid").join("b")).unwrap().file_type().is_symlink());
            let _ = fs::remove_dir_all(&d);
        }

        #[test]
        fn a_dangling_link_is_filled_in_and_a_loop_is_an_error() {
            let d = dir("dangling");
            let link = d.join("a.solidcraft");
            let target = d.join("later.solidcraft");
            symlink(&target, &link).unwrap();
            write_atomic(&link, b"new", true).unwrap();
            assert_eq!(fs::read(&target).unwrap(), b"new");
            assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());

            let (x, y) = (d.join("x"), d.join("y"));
            symlink(&y, &x).unwrap();
            symlink(&x, &y).unwrap();
            let e = write_atomic(&x, b"loop", true).unwrap_err();
            assert!(e.to_string().contains("symbolic links"), "{e}");
            let _ = fs::remove_dir_all(&d);
        }

        /// a private design stays private, a group's file keeps the group's access, and
        /// the backup carries the same permissions.
        #[test]
        fn a_save_keeps_the_permissions() {
            let d = dir("mode");
            for want in [0o600, 0o640, 0o664, 0o444] {
                let p = d.join(format!("a{want:o}.solidcraft"));
                write_atomic(&p, b"one", false).unwrap();
                fs::set_permissions(&p, fs::Permissions::from_mode(want)).unwrap();
                write_atomic(&p, b"two", true).unwrap();
                assert_eq!(fs::read(&p).unwrap(), b"two");
                assert_eq!(mode(&p), want, "{want:o}");
                assert_eq!(mode(&backup_path(&p)), want, "backup {want:o}");
                let _ = fs::set_permissions(&p, fs::Permissions::from_mode(0o644));
            }
            let _ = fs::remove_dir_all(&d);
        }

        /// Where links work the backup is the old file itself, not a copy: its inode, its
        /// modification time and its permissions, with one name again once the save is done;
        /// where they are refused it is a copy with the old file's permissions.
        #[test]
        fn the_backup_is_the_old_file_linked_or_a_copy_where_links_are_refused() {
            use std::os::unix::fs::MetadataExt;
            for refused in [false, true] {
                LINKS_REFUSED.with(|r| r.set(refused));
                let d = fresh_dir(if refused { "inode-copied" } else { "inode-linked" });
                let p = d.join("a.solidcraft");
                write_atomic(&p, b"one", true).unwrap();
                fs::set_permissions(&p, fs::Permissions::from_mode(0o640)).unwrap();
                let old = fs::metadata(&p).unwrap();
                write_atomic(&p, b"two", true).unwrap();
                let bak = fs::metadata(backup_path(&p)).unwrap();
                let new = fs::metadata(&p).unwrap();
                assert_ne!(new.ino(), old.ino(), "the design file is a new file");
                assert_eq!(bak.ino() == old.ino(), !refused, "linked: the backup is the old file");
                if !refused {
                    assert_eq!(bak.modified().unwrap(), old.modified().unwrap(), "it keeps the old file's time");
                }
                assert_eq!((bak.nlink(), new.nlink()), (1, 1), "one name each once the save is done");
                assert_eq!((mode(&p), mode(&backup_path(&p))), (0o640, 0o640), "refused {refused}");
                assert_eq!(fs::read(backup_path(&p)).unwrap(), b"one");
            }
            LINKS_REFUSED.with(|r| r.set(false));
        }

        /// The temporary copy a save writes is never more open than the design it replaces, even
        /// while it is being written: it is created with the design's mode, whatever the umask.
        #[test]
        fn the_temporary_copy_is_never_more_open_than_the_design() {
            let d = dir("tempmode");
            for want in [0o600, 0o640, 0o664, 0o444] {
                let p = d.join(format!("t{want:o}.solidcraft"));
                write_atomic(&p, b"one", false).unwrap();
                fs::set_permissions(&p, fs::Permissions::from_mode(want)).unwrap();
                // The moment the temporary file exists, before anything else is done to it.
                let tmp = d.join(format!("t{want:o}.tmp"));
                write_synced(&tmp, b"two", false, Some(&fs::metadata(&p).unwrap().permissions())).unwrap();
                assert_eq!(mode(&tmp), want, "temp {want:o}");
                assert_eq!(fs::read(&tmp).unwrap(), b"two");
                let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o644));
                let _ = fs::remove_file(&tmp);
                write_atomic(&p, b"three", true).unwrap();
                assert_eq!((mode(&p), mode(&backup_path(&p))), (want, want), "saved {want:o}");
                // The same for the app's own small files beside a design.
                let q = d.join(format!("n{want:o}.json"));
                write_atomic_no_follow(&q, b"one").unwrap();
                fs::set_permissions(&q, fs::Permissions::from_mode(want)).unwrap();
                write_atomic_no_follow(&q, b"two").unwrap();
                assert_eq!(mode(&q), want, "no-follow {want:o}");
                let _ = fs::set_permissions(&p, fs::Permissions::from_mode(0o644));
                let _ = fs::set_permissions(&q, fs::Permissions::from_mode(0o644));
            }
            let _ = fs::remove_dir_all(&d);
        }

        /// A private write creates the file `0600` even when the umask is open and when it replaces a
        /// world-readable file, and leaves no readable temporary copy behind.
        #[test]
        fn a_private_write_is_owner_only_new_or_replacing() {
            let d = dir("privatemode");
            let p = d.join("entry.json");
            write_atomic_no_follow_private(&p, b"one").unwrap();
            assert_eq!(mode(&p), 0o600, "new file");
            fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).unwrap();
            write_atomic_no_follow_private(&p, b"two").unwrap();
            assert_eq!(mode(&p), 0o600, "replaced a 0644 file");
            assert_eq!(fs::read(&p).unwrap(), b"two");
            let left: Vec<_> = fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name()).collect();
            assert_eq!(left.len(), 1, "no temporary file left: {left:?}");
            let _ = fs::remove_dir_all(&d);
        }

        #[test]
        fn a_save_through_a_link_keeps_the_targets_permissions() {
            let d = dir("linkmode");
            let target = d.join("a.solidcraft");
            write_atomic(&target, b"one", false).unwrap();
            fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
            symlink(&target, d.join("l")).unwrap();
            write_atomic(&d.join("l"), b"two", true).unwrap();
            assert_eq!(mode(&target), 0o600);
            assert_eq!(mode(&backup_path(&target)), 0o600);
            let _ = fs::remove_dir_all(&d);
        }

        /// When saving over an existing design on a filesystem that refuses chmod
        /// (such as SMB/CIFS without unix extensions or a gvfs mount, returning EPERM or
        /// ENOTSUP), the save succeeds and writes the file rather than failing (#20552).
        #[test]
        fn a_save_succeeds_where_the_filesystem_refuses_chmod() -> std::io::Result<()> {
            CHMOD_REFUSED.with(|r| r.set(true));
            let d = dir("chmod-refused");
            let p = d.join("a.solidcraft");
            write_atomic(&p, b"one", false)?;
            let result = write_atomic(&p, b"two", true);
            CHMOD_REFUSED.with(|r| r.set(false));
            assert!(result.is_ok(), "save failed: {result:?}");
            assert_eq!(fs::read(&p)?, b"two");
            let _ = fs::remove_dir_all(&d);
            Ok(())
        }

        /// A folder that refuses new files gives a typed error naming the file, for a file already
        /// there and for a new one, where the OS said only "Permission denied (os error 13)".
        #[test]
        fn a_save_into_a_folder_that_refuses_it_says_so() {
            let d = dir("read-only-folder");
            let p = d.join("a.solidcraft");
            write_atomic(&p, b"old", false).unwrap();
            fs::set_permissions(&d, fs::Permissions::from_mode(0o555)).unwrap();
            // Someone who may write anywhere (root) cannot be refused, so there is nothing to test.
            if fs::File::create(d.join("probe")).is_ok() {
                fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
                let _ = fs::remove_dir_all(&d);
                return;
            }
            for target in [p.clone(), d.join("new.solidcraft")] {
                let e = write_atomic(&target, b"new", false).unwrap_err();
                assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied);
                assert!(is_write_denied(&e), "{e}");
                assert!(e.to_string().contains(&*target.to_string_lossy()), "{e}");
            }
            assert_eq!(fs::read(&p).unwrap(), b"old");
            fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
            let _ = fs::remove_dir_all(&d);
        }

        /// Other failures keep their own kind, and a read-only file is still replaced as before.
        #[test]
        fn other_failures_are_not_called_permission_errors() {
            let d = dir("not-denied");
            let e = write_atomic(&d.join("missing").join("a.solidcraft"), b"x", false).unwrap_err();
            assert!(!is_write_denied(&e), "{e}");
            assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
            let p = d.join("a.solidcraft");
            write_atomic(&p, b"old", false).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o444)).unwrap();
            write_atomic(&p, b"new", false).unwrap();
            assert_eq!(fs::read(&p).unwrap(), b"new");
            let _ = fs::remove_dir_all(&d);
        }
    }

    #[test]
    #[cfg(unix)]
    fn document_portal_path_pattern_detected() {
        assert!(is_document_portal(Path::new("/run/user/1000/doc/mcJmI00tnfPW0n4s09JqYw/xyz.sc")));
        assert!(is_document_portal(Path::new("/run/flatpak/doc/mcJmI00tnfPW0n4s09JqYw/xyz.sc")));
        assert!(!is_document_portal(Path::new("/run/user/1000/gvfs/smb-share:server=nas,share=cad/doc/part.sc")));
        assert!(!is_document_portal(Path::new("/home/user/designs/xyz.sc")));
    }

    #[test]
    #[cfg(unix)]
    fn document_portal_grants_use_a_synthetic_parent() {
        for mount in ["/run/user/1000/doc", "/run/flatpak/doc"] {
            let mount = Path::new(mount);
            let grant = mount.join("abc123");
            assert!(is_document_portal_grant_parent(&grant));
            assert!(!is_document_portal_grant_parent(mount));
            assert!(!is_document_portal_grant_parent(&grant.join("selected-folder")));
        }
        assert!(!is_document_portal_grant_parent(Path::new("/run/user/alice/doc/abc123")));
        assert!(!is_document_portal_grant_parent(Path::new("/home/user/doc/abc123")));
    }

    #[test]
    #[cfg(unix)]
    fn document_portal_grant_parent_resolves_relative_destinations() {
        let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
        let temp = tempfile::tempdir_in(&cwd).unwrap();
        let runtime = temp.path().join("runtime");
        let grant = runtime.join("doc/abc123");
        fs::create_dir_all(grant.join("picked")).unwrap();
        let relative = grant.strip_prefix(&cwd).unwrap();
        assert!(document_portal_grant_parent(relative, Some(&runtime)));
        assert!(!document_portal_grant_parent(&relative.join("picked"), Some(&runtime)));
    }

    #[test]
    #[cfg(unix)]
    fn document_portal_grant_parent_resolves_symlinked_destinations() {
        let temp = tempfile::tempdir().unwrap();
        let runtime = temp.path().canonicalize().unwrap().join("runtime");
        let grant = runtime.join("doc/abc123");
        fs::create_dir_all(grant.join("picked")).unwrap();
        let alias = temp.path().join("alias");
        std::os::unix::fs::symlink(&grant, &alias).unwrap();
        assert!(document_portal_grant_parent(&alias, Some(&runtime)));
        assert!(!document_portal_grant_parent(&alias.join("picked"), Some(&runtime)));
    }

    #[test]
    fn document_portal_save_writes_in_place_and_preserves_content() {
        let directory = fresh_dir("portal");
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("test.sc");
        fs::write(&path, b"initial file contents that are long").unwrap();

        SIMULATE_PORTAL.with(|p| p.set(true));
        let res = write_atomic(&path, b"short new content", true);
        SIMULATE_PORTAL.with(|p| p.set(false));

        assert!(res.is_ok(), "{res:?}");
        assert_eq!(fs::read(&path).unwrap(), b"short new content");
        assert!(stale_temps(&path).is_empty());
        fs::remove_dir_all(directory).unwrap();
    }

    /// #39399: each save of a design in the portal keeps the version before in the data folder, and
    /// nothing beside the design. A new or empty file has no version to keep.
    #[test]
    fn a_portal_save_keeps_the_previous_version_in_the_data_folder() {
        let d = fresh_dir("portal-backup");
        let p = d.join("plate.sc");
        in_portal(|| {
            assert_eq!(backup_of_next_save(&p), None);
            write_atomic(&p, b"", true).unwrap();
            let bak = backup_of_next_save(&p).unwrap();
            assert!(bak.starts_with(test_data_dir()) && bak.ends_with("plate.sc.bak"), "{}", bak.display());
            write_atomic(&p, b"one", true).unwrap();
            assert!(!bak.exists(), "an empty file is not backed up");
            for (before, now) in [("one", "two, longer"), ("two, longer", "3")] {
                write_atomic(&p, now.as_bytes(), true).unwrap();
                assert_eq!((fs::read(&p).unwrap(), fs::read(&bak).unwrap()), (now.as_bytes().to_vec(), before.as_bytes().to_vec()));
            }
            // Stopped once the backup is made, before the design changes: both are whole.
            write_steps(&p, b"four", true, Some(Step::BackupWritten), None, |_| {}).unwrap();
            assert_eq!((fs::read(&p).unwrap(), fs::read(&bak).unwrap()), (b"3".to_vec(), b"3".to_vec()));
            // A crash tore the design: the next save leaves the whole backup alone.
            fs::write(&p, [&TORN[..], b"half of a new vers"].concat()).unwrap();
            write_atomic(&p, b"five", true).unwrap();
            assert_eq!((fs::read(&p).unwrap(), fs::read(&bak).unwrap()), (b"five".to_vec(), b"3".to_vec()));
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let folder = bak.parent().unwrap();
                assert_eq!(fs::metadata(folder).unwrap().permissions().mode() & 0o777, 0o700);
            }
            fs::remove_dir_all(bak.parent().unwrap()).unwrap();
        });
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1, "only the design is in the portal's folder");
        fs::remove_dir_all(d).unwrap();
    }

    /// #39399: a design in the portal that was cut short never replaces its whole backup in the data
    /// folder, and replaces one that is damaged too.
    #[test]
    fn a_damaged_portal_design_never_replaces_its_whole_backup() {
        let d = fresh_dir("portal-damaged");
        let p = d.join("plate.sc");
        let cut = b"PK\x03\x04 cut short";
        in_portal(|| {
            write_atomic(&p, b"good", true).unwrap();
            write_atomic(&p, b"good too", true).unwrap();
            let bak = backup_of_next_save(&p).unwrap();
            for (before, after) in [(&b"good"[..], &b"good"[..]), (b"", cut)] {
                fs::write(&bak, before).unwrap();
                fs::write(&p, cut).unwrap();
                write_atomic(&p, b"saved over it", true).unwrap();
                assert_eq!((fs::read(&p).unwrap(), fs::read(&bak).unwrap()), (b"saved over it".to_vec(), after.to_vec()));
            }
            fs::remove_dir_all(bak.parent().unwrap()).unwrap();
        });
        fs::remove_dir_all(d).unwrap();
    }

    /// #39399: a portal write that fails after the old content began to go puts that content back,
    /// for a design and for an export, which has no backup.
    #[test]
    fn a_portal_write_that_fails_part_way_puts_the_old_file_back() {
        for backup in [true, false] {
            let d = fresh_dir("portal-full");
            let p = d.join("plate.sc");
            fs::write(&p, b"the whole old version").unwrap();
            in_portal(|| {
                IN_PLACE_WRITE_FAILS.with(|f| f.set(true));
                let error = write_atomic(&p, &vec![7u8; CHUNK * 2], backup).unwrap_err();
                IN_PLACE_WRITE_FAILS.with(|f| f.set(false));
                assert_eq!(error.kind(), std::io::ErrorKind::StorageFull);
                assert_eq!(fs::read(&p).unwrap(), b"the whole old version", "backup {backup}");
                let bak = backup_of_next_save(&p).unwrap();
                assert_eq!(fs::read(&bak).ok(), backup.then(|| b"the whole old version".to_vec()));
                if backup {
                    fs::remove_dir_all(bak.parent().unwrap()).unwrap();
                }
            });
            fs::remove_dir_all(d).unwrap();
        }
    }

    /// `test` with deleting refused on this thread, as in a Windows folder that lets files be written only.
    fn without_deleting<T>(test: impl FnOnce() -> T) -> T {
        DELETE_REFUSED.with(|r| r.set(true));
        let result = test();
        DELETE_REFUSED.with(|r| r.set(false));
        result
    }

    /// #37107: a design that can be written but not deleted saves again and again, longer or
    /// shorter, with the version before in its backup and no temporary file left.
    #[test]
    fn a_design_that_can_not_be_deleted_is_backed_up_and_written_in_place() {
        let d = fresh_dir("no-delete");
        let p = d.join("plate.sc");
        without_deleting(|| {
            // The first save finds no file, and makes it as everywhere.
            write_atomic(&p, b"one", true).unwrap();
            for (before, now) in [("one", "two, longer"), ("two, longer", "3"), ("3", "four")] {
                let stamp = write_design_atomic(&p, now.as_bytes(), None).unwrap().unwrap();
                assert_eq!(fs::read(&p).unwrap(), now.as_bytes());
                assert_eq!(fs::read(backup_path(&p)).unwrap(), before.as_bytes(), "the backup of {now}");
                assert!(!crate::design_lock::changed_since(&p.to_string_lossy(), &stamp), "{now}: the stamp is the saved file's");
            }
            // Stopped after the backup: both hold the last version, whole.
            write_steps(&p, b"five", true, Some(Step::BackupWritten), None, |_| {}).unwrap();
            assert_eq!((fs::read(&p).unwrap(), fs::read(backup_path(&p)).unwrap()), (b"four".to_vec(), b"four".to_vec()));
        });
        assert!(stale_temps(&p).is_empty());
        fs::remove_dir_all(d).unwrap();
    }

    /// A file written without a backup (an export, the settings) is refused there and stays whole:
    /// a crash while it is written in place would leave no whole version.
    #[test]
    fn a_file_without_a_backup_that_can_not_be_deleted_is_refused_whole() {
        let d = fresh_dir("no-delete-export");
        let p = d.join("plate.step");
        without_deleting(|| {
            write_atomic(&p, b"old export", false).unwrap();
            let error = write_atomic(&p, b"new", false).unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
            assert!(error.to_string().contains("save under another name"), "{error}");
        });
        assert_eq!(fs::read(&p).unwrap(), b"old export");
        assert!(!backup_path(&p).exists() && stale_temps(&p).is_empty());
        fs::remove_dir_all(d).unwrap();
    }

    /// A design a crash tore while it was written in place never replaces its backup, which holds
    /// the last whole version; the save after that one refreshes the backup again.
    #[test]
    fn a_torn_design_never_replaces_its_whole_backup() {
        let d = fresh_dir("no-delete-torn");
        let p = d.join("plate.sc");
        fs::write(&p, [&TORN[..], b"half of a new vers"].concat()).unwrap();
        fs::write(backup_path(&p), b"last whole version").unwrap();
        without_deleting(|| {
            write_atomic(&p, b"saved again", true).unwrap();
            assert_eq!((fs::read(&p).unwrap(), fs::read(backup_path(&p)).unwrap()), (b"saved again".to_vec(), b"last whole version".to_vec()));
            write_atomic(&p, b"and again", true).unwrap();
            assert_eq!((fs::read(&p).unwrap(), fs::read(backup_path(&p)).unwrap()), (b"and again".to_vec(), b"saved again".to_vec()));
        });
        fs::remove_dir_all(d).unwrap();
    }

    /// A design left empty, zeroed or cut short (a power cut, a network drive that lost it) never
    /// replaces a whole backup, however the drive lets a save go through: that may be the only
    /// good version left. The save after it refreshes the backup again.
    #[test]
    fn a_damaged_design_never_replaces_its_whole_backup() {
        let whole = |text: &str| {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            zip.start_file("document.json", zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
            zip.finish().unwrap().into_inner()
        };
        let good = whole("the last good version");
        let (cut, cut_by_one) = (good[..good.len() / 2].to_vec(), good[..good.len() - 1].to_vec());
        let zeros_after = [&good[..], &[0; 64]].concat();
        for (links_refused, delete_refused) in [(false, false), (true, false), (false, true)] {
            for (what, damaged) in [
                ("empty", Vec::new()),
                ("zeroed", vec![0; good.len()]),
                ("cut", cut.clone()),
                ("cut by one", cut_by_one.clone()),
                ("cut to 1 byte", good[..1].to_vec()),
                ("cut to 2 bytes", good[..2].to_vec()),
                ("cut to 3 bytes", good[..3].to_vec()),
                ("zeros after", zeros_after.clone()),
            ] {
                let what = format!("{what}, links refused {links_refused}, deleting refused {delete_refused}");
                let d = fresh_dir("damaged-design");
                let p = d.join("plate.sc");
                fs::write(&p, &damaged).unwrap();
                fs::write(backup_path(&p), &good).unwrap();
                LINKS_REFUSED.with(|r| r.set(links_refused));
                DELETE_REFUSED.with(|r| r.set(delete_refused));
                let saved = whole("saved over it");
                write_atomic(&p, &saved, true).unwrap();
                let first = (fs::read(&p).unwrap(), fs::read(backup_path(&p)).unwrap());
                write_atomic(&p, b"{\"saved\": \"again\"}", true).unwrap();
                let second = fs::read(backup_path(&p)).unwrap();
                LINKS_REFUSED.with(|r| r.set(false));
                DELETE_REFUSED.with(|r| r.set(false));
                assert!(first.0 == saved, "{what}: the design is saved");
                assert!(first.1 == good, "{what}: the backup stays");
                assert!(second == saved, "{what}: the next save refreshes the backup");
                assert!(stale_temps(&p).is_empty(), "{what}");
                fs::remove_dir_all(d).unwrap();
            }
        }
    }

    /// A damaged backup is worth no more than the damaged design, and is replaced as before.
    #[test]
    fn a_damaged_backup_is_replaced() {
        let d = fresh_dir("damaged-backup");
        let p = d.join("plate.sc");
        fs::write(&p, b"PK\x03\x04 cut short").unwrap();
        fs::write(backup_path(&p), b"").unwrap();
        write_atomic(&p, b"new", true).unwrap();
        assert_eq!((fs::read(&p).unwrap(), fs::read(backup_path(&p)).unwrap()), (b"new".to_vec(), b"PK\x03\x04 cut short".to_vec()));
        fs::remove_dir_all(d).unwrap();
    }

    /// While a file is written in place it starts with the mark of a torn one, so a crash at any
    /// point of the write leaves a file the next save knows as torn.
    #[test]
    fn a_file_is_marked_torn_until_the_rest_of_it_is_written() {
        let d = fresh_dir("no-delete-mark");
        let p = d.join("plate.sc");
        fs::write(&p, b"the old version").unwrap();
        struct ReadsWhileWriting(PathBuf, std::sync::Mutex<Vec<Vec<u8>>>);
        impl solidcraft_kernel::watch::Watch for ReadsWhileWriting {
            fn cancelled(&self) -> bool {
                false
            }
            fn progress(&self, _: &'static str, _: usize, _: usize) {
                self.1.lock().unwrap().push(fs::read(&self.0).unwrap());
            }
        }
        let watch = std::sync::Arc::new(ReadsWhileWriting(p.clone(), Default::default()));
        let bytes = vec![7u8; CHUNK * 2];
        without_deleting(|| solidcraft_kernel::watch::watching(watch.clone(), || write_atomic(&p, &bytes, true))).unwrap();
        let seen = watch.1.lock().unwrap();
        assert!(!seen.is_empty() && seen.iter().all(|s| s.starts_with(&TORN)), "marked at each of {} looks", seen.len());
        assert_eq!(fs::read(&p).unwrap(), bytes);
        fs::remove_dir_all(d).unwrap();
    }

    /// A backup with another name (a hard link) is never written: that would change the file under
    /// its other name too, be it the design itself or a file elsewhere.
    #[test]
    fn a_backup_with_another_name_is_never_written_in_place() {
        let d = fresh_dir("no-delete-linked");
        let p = d.join("plate.sc");
        let other = d.join("other.txt");
        fs::write(&p, b"only version").unwrap();
        fs::write(&other, b"other file").unwrap();
        for linked in [&p, &other] {
            let _ = fs::remove_file(backup_path(&p));
            if fs::hard_link(linked, backup_path(&p)).is_err() {
                continue;
            }
            let error = without_deleting(|| write_atomic(&p, b"new", true)).unwrap_err();
            assert!(error.to_string().contains("save under another name"), "{error}");
            assert_eq!((fs::read(&p).unwrap(), fs::read(&other).unwrap()), (b"only version".to_vec(), b"other file".to_vec()));
        }
        fs::remove_dir_all(d).unwrap();
    }

    /// Cancelled before it starts, a save in place changes neither the design nor its backup.
    #[test]
    fn a_cancelled_save_in_place_keeps_the_design_and_its_backup() {
        let d = fresh_dir("no-delete-cancel");
        let p = d.join("plate.sc");
        fs::write(&p, b"two").unwrap();
        fs::write(backup_path(&p), b"one").unwrap();
        let watch = watched(1);
        watch.cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
        let result = without_deleting(|| solidcraft_kernel::watch::watching(watch, || write_atomic(&p, b"three", true)));
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::Interrupted);
        assert_eq!((fs::read(&p).unwrap(), fs::read(backup_path(&p)).unwrap()), (b"two".to_vec(), b"one".to_vec()));
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn portal_commit_rechecks_cancel_at_the_point_of_no_return() {
        // Simulate cancellation winning after an earlier poll, at the commit itself.
        struct CancelAtCommit;
        impl solidcraft_kernel::watch::Watch for CancelAtCommit {
            fn cancelled(&self) -> bool {
                false
            }
            fn begin_commit(&self) -> bool {
                false
            }
            fn progress(&self, _: &'static str, _: usize, _: usize) {}
        }

        let directory = fresh_dir("portal-commit-race");
        let path = directory.join("plate.sc");
        fs::write(&path, b"saved design").unwrap();
        let result = solidcraft_kernel::watch::watching(std::sync::Arc::new(CancelAtCommit), || write_in_place(&path, b"replacement", true));
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::Interrupted);
        assert_eq!(fs::read(&path).unwrap(), b"saved design");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn cancelling_before_a_portal_write_keeps_the_previous_file() {
        let directory = fresh_dir("portal-cancel-before");
        let path = directory.join("plate.step");
        fs::write(&path, b"previous export").unwrap();
        let watch = watched(1);
        watch.cancelled.store(true, std::sync::atomic::Ordering::Relaxed);

        SIMULATE_PORTAL.with(|p| p.set(true));
        let result = solidcraft_kernel::watch::watching(watch, || write_atomic(&path, b"replacement", false));
        SIMULATE_PORTAL.with(|p| p.set(false));

        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::Interrupted);
        assert_eq!(fs::read(&path).unwrap(), b"previous export");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn cancelling_after_the_first_portal_chunk_finishes_the_replacement() {
        let directory = fresh_dir("portal-cancel-during");
        let path = directory.join("plate.step");
        fs::write(&path, b"previous export").unwrap();
        let bytes = vec![7u8; CHUNK + 1];
        let watch = watched(CHUNK);

        SIMULATE_PORTAL.with(|p| p.set(true));
        let result = solidcraft_kernel::watch::watching(watch.clone(), || write_atomic(&path, &bytes, false));
        SIMULATE_PORTAL.with(|p| p.set(false));

        result.unwrap();
        assert_eq!(watch.reported.lock().unwrap().first(), Some(&("writing", CHUNK, bytes.len())));
        assert_eq!(fs::read(&path).unwrap(), bytes);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn a_portal_sheet_batch_can_stop_after_publishing_the_first_new_file() {
        let directory = fresh_dir("portal-sheet-batch");
        let first = directory.join("1.svg");
        let second = directory.join("2.svg");
        let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
        SIMULATE_PORTAL.with(|p| p.set(true));
        let result = solidcraft_doc::progress::watch(progress.clone(), || {
            create_atomic(&first, b"first sheet")?;
            progress.cancel();
            create_atomic(&second, b"second sheet")
        });
        SIMULATE_PORTAL.with(|p| p.set(false));
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::Interrupted);
        assert!(progress.is_cancelled());
        assert_eq!(fs::read(&first).unwrap(), b"first sheet");
        assert!(!second.exists());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn create_atomic_in_document_portal() {
        let directory = fresh_dir("create-portal");
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("new_file.sc");

        SIMULATE_PORTAL.with(|p| p.set(true));
        let res = create_atomic(&path, b"brand new file content");
        SIMULATE_PORTAL.with(|p| p.set(false));

        assert!(res.is_ok(), "{res:?}");
        assert_eq!(fs::read(&path).unwrap(), b"brand new file content");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn create_atomic_in_document_portal_refuses_existing() {
        let directory = fresh_dir("create-portal-exists");
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("existing_file.sc");
        fs::write(&path, b"original content").unwrap();

        SIMULATE_PORTAL.with(|p| p.set(true));
        let res = create_atomic(&path, b"should not overwrite");
        SIMULATE_PORTAL.with(|p| p.set(false));

        assert!(res.is_err());
        assert_eq!(res.unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path).unwrap(), b"original content");
        fs::remove_dir_all(directory).unwrap();
    }
}

#[cfg(test)]
mod rename_retry_tests {
    use super::*;
    use std::cell::Cell;
    #[test]
    fn only_windows_sharing_or_access_errors_retry_with_an_exact_finite_budget() {
        for code in [5, 32] {
            let calls = Cell::new(0);
            let mut waits = Vec::new();
            let result = rename_with_retry(
                || {
                    calls.set(calls.get() + 1);
                    if calls.get() < 3 { Err(std::io::Error::from_raw_os_error(code)) } else { Ok(()) }
                },
                true,
                |delay| waits.push(delay.as_millis()),
            );
            assert!(result.is_ok());
            assert_eq!(calls.get(), 3);
            assert_eq!(waits, [1, 2]);
            let calls = Cell::new(0);
            let mut waits = Vec::new();
            let error = rename_with_retry(
                || {
                    calls.set(calls.get() + 1);
                    Err(std::io::Error::from_raw_os_error(code))
                },
                true,
                |delay| waits.push(delay.as_millis()),
            )
            .unwrap_err();
            assert_eq!(error.raw_os_error(), Some(code));
            assert_eq!(calls.get(), 16);
            assert_eq!(waits, [1, 2, 4, 8, 16, 32, 64, 128, 250, 250, 250, 250, 250, 250, 250]);
            assert_eq!(waits.iter().sum::<u128>(), 2005);
        }
        for (windows, code) in [(false, 5), (false, 32), (true, 2), (true, 3), (true, 87), (true, 183)] {
            let calls = Cell::new(0);
            let error = rename_with_retry(
                || {
                    calls.set(calls.get() + 1);
                    Err(std::io::Error::from_raw_os_error(code))
                },
                windows,
                |_| panic!("unexpected retry"),
            )
            .unwrap_err();
            assert_eq!(calls.get(), 1);
            assert_eq!(error.raw_os_error(), Some(code));
        }
        let mut calls = 0;
        rename_with_retry(
            || {
                calls += 1;
                Ok(())
            },
            true,
            |_| panic!("success must not wait"),
        )
        .unwrap();
        assert_eq!(calls, 1);
    }

    #[cfg(windows)]
    #[test]
    fn native_windows_rename_preserves_old_bytes_until_a_reader_releases_delete_sharing() {
        use std::os::windows::fs::OpenOptionsExt;
        let directory = std::env::temp_dir().join(format!("solidcraft-rename-reader-release-{}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        let old = directory.join("image.png");
        let pending = directory.join("completed.tmp");
        fs::write(&old, b"old complete image").unwrap();
        write_synced(&pending, b"new complete image", false, None).unwrap();
        let mut reader = Some(OpenOptions::new().read(true).share_mode(1).open(&old).unwrap());
        let error = fs::rename(&pending, &old).unwrap_err();
        assert!(matches!(error.raw_os_error(), Some(5 | 32)), "{error}");
        let calls = Cell::new(0);
        rename_with_retry(
            || {
                calls.set(calls.get() + 1);
                fs::rename(&pending, &old)
            },
            true,
            |delay| {
                assert_eq!(fs::read(&old).unwrap(), b"old complete image");
                drop(reader.take());
                std::thread::sleep(delay);
            },
        )
        .unwrap();
        assert!(calls.get() >= 2 && calls.get() <= 16);
        assert_eq!(fs::read(&old).unwrap(), b"new complete image");
        assert!(!pending.exists());
        fs::remove_dir_all(directory).unwrap();
    }

    /// #8104: a scanner (antivirus, indexer, thumbnailer) that opens the target without delete
    /// sharing and keeps it for a few hundred milliseconds under load delays the replace; it does
    /// not fail it, and the old file stays whole until the new one takes its place.
    #[cfg(windows)]
    #[test]
    fn a_reader_holding_the_target_for_a_while_delays_the_replace_without_failing_it() {
        use std::os::windows::fs::OpenOptionsExt;
        let directory = std::env::temp_dir().join(format!("solidcraft-rename-slow-reader-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir(&directory).unwrap();
        let path = directory.join("library.json");
        fs::write(&path, b"old whole library").unwrap();
        let reader = OpenOptions::new().read(true).share_mode(1).open(&path).unwrap();
        let scanner = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(400));
            drop(reader);
        });
        write_atomic(&path, b"new whole library", false).unwrap();
        scanner.join().unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new whole library");
        assert!(stale_temps(&path).is_empty());
        fs::remove_dir_all(directory).unwrap();
    }

    /// A read-only target is refused for good: the export fails at once with that reason, rather
    /// than after the wait for a program holding the file, and the old file is kept.
    #[cfg(windows)]
    #[test]
    fn a_read_only_target_fails_at_once_and_says_so() {
        let directory = std::env::temp_dir().join(format!("solidcraft-rename-read-only-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir(&directory).unwrap();
        let path = directory.join("render.png");
        fs::write(&path, b"old image").unwrap();
        let writable = fs::metadata(&path).unwrap().permissions();
        let mut read_only = writable.clone();
        read_only.set_readonly(true);
        fs::set_permissions(&path, read_only).unwrap();
        let started = std::time::Instant::now();
        let error = write_atomic(&path, b"new image", false).unwrap_err();
        assert!(started.elapsed() < std::time::Duration::from_millis(1000), "{:?}", started.elapsed());
        assert!(error.to_string().contains("the file is read-only"), "{error}");
        assert!(error.to_string().contains(&std::io::Error::from_raw_os_error(5).to_string()), "{error}");
        assert_eq!(fs::read(&path).unwrap(), b"old image");
        assert!(stale_temps(&path).is_empty());
        fs::set_permissions(&path, writable).unwrap();
        fs::remove_dir_all(directory).unwrap();
    }

    /// A save to a device's name fails with a message about the name; any other failure, and any
    /// other system, keeps the system's own words.
    #[test]
    fn a_failed_save_to_a_device_name_says_so() {
        let failed = |path: &str, windows| super::explain_device(std::io::Error::other("disk words"), Path::new(path), windows).to_string();
        for (path, name) in [("NUL", "NUL"), (r"C:\work\NUL:", "NUL:"), ("C:/work/com1", "com1"), ("NUL:x.step", "NUL:x.step")] {
            let text = failed(path, true);
            assert!(text.contains(&format!("keeps the name `{name}` for a device")) && text.contains("disk words"), "{text}");
            assert_eq!(failed(path, false), "disk words");
        }
        // A file in such a folder, and a name an ordinary file can have on Windows 11.
        for path in [r"C:\nul\plate.step", "NUL.step"] {
            assert_eq!(failed(path, true), "disk words");
        }
    }

    /// The same through a real save on Windows.
    #[cfg(windows)]
    #[test]
    fn a_save_to_nul_is_refused_with_its_name() {
        for name in ["NUL", "NUL:"] {
            let text = write_atomic(Path::new(name), b"x", false).unwrap_err().to_string();
            assert!(text.contains(&format!("keeps the name `{name}` for a device")), "{text}");
        }
    }

    /// A save Windows refuses because the design is read-only leaves its backup as it was: still
    /// the version before, linked or copied, and not made read-only, so the save after the file is
    /// made writable again goes through.
    #[cfg(windows)]
    #[test]
    fn a_refused_save_of_a_read_only_design_keeps_its_backup() {
        for refused in [false, true] {
            super::tests::LINKS_REFUSED.with(|r| r.set(refused));
            let d = std::env::temp_dir().join(format!("solidcraft-read-only-bak-{refused}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir(&d).unwrap();
            let p = d.join("plate.sc");
            write_atomic(&p, b"one", true).unwrap();
            write_atomic(&p, b"two", true).unwrap();
            let writable = fs::metadata(&p).unwrap().permissions();
            let mut read_only = writable.clone();
            read_only.set_readonly(true);
            fs::set_permissions(&p, read_only).unwrap();
            let error = write_atomic(&p, b"three", true).unwrap_err();
            assert!(error.to_string().contains("the file is read-only"), "refused {refused}: {error}");
            assert_eq!(fs::read(&p).unwrap(), b"two", "refused {refused}");
            assert_eq!(fs::read(backup_path(&p)).unwrap(), b"one", "refused {refused}: the backup is the version before");
            assert!(stale_temps(&p).is_empty(), "refused {refused}");
            fs::set_permissions(&p, writable).unwrap();
            let again = write_atomic(&p, b"four", true);
            assert!(again.is_ok(), "refused {refused}: {again:?}");
            assert_eq!((fs::read(&p).unwrap(), fs::read(backup_path(&p)).unwrap()), (b"four".to_vec(), b"two".to_vec()), "refused {refused}");
            fs::remove_dir_all(d).unwrap();
        }
        super::tests::LINKS_REFUSED.with(|r| r.set(false));
    }

    /// #37107: Windows itself refuses the right to delete the design and anything in its folder.
    /// The design still saves, twice, with its backup, and nothing else stays in the folder.
    #[cfg(windows)]
    #[test]
    fn a_design_windows_does_not_let_you_delete_still_saves() {
        let d = std::env::temp_dir().join(format!("solidcraft-no-delete-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir(&d).unwrap();
        let p = d.join("plate.sc");
        write_atomic(&p, b"one", true).unwrap();
        let icacls = |at: &Path, args: &[&str]| {
            let done = std::process::Command::new("icacls").arg(at).args(args).output().unwrap();
            assert!(done.status.success(), "icacls {args:?}: {}", String::from_utf8_lossy(&done.stdout));
        };
        // Everyone (S-1-1-0): no deleting this file (DE), nor any file in the folder (DC).
        icacls(&p, &["/deny", "*S-1-1-0:(DE)"]);
        icacls(&d, &["/deny", "*S-1-1-0:(DC)"]);
        let refused = (delete_refused(&p), fs::rename(&p, d.join("moved.sc")).is_err());
        let saves = [write_atomic(&p, b"two, longer", true), write_atomic(&p, b"3", true)];
        let mut left: Vec<_> = fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name()).collect();
        left.sort();
        let kept = (fs::read(&p).unwrap(), fs::read(backup_path(&p)).unwrap());
        icacls(&d, &["/remove:d", "*S-1-1-0"]);
        icacls(&p, &["/remove:d", "*S-1-1-0"]);
        assert_eq!(refused, (true, true), "the folder is set up as reported");
        assert!(saves.iter().all(Result::is_ok), "{saves:?}");
        assert_eq!(kept, (b"3".to_vec(), b"two, longer".to_vec()));
        assert_eq!(left, ["plate.sc", "plate.sc.bak"]);
        fs::remove_dir_all(d).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn persistent_native_lock_is_an_error_without_destroying_or_bypassing_the_target() {
        use std::os::windows::fs::OpenOptionsExt;
        let directory = std::env::temp_dir().join(format!("solidcraft-rename-persistent-reader-{}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        let path = directory.join("image.exr");
        fs::write(&path, b"old whole raw master").unwrap();
        let reader = OpenOptions::new().read(true).share_mode(1).open(&path).unwrap();
        let error = write_atomic(&path, b"new whole raw master", false).unwrap_err();
        assert!(error.to_string().contains("another program may have it open, or it is read-only"), "{error}");
        assert_eq!(error.kind(), std::io::Error::from_raw_os_error(5).kind());
        assert_eq!(fs::read(&path).unwrap(), b"old whole raw master");
        assert!(stale_temps(&path).is_empty());
        drop(reader);
        write_atomic(&path, b"new whole raw master", false).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new whole raw master");
        fs::remove_dir_all(directory).unwrap();
    }

    /// The atomic writers never put a file in a folder the active scope may only read (a plugin's
    /// read-only grant), whoever calls them, and leave no temporary file there. Writable folders
    /// and the app's own folders, which the scope does not name, are written as before.
    #[test]
    fn atomic_writers_refuse_a_read_only_folder() {
        let dir = |tag: &str| {
            let d = crate::vfs::temp_dir().join(format!("solidcraft-safe-write-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(&d).unwrap();
            d
        };
        let d = dir("read-only");
        let (ro, rw) = (d.join("ro"), d.join("rw"));
        fs::create_dir_all(&ro).unwrap();
        fs::create_dir_all(&rw).unwrap();
        fs::write(ro.join("kept.sc"), b"keep").unwrap();
        let app_own = dir("read-only-app");
        let scope = crate::vfs::PathScope::new([ro.clone(), rw.clone()]).without_hidden().with_read_only([ro.clone()]);
        let denied = |r: std::io::Result<()>| matches!(&r, Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && e.to_string().contains("needs write access to"));
        crate::vfs::scoped(Some(scope), || {
            assert!(denied(write_atomic(&ro.join("kept.sc"), b"lost", true)), "replace");
            assert!(denied(write_design_atomic(&ro.join("new.sc"), b"x", None).map(drop)), "save a design");
            assert!(denied(create_atomic(&ro.join("created.sc"), b"x")), "create");
            assert!(denied(write_atomic_no_follow(&ro.join("beside.json"), b"x")), "small file beside");
            assert!(denied(move_no_replace(&rw.join("missing"), &ro.join("moved.sc"))), "move in");
            assert!(denied(write_files_atomic(&ro.join("folder"), &[], false)), "folder of files");
            write_atomic(&rw.join("out.sc"), b"ok", false).unwrap();
            write_atomic(&app_own.join("autosave.sc"), b"ok", false).unwrap();
        });
        assert_eq!(fs::read(ro.join("kept.sc")).unwrap(), b"keep");
        let mut left: Vec<_> = fs::read_dir(&ro).unwrap().map(|e| e.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, vec![std::ffi::OsString::from("kept.sc")], "nothing else, temporary files included, was made");
        assert!(rw.join("out.sc").is_file() && app_own.join("autosave.sc").is_file());
        fs::remove_dir_all(d).unwrap();
        fs::remove_dir_all(app_own).unwrap();
    }
}
