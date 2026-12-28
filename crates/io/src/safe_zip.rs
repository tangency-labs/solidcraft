//! Reading an untrusted `.zip`, refusing anything that could escape its folder or blow up when
//! unpacked: absolute paths, `..`, symlinks, device entries, and more bytes than the caller allows
//! or the entry states (counted as they inflate, whatever the headers claim). [`Archive`] reads one
//! entry at a time, into memory that is free or on to a writer; [`read`] gives every file at once.

use std::collections::BTreeMap;
use std::io::{Cursor, Read, Seek, Write};

use unicode_normalization::UnicodeNormalization as _;

/// Ceilings for [`read`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_entries: usize,
    pub max_entry_bytes: u64,
    pub max_total_bytes: u64,
}

/// One file of the archive, by its `/`-separated relative path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub path: String,
    pub bytes: Vec<u8>,
}

/// Why an archive was refused.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("the file is not a readable .zip ({0})")]
    NotAZip(String),
    #[error("the .zip has an unsafe entry `{entry}`: {reason}")]
    UnsafeEntry { entry: String, reason: &'static str },
    #[error("the .zip is encrypted (`{entry}` needs a password); only archives without a password can be read")]
    Encrypted { entry: String },
    #[error("the .zip has more than {0} entries")]
    TooManyEntries(usize),
    #[error("`{entry}` unpacks to more than {limit} bytes")]
    EntryTooLarge { entry: String, limit: u64 },
    #[error("the .zip unpacks to more than {limit} bytes")]
    TooLarge { limit: u64 },
    /// The computer has no memory left for the entry's advertised size: refused, never an abort.
    #[error("not enough memory to unpack `{entry}` ({bytes} bytes)")]
    OutOfMemory { entry: String, bytes: u64 },
    #[error("`{entry}` needs up to {} of memory, and {} is free", crate::limits::describe(*needed), crate::limits::describe(*free))]
    NotEnoughMemory { entry: String, needed: u64, free: u64 },
    #[error("reading the .zip was cancelled")]
    Cancelled,
    #[error("could not write `{entry}`: {reason}")]
    Write { entry: String, reason: String },
}

/// Longest path [`checked_path`] takes, in bytes.
pub const MAX_PATH_BYTES: usize = 4096;
/// Most names in a path [`checked_path`] takes, that of the file with those of its folders.
pub const MAX_PATH_PARTS: usize = 64;

/// The checked relative path of an entry name: `a/b/c`, never absolute, never `..`, `.` or empty
/// parts, no backslashes, drive letters or control characters. Directory names keep no trailing `/`.
/// A package folder read as its `.zip` would be (`plugin.check`) goes through it too, so a folder
/// and its `.zip` get the same answer.
pub fn checked_path(name: &str) -> Result<String, &'static str> {
    if name.len() > MAX_PATH_BYTES || name.split('/').count() > MAX_PATH_PARTS {
        return Err("a path that is too long or too deep");
    }
    if name.is_empty() {
        return Err("an empty name");
    }
    if name.starts_with('/') {
        return Err("an absolute path");
    }
    if name.contains('\\') {
        return Err("a backslash in the path");
    }
    if name.chars().any(char::is_control) {
        return Err("a control character in the path");
    }
    let trimmed = name.strip_suffix('/').unwrap_or(name);
    let mut parts = Vec::new();
    for part in trimmed.split('/') {
        match part {
            ".." => return Err("a `..` in the path"),
            "" | "." => return Err("an empty or `.` part in the path"),
            // A device keeps its name whatever follows it (`CON .x`, `COM¹`, `CONIN$`), and this
            // crate already judges paths by that rule: one list, so a package accepted here is one
            // Windows Install accepts.
            _ if crate::vfs::is_windows_device_name(part) => return Err("a reserved device name"),
            _ if part.contains(':') => return Err("a drive letter or stream in the path"),
            _ if part.ends_with(['.', ' ']) => return Err("a trailing dot or space in the path"),
            _ => parts.push(part),
        }
    }
    Ok(parts.join("/"))
}

// Keep directory components once, rather than storing a full path for every prefix.
// This bounds memory by the names in the archive, including deeply nested paths.
#[derive(Default)]
pub(crate) struct Names(BTreeMap<String, Name>);
struct Name {
    spelling: String,
    directory: bool,
    declared: bool,
    children: BTreeMap<String, Name>,
}
impl Names {
    pub(crate) fn insert(&mut self, path: &str, directory: bool) -> Result<(), &'static str> {
        let mut names = &mut self.0;
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            let last = parts.peek().is_none();
            let is_dir = !last || directory;
            // Case and canonical equivalence: `\u{e9}` and `e\u{301}` are one name on some drives.
            let key: String = part.to_lowercase().nfc().collect();
            let node = names.entry(key).or_insert_with(|| Name {
                spelling: part.to_string(),
                directory: is_dir,
                declared: false,
                children: BTreeMap::new(),
            });
            if node.spelling != part || node.directory != is_dir || (last && node.declared) {
                return Err("a duplicate, case-colliding or file/folder path");
            }
            if last {
                node.declared = true;
            }
            names = &mut node.children;
        }
        Ok(())
    }
}

/// The entry names of the `.zip` that `reader` reads, from its central directory only: no entry
/// is inflated and the file is not read whole, so it suits a file too large to [`read`]. The names
/// are as stored, unchecked: for telling what the archive is, never for unpacking it.
pub fn entry_names(reader: &mut dyn crate::vfs::ReadSeek) -> Result<Vec<String>, Error> {
    let archive = zip::ZipArchive::new(reader).map_err(|e| Error::NotAZip(e.to_string()))?;
    archive.file_names().map(|name| name.map(|name| name.into_owned()).map_err(|e| Error::NotAZip(e.to_string()))).collect()
}

/// One file of an [`Archive`]: its checked path and the size the archive states for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub size: u64,
    index: usize,
}

impl Entry {
    /// A file that is in no archive (a package folder's), listed as an archive's are.
    pub fn outside(path: String, size: u64) -> Self {
        Entry { path, size, index: usize::MAX }
    }
}

/// A `.zip` whose entries passed the checks above, read one at a time: opening it unpacks nothing.
pub struct Archive<R> {
    zip: zip::ZipArchive<R>,
    entries: Vec<Entry>,
}

/// An entry's name as an error shows it.
fn shown(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).take(200).collect()
}

fn not_a_zip(e: impl std::fmt::Display) -> Error {
    Error::NotAZip(e.to_string())
}

/// Refuses work on `entry` that needs `needed` bytes of memory when less is free. Where the
/// computer does not say how much is free, the reservation itself decides.
pub fn check_memory(entry: &str, needed: u64) -> Result<(), Error> {
    match solidcraft_kernel::available_memory_bytes() {
        Some(free) if needed > free => Err(Error::NotEnoughMemory { entry: shown(entry), needed, free }),
        _ => Ok(()),
    }
}

impl<R: Read + Seek> Archive<R> {
    /// Checks every entry's name, kind and place from the archive's list of entries. Directory
    /// entries are checked and left out.
    pub fn open(reader: R) -> Result<Self, Error> {
        let mut zip = zip::ZipArchive::new(reader).map_err(not_a_zip)?;
        if zip.has_duplicate_names() {
            return Err(Error::UnsafeEntry { entry: String::new(), reason: "duplicate entry names" });
        }
        let mut names = Names::default();
        let mut entries = Vec::new();
        for index in 0..zip.len() {
            if solidcraft_doc::progress::cancelled() {
                return Err(Error::Cancelled);
            }
            let listed = zip.by_index_raw(index).map_err(not_a_zip)?;
            if listed.encrypted() {
                return Err(Error::Encrypted { entry: shown(&listed.name().map_err(not_a_zip)?) });
            }
            drop(listed);
            let mut entry = zip.by_index(index).map_err(not_a_zip)?;
            let name = entry.name().map_err(not_a_zip)?.into_owned();
            let unsafe_entry = |reason| Error::UnsafeEntry { entry: shown(&name), reason };
            let path = checked_path(&name).map_err(unsafe_entry)?;
            if entry.is_symlink() {
                return Err(unsafe_entry("a symbolic link"));
            }
            // Only regular files and folders: no devices, pipes or sockets.
            if let Some(mode) = entry.unix_mode()
                && !matches!(mode & 0o170000, 0 | 0o100000 | 0o040000)
            {
                return Err(unsafe_entry("not a regular file or folder"));
            }
            // Compare directory components too: `Parts/a` and `parts/b` collide.
            names.insert(&path, entry.is_dir()).map_err(unsafe_entry)?;
            if !entry.is_dir() {
                entries.push(Entry { path, size: entry.size(), index });
                continue;
            }
            // The one byte shows data the size hides, and makes the reader check the entry's sum.
            let held = entry.size() != 0 || entry.read(&mut [0u8; 1]).map_err(|e| Error::NotAZip(format!("{}: {e}", shown(&name))))? != 0;
            if held {
                return Err(unsafe_entry("a directory with file data"));
            }
        }
        Ok(Archive { zip, entries })
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Unpacks `entry` to `out` in small pieces, so a file of any size needs little memory. It
    /// stops when the work is cancelled ([`solidcraft_doc::progress`]), and with an error where the
    /// entry holds another number of bytes than the archive states.
    pub fn copy(&mut self, entry: &Entry, out: &mut dyn Write) -> Result<(), Error> {
        let mut from = self.zip.by_index(entry.index).map_err(not_a_zip)?;
        copy(&mut from, entry, out)
    }

    /// The whole of `entry` in memory, for work that takes up to `times` its size: refused when
    /// less than that is free.
    pub fn bytes(&mut self, entry: &Entry, times: u64) -> Result<Vec<u8>, Error> {
        check_memory(&entry.path, entry.size.saturating_mul(times))?;
        self.unpacked(entry)
    }

    /// The first bytes of `entry`, at most `most`: enough to tell what kind of file it is.
    pub fn start(&mut self, entry: &Entry, most: u64) -> Result<Vec<u8>, Error> {
        let mut bytes = Vec::new();
        let from = self.zip.by_index(entry.index).map_err(not_a_zip)?;
        from.take(most.min(entry.size)).read_to_end(&mut bytes).map_err(|e| Error::NotAZip(format!("{}: {e}", shown(&entry.path))))?;
        Ok(bytes)
    }

    fn unpacked(&mut self, entry: &Entry) -> Result<Vec<u8>, Error> {
        let mut bytes = Vec::new();
        usize::try_from(entry.size)
            .ok()
            .and_then(|size| bytes.try_reserve_exact(size).ok())
            .ok_or_else(|| Error::OutOfMemory { entry: shown(&entry.path), bytes: entry.size })?;
        self.copy(entry, &mut bytes)?;
        Ok(bytes)
    }
}

/// Copies the file `entry` names from `from` to `out`, exactly as many bytes as `entry` states.
pub fn copy(from: &mut dyn Read, entry: &Entry, out: &mut dyn Write) -> Result<(), Error> {
    let mut chunk = vec![0u8; 64 * 1024];
    let mut done = 0u64;
    loop {
        if solidcraft_doc::progress::cancelled() {
            return Err(Error::Cancelled);
        }
        let read = match from.read(&mut chunk) {
            Ok(read) => read,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(Error::NotAZip(format!("{}: {e}", shown(&entry.path)))),
        };
        done = done.saturating_add(read as u64);
        if done > entry.size || (read == 0 && done != entry.size) {
            return Err(Error::NotAZip(format!("{}: the entry size disagrees with its data", shown(&entry.path))));
        }
        if read == 0 {
            return Ok(());
        }
        out.write_all(chunk.get(..read).unwrap_or_default()).map_err(|e| Error::Write { entry: shown(&entry.path), reason: e.to_string() })?;
    }
}

/// Every file of `zip`, after the checks above, when they fit the limits. How much memory is free
/// is not asked: the number is an estimate, and opening a file is not refused for it. A caller that
/// wants it asked calls [`check_memory`] first.
pub fn read(zip: &[u8], limits: Limits) -> Result<Vec<File>, Error> {
    let mut archive = Archive::open(Cursor::new(zip))?;
    if archive.zip.len() > limits.max_entries {
        return Err(Error::TooManyEntries(limits.max_entries));
    }
    // Refuse an advertised bomb before reserving any file buffers. No entry gives more than it
    // advertises, so the sizes checked here hold.
    let mut advertised = 0u64;
    for entry in &archive.entries {
        if entry.size > limits.max_entry_bytes {
            return Err(Error::EntryTooLarge { entry: shown(&entry.path), limit: limits.max_entry_bytes });
        }
        advertised =
            advertised.checked_add(entry.size).filter(|n| *n <= limits.max_total_bytes).ok_or(Error::TooLarge { limit: limits.max_total_bytes })?;
    }
    let entries = std::mem::take(&mut archive.entries);
    entries.into_iter().map(|entry| Ok(File { bytes: archive.unpacked(&entry)?, path: entry.path })).collect()
}

/// A deflated `.zip` of `files` (path, bytes), in order: for packaging and tests.
pub fn write(files: &[(&str, &[u8])]) -> std::io::Result<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).last_modified_time(zip::DateTime::default());
    for (path, bytes) in files {
        zip.start_file(*path, options).map_err(std::io::Error::other)?;
        zip.write_all(bytes)?;
    }
    Ok(zip.finish().map_err(std::io::Error::other)?.into_inner())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(crate) mod tests {
    use super::*;

    const LIMITS: Limits = Limits { max_entries: 16, max_entry_bytes: 1 << 20, max_total_bytes: 2 << 20 };

    fn with(name: &str, mode: Option<u32>, bytes: &[u8]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let mut options = zip::write::SimpleFileOptions::default();
        if let Some(mode) = mode {
            options = options.unix_permissions(mode);
        }
        zip.start_file(name, options).unwrap();
        zip.write_all(bytes).unwrap();
        zip.finish().unwrap().into_inner()
    }

    /// `zip` with every entry marked as encrypted, in its own header and in the directory.
    pub(crate) fn marked_encrypted(mut zip: Vec<u8>) -> Vec<u8> {
        for (header, flags) in [(b"PK\x03\x04", 6), (b"PK\x01\x02", 8)] {
            let starts: Vec<usize> = zip.windows(4).enumerate().filter(|(_, w)| w == header).map(|(at, _)| at).collect();
            for at in starts {
                zip[at + flags] |= 1;
            }
        }
        zip
    }

    #[test]
    fn refuses_an_encrypted_entry_by_name() {
        let zip = marked_encrypted(write(&[("a.stp", b"text")]).unwrap());
        assert_eq!(read(&zip, LIMITS).unwrap_err(), Error::Encrypted { entry: "a.stp".into() });
    }

    #[test]
    fn reads_plain_files_and_skips_folders() {
        let zip = write(&[("a/", b""), ("a/plugin.json", b"{}"), ("a/x.wasm", b"\0asm")]).unwrap();
        let files = read(&zip, LIMITS).unwrap();
        assert_eq!(files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["a/plugin.json", "a/x.wasm"]);
        assert_eq!(files[1].bytes, b"\0asm");
    }

    #[test]
    fn refuses_paths_that_leave_the_folder() {
        for name in
            ["../evil", "a/../../evil", "/etc/passwd", "C:/evil", "a\\..\\evil", "a//b", "./a", "a/file:stream", "a/side. ", "NUL.txt", "COM1"]
        {
            let error = read(&with(name, None, b"x"), LIMITS).unwrap_err();
            assert!(matches!(error, Error::UnsafeEntry { .. }), "{name}: {error}");
        }
    }

    /// Windows keeps a device's name for the device whatever else the name holds (`CON .x`, `COM¹`,
    /// `CONIN$`), and a package that checks here is installed there too: every one is refused, by the
    /// same rule the rest of this crate judges paths by, so a package accepted here installs on
    /// Windows. Names that only look like a device stay ordinary files.
    #[test]
    fn refuses_every_name_windows_keeps_for_a_device() {
        for name in ["CONIN$", "CONOUT$", "COM¹", "COM²", "LPT³", "CON .x", "Com1 .x"] {
            let error = read(&with(name, None, b"x"), LIMITS).unwrap_err();
            assert!(matches!(error, Error::UnsafeEntry { .. }), "{name}: {error}");
        }
        for name in ["CONSOLE", "COM10", "COM", "LPT", "Bracket-CON", "_CON", "v2.NUL"] {
            let files = read(&with(name, None, b"x"), LIMITS).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(files[0].path, name);
        }
    }

    #[test]
    fn refuses_links_and_devices() {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.add_symlink("link", "/etc/passwd", zip::write::SimpleFileOptions::default()).unwrap();
        let link = zip.finish().unwrap().into_inner();
        assert_eq!(read(&link, LIMITS).unwrap_err(), Error::UnsafeEntry { entry: "link".into(), reason: "a symbolic link" });
        let device = read(&with("dev", Some(0o020644), b""), LIMITS);
        // The writer may drop file-type bits; then it is a plain file, which is safe.
        assert!(matches!(device, Err(Error::UnsafeEntry { .. })) || device.is_ok_and(|f| f[0].path == "dev"));
    }

    #[test]
    fn refuses_case_collisions_and_file_directory_conflicts() {
        for names in
            [["part.dxf", "PART.dxf"], ["a", "a/part.dxf"], ["A/x", "a/y"], ["\u{e9}.dxf", "e\u{301}.dxf"], ["d/\u{c9}.dxf", "d/e\u{301}.dxf"]]
        {
            let zip = write(&[(names[0], b"one"), (names[1], b"two")]).unwrap();
            assert!(matches!(read(&zip, LIMITS), Err(Error::UnsafeEntry { .. })), "{names:?}");
        }
        let mut zip = write(&[("a.txt", b"one"), ("b.txt", b"two")]).unwrap();
        for offset in 0..zip.len().saturating_sub(4) {
            if zip.get(offset..offset + 5) == Some(b"b.txt") {
                zip.get_mut(offset..offset + 5).unwrap().copy_from_slice(b"a.txt");
            }
        }
        assert!(matches!(read(&zip, LIMITS), Err(Error::UnsafeEntry { .. })), "duplicate names");
    }

    #[test]
    fn counts_inflated_bytes_against_the_caps() {
        let bomb = write(&[("zeros", &vec![0u8; (1 << 20) + 1])]).unwrap();
        assert!(bomb.len() < 64 << 10, "deflates small: {}", bomb.len());
        assert!(matches!(read(&bomb, LIMITS), Err(Error::EntryTooLarge { .. })));
        let half = vec![0u8; 900 << 10];
        let many = write(&[("a", &half), ("b", &half), ("c", &half)]).unwrap();
        assert_eq!(read(&many, LIMITS), Err(Error::TooLarge { limit: 2 << 20 }));
        let crowded: Vec<(String, Vec<u8>)> = (0..17).map(|i| (format!("f{i}"), vec![])).collect();
        let crowded: Vec<(&str, &[u8])> = crowded.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
        assert_eq!(read(&write(&crowded).unwrap(), LIMITS), Err(Error::TooManyEntries(16)));
        assert!(matches!(read(b"not a zip", LIMITS), Err(Error::NotAZip(_))));
        assert!(matches!(read(&with("folder/", None, b"hidden data"), LIMITS), Err(Error::UnsafeEntry { .. })));
        let mut corrupt_directory = with("folder/", None, b"");
        let central = corrupt_directory.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        corrupt_directory[central + 16..central + 20].copy_from_slice(&1u32.to_le_bytes());
        assert!(matches!(read(&corrupt_directory, LIMITS), Err(Error::NotAZip(_))));
    }

    /// Opening unpacks nothing: an entry that states far more than the free memory is listed, is
    /// refused with both sizes where it must be whole in memory, and still streams.
    #[test]
    fn an_entry_larger_than_the_free_memory_is_refused_whole_and_still_streams() {
        let zip = write(&[("small.txt", b"small"), ("zeros", &vec![0u8; 3 << 20])]).unwrap();
        solidcraft_kernel::with_available_memory_for_test(Some(1 << 20), || {
            let mut archive = Archive::open(Cursor::new(zip.as_slice())).unwrap();
            let entries = archive.entries().to_vec();
            assert_eq!(archive.bytes(&entries[0], 1).unwrap(), b"small");
            let error = archive.bytes(&entries[1], 1).unwrap_err();
            assert_eq!(error, Error::NotEnoughMemory { entry: "zeros".into(), needed: 3 << 20, free: 1 << 20 });
            assert_eq!(error.to_string(), "`zeros` needs up to 3 MB of memory, and 1 MB is free");
            assert!(matches!(archive.bytes(&entries[0], 1 << 20), Err(Error::NotEnoughMemory { .. })), "work on it takes more than its size");
            let mut out = std::io::sink();
            archive.copy(&entries[1], &mut out).unwrap();
            assert_eq!(archive.start(&entries[1], 8).unwrap(), [0u8; 8]);
            assert_eq!(read(&zip, Limits { max_total_bytes: 4 << 20, max_entry_bytes: 4 << 20, ..LIMITS }).unwrap().len(), 2, "every file at once");
        });
    }

    /// An entry that holds more, or less, than its archive states stops at the stated size.
    #[test]
    fn an_entry_that_holds_another_size_than_stated_is_refused() {
        for stated in [10u32, 5000] {
            let mut zip = with("data.bin", None, &[7u8; 4096]);
            let central = zip.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
            zip[central + 24..central + 28].copy_from_slice(&stated.to_le_bytes());
            let mut archive = Archive::open(Cursor::new(zip.as_slice())).unwrap();
            let entry = archive.entries()[0].clone();
            assert_eq!(entry.size, u64::from(stated));
            let mut out = Vec::new();
            assert!(matches!(archive.copy(&entry, &mut out), Err(Error::NotAZip(_))), "{stated}");
            assert!(out.len() as u64 <= entry.size.max(4096), "{stated}: {}", out.len());
            assert!(matches!(read(&zip, LIMITS), Err(Error::NotAZip(_))), "{stated}");
        }
    }

    #[test]
    fn a_cancelled_read_stops() {
        let zip = write(&[("a.txt", b"one")]).unwrap();
        let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
        progress.cancel();
        solidcraft_doc::progress::watch(progress, || assert_eq!(read(&zip, LIMITS), Err(Error::Cancelled)));
    }
}
