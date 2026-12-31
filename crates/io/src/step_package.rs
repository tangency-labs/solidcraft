//! STEP files packed to save space. The CAx Implementor Forum's recommended practice "STEP File
//! Compression" 1.3 defines `.stpZ`: a ZIP archive holding one STEP file, never encrypted. It asks
//! an importer to read GZip too, which many programs write under the same name. `.stpxZ` is the
//! same for one STEP XML file, and `.stpA` an archive of several files that belong together.
//!
//! [`open`] runs before a STEP reader and hands it the plain text of the main file, so any reader,
//! whatever its kernel, reads a packed file as it reads the same file unpacked, and keeps the other
//! files for what the main one names. The first bytes say what a file is, never its name:
//! `part.stp` may hold a ZIP archive and `part.stpZ` plain text. Packed files are untrusted: sizes
//! are counted as the bytes inflate, and nothing is written to the disk.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Write as _};

use crate::{limits, safe_zip, step_anchors, step_xml};

/// Most entries a packed STEP file's archive may have: one STEP file, and what a program or an
/// operating system adds beside it.
const MAX_ENTRIES: usize = 256;

/// Most entries of an archive that holds an assembly and its parts.
const MAX_PACKAGE_ENTRIES: usize = 4096;

/// The file in an archive's top folder that names its main files.
const INDEX: &str = "stpa.ini";

/// The main file of an exchange archive, as ISO 10303-21:2016 names it.
const MAIN_FILE: &str = "ISO-10303.p21";

/// Most file names an error lists.
const MAX_NAMES: usize = 8;

/// Why a packed file gives no STEP text.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Zip(safe_zip::Error),
    #[error("the GZip data is damaged or cut short ({0})")]
    GZip(String),
    #[error("the archive is empty; a packed STEP file holds one STEP file")]
    Empty,
    #[error("the archive holds no STEP file (.step or .stp), only {0}")]
    NoStepFile(String),
    #[error("the archive holds {} STEP files ({}), and a packed STEP file holds only one; unpack it and open the one you need", .0.len(), listed(.0))]
    SeveralStepFiles(Vec<String>),
    /// Several files could be the main one, and nothing in the archive says which.
    #[error("the archive holds {} files that could be the main one ({}); name the one to open with `root`", .0.len(), listed(.0))]
    SeveralRoots(Vec<String>),
    #[error("`root` names `{}`, and the archive holds no such STEP file; it holds {}", step_xml::shown_path(.root), listed(.files))]
    NoSuchRoot { root: String, files: Vec<String> },
    #[error("`root` picks a file out of an archive, and this file is not one")]
    NoArchive,
    #[error("the archive's stpa.ini names {}, and the archive holds no such STEP file; it holds {}. Name the one to open with `root`", listed(.named), listed(.files))]
    IndexNamesNone { named: Vec<String>, files: Vec<String> },
    #[error("unpacking was cancelled")]
    Cancelled,
    #[error("the packed file holds another packed file; unpack it first")]
    Nested,
    #[error("{}", too_large(.limit))]
    TooLarge { limit: u64 },
}

fn too_large(limit: &u64) -> String {
    format!("the file unpacks to more than {}, the limit for STEP and import files. {}", limits::describe(*limit), limits::how_to_raise())
}

/// How a file is packed, by its first bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Packing {
    Zip,
    GZip,
}

impl Packing {
    fn of(bytes: &[u8]) -> Option<Self> {
        // An archive starts with its first file, or, when it has none, with its directory's end.
        if bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06") {
            Some(Self::Zip)
        } else if bytes.starts_with(&[0x1f, 0x8b]) {
            Some(Self::GZip)
        } else {
            None
        }
    }
}

/// Whether `bytes` are a ZIP archive or GZip data.
pub fn is_packed(bytes: &[u8]) -> bool {
    Packing::of(bytes).is_some()
}

/// The files of an archive beside its main one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Package {
    /// The path of the main file in the archive.
    pub root: String,
    files: BTreeMap<String, Vec<u8>>,
}

impl Package {
    /// The file at `path`, with `/` between folders. The main file is not here: it is
    /// [`Opened::bytes`].
    pub fn file(&self, path: &str) -> Option<&[u8]> {
        self.files.get(path).map(Vec::as_slice)
    }
}

/// A STEP file, unpacked ([`open`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opened<'a> {
    /// The main file: STEP text, or STEP XML.
    pub bytes: Cow<'a, [u8]>,
    /// The other files, of a ZIP archive.
    pub package: Option<Package>,
}

/// The STEP text of `bytes`: of a ZIP archive its one STEP file, of GZip data what it inflates to,
/// and anything else as it is. `limit` is the most bytes the file may unpack to. For a file that
/// is one part; [`open`] reads an archive of several.
///
/// # Errors
/// The archive holds no STEP file or several, is encrypted, has an entry whose path is unsafe, is
/// damaged, or unpacks to more than `limit`.
pub fn unpack(bytes: &[u8], limit: u64) -> Result<Cow<'_, [u8]>, Error> {
    let text = match Packing::of(bytes) {
        None => return Ok(Cow::Borrowed(bytes)),
        Some(Packing::Zip) => {
            let (mut step, other) = unzip(bytes, limit, MAX_ENTRIES)?.into_iter().partition::<Vec<_>, _>(is_step_entry);
            match (step.pop(), step.as_slice()) {
                (Some(only), []) => only.bytes,
                (Some(last), rest) => return Err(Error::SeveralStepFiles(rest.iter().chain([&last]).map(|f| f.path.clone()).collect())),
                (None, _) => return Err(no_step_file(&other)),
            }
        }
        Some(Packing::GZip) => gunzip(bytes, limit)?,
    };
    if is_packed(&text) { Err(Error::Nested) } else { Ok(Cow::Owned(text)) }
}

/// Unpack `bytes` and find the main file: the one `root` names by its path in the archive, else the
/// one the archive says it is (its `stpa.ini`, or the name ISO 10303-21 gives it), else the only
/// STEP or STEP XML file, else the only one that no other file of the archive names. When that
/// leaves several, none is taken: the order in an archive means nothing. Anything that is not
/// packed is handed on as it is. The limit is the one in force for STEP files, for all the files
/// together.
///
/// # Errors
/// As [`unpack`], and [`Error::SeveralRoots`] with the files to choose from.
pub fn open<'a>(bytes: &'a [u8], root: Option<&str>) -> Result<Opened<'a>, Error> {
    let limit = limits::max_step_bytes() as u64;
    let packing = Packing::of(bytes);
    if root.is_some() && packing != Some(Packing::Zip) {
        return Err(Error::NoArchive);
    }
    let opened = match packing {
        None => return Ok(Opened { bytes: Cow::Borrowed(bytes), package: None }),
        Some(Packing::GZip) => Opened { bytes: Cow::Owned(gunzip(bytes, limit)?), package: None },
        Some(Packing::Zip) => {
            let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
            let (mut step, mut other) = (Vec::new(), Vec::new());
            for file in unzip(bytes, limit, MAX_PACKAGE_ENTRIES)? {
                if is_step_entry(&file) || is_xml_entry(&file) {
                    step.push(file.path.clone());
                    files.insert(file.path, file.bytes);
                } else {
                    other.push(file);
                }
            }
            if step.is_empty() {
                return Err(no_step_file(&other));
            }
            let index = other.iter().find(|f| f.path.eq_ignore_ascii_case(INDEX)).map(|f| f.bytes.as_slice());
            let root = match root {
                Some(root) if files.contains_key(root) => root.to_owned(),
                Some(root) => return Err(Error::NoSuchRoot { root: root.to_owned(), files: step }),
                None => main_file(&step, &files, index)?,
            };
            let bytes = files.remove(&root).unwrap_or_default();
            Opened { bytes: Cow::Owned(bytes), package: Some(Package { root, files }) }
        }
    };
    if is_packed(&opened.bytes) { Err(Error::Nested) } else { Ok(opened) }
}

/// Which of the STEP files `step`, in the archive's order, is the main one: see [`open`].
fn main_file(step: &[String], files: &BTreeMap<String, Vec<u8>>, index: Option<&[u8]>) -> Result<String, Error> {
    let named = index.map(root_names).transpose()?.unwrap_or_default();
    if !named.is_empty() {
        let mut held: Vec<String> = named.iter().filter(|name| files.contains_key(*name)).cloned().collect();
        return match (held.pop(), held.is_empty()) {
            (Some(only), true) => Ok(only),
            (Some(last), false) => Err(Error::SeveralRoots(held.into_iter().chain([last]).collect())),
            (None, _) => Err(Error::IndexNamesNone { named, files: step.to_vec() }),
        };
    }
    if files.contains_key(MAIN_FILE) {
        return Ok(MAIN_FILE.to_owned());
    }
    if let [only] = step {
        return Ok(only.clone());
    }
    let mut used = BTreeSet::new();
    for (path, bytes) in files {
        if solidcraft_kernel::watch::cancelled() {
            return Err(Error::Cancelled);
        }
        used.extend(step_anchors::named_files(path, bytes).into_iter().filter(|other| other != path));
    }
    let free: Vec<&String> = step.iter().filter(|path| !used.contains(*path)).collect();
    match free.as_slice() {
        [only] => Ok((*only).clone()),
        // Every file is named by another one.
        [] => Err(Error::SeveralRoots(step.to_vec())),
        several => Err(Error::SeveralRoots(several.iter().map(|path| (*path).clone()).collect())),
    }
}

/// The main files an archive's `stpa.ini` names, each once: `Names = "a.stpx" "sub/b.stpx"` under
/// `[root files]`, with `;` before a comment.
fn root_names(index: &[u8]) -> Result<Vec<String>, Error> {
    let text = String::from_utf8_lossy(index);
    let (mut here, mut names, mut known) = (false, Vec::new(), BTreeSet::new());
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if solidcraft_kernel::watch::cancelled() {
            return Err(Error::Cancelled);
        }
        if let Some(section) = line.strip_prefix('[') {
            here = section.split(']').next().is_some_and(|name| name.trim().eq_ignore_ascii_case("root files"));
        } else if let Some((key, value)) = line.split_once('=').filter(|_| here)
            && key.trim().eq_ignore_ascii_case("names")
        {
            let mut quoted = false;
            let comment = value.find(|c| {
                quoted ^= c == '"';
                c == ';' && !quoted
            });
            let value = value.get(..comment.unwrap_or(value.len())).unwrap_or(value);
            // Every second piece is between quotes; a name without them is taken too.
            let pieces = value.split('"').enumerate();
            let given: Vec<&str> = if value.contains('"') {
                pieces.filter(|(i, _)| i % 2 == 1).map(|(_, name)| name.trim()).collect()
            } else {
                value.split_whitespace().collect()
            };
            for name in given.into_iter().filter(|name| !name.is_empty()) {
                let name = name.replace('\\', "/");
                let name = name.strip_prefix("./").unwrap_or(&name).to_owned();
                if known.insert(name.clone()) {
                    names.push(name);
                }
            }
        }
    }
    Ok(names)
}

fn no_step_file(other: &[safe_zip::File]) -> Error {
    if other.is_empty() { Error::Empty } else { Error::NoStepFile(listed(&other.iter().map(|f| f.path.clone()).collect::<Vec<_>>())) }
}

/// Every file of a ZIP archive but what an operating system adds.
fn unzip(bytes: &[u8], limit: u64, max_entries: usize) -> Result<Vec<safe_zip::File>, Error> {
    let limits = safe_zip::Limits { max_entries, max_entry_bytes: limit, max_total_bytes: limit };
    let mut files = safe_zip::read(bytes, limits).map_err(|e| match e {
        safe_zip::Error::EntryTooLarge { .. } | safe_zip::Error::TooLarge { .. } => Error::TooLarge { limit },
        safe_zip::Error::Cancelled => Error::Cancelled,
        e => Error::Zip(e),
    })?;
    files.retain(|f| !is_system_file(&f.path));
    Ok(files)
}

fn gunzip(bytes: &[u8], limit: u64) -> Result<Vec<u8>, Error> {
    let mut text = Vec::new();
    // One more byte than allowed tells a file over the limit from one that just fits.
    safe_zip::inflate(&mut flate2::bufread::MultiGzDecoder::new(bytes), limit, &mut text)
        .map_err(|e| Error::GZip(e.to_string()))?
        .ok_or(Error::Cancelled)?;
    if text.len() as u64 > limit { Err(Error::TooLarge { limit }) } else { Ok(text) }
}

/// What macOS adds to an archive beside each file, under the file's own extension.
fn is_system_file(path: &str) -> bool {
    path.starts_with("__MACOSX/") || path.rsplit('/').next().is_some_and(|name| name.starts_with("._"))
}

/// An entry is a STEP file by its name or, whatever its name, by what it holds.
fn is_step_entry(file: &safe_zip::File) -> bool {
    let named = file.path.rsplit_once('.').is_some_and(|(_, e)| ["step", "stp", "p21"].iter().any(|s| e.eq_ignore_ascii_case(s)));
    named || starts_step(&file.bytes)
}

/// An entry is a STEP XML file by its name; other XML in an archive is not.
fn is_xml_entry(file: &safe_zip::File) -> bool {
    file.path.rsplit_once('.').is_some_and(|(_, e)| e.eq_ignore_ascii_case("stpx"))
}

/// Whether `bytes` start as a STEP file does: `ISO-10303-21`, after a byte order mark, white space
/// and comments, all of which the readers skip.
pub(crate) fn starts_step(bytes: &[u8]) -> bool {
    const MAGIC: &[u8] = b"ISO-10303-21";
    let mut rest = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes).trim_ascii_start();
    while let Some(comment) = rest.strip_prefix(b"/*") {
        let Some(end) = comment.windows(2).position(|w| w == b"*/") else { return false };
        rest = comment.get(end + 2..).unwrap_or_default().trim_ascii_start();
    }
    rest.get(..MAGIC.len()).is_some_and(|start| start.eq_ignore_ascii_case(MAGIC))
}

/// `names` for a message: the first few, then how many more there are.
fn listed(names: &[String]) -> String {
    let mut shown: Vec<String> = names.iter().take(MAX_NAMES).map(|name| name.chars().take(100).collect()).collect();
    if names.len() > MAX_NAMES {
        shown.push(format!("{} more", names.len() - MAX_NAMES));
    }
    shown.join(", ")
}

/// The size a packed file says it unpacks to, without unpacking it; `None` for one that is not
/// packed. Only a claim: for a warning, never for a check.
pub(crate) fn stated_size(bytes: &[u8]) -> Option<u64> {
    match Packing::of(bytes)? {
        Packing::Zip => {
            let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
            let sizes = (0..archive.len().min(MAX_PACKAGE_ENTRIES)).map(|index| archive.by_index_raw(index).map_or(0, |entry| entry.size()));
            Some(sizes.fold(0, u64::saturating_add))
        }
        Packing::GZip => bytes.last_chunk::<4>().map(|size| u64::from(u32::from_le_bytes(*size))),
    }
}

/// `path` as the file is named unpacked: `part.stpZ` and `part.stpA` are `part.stp`, `part.step.gz`
/// is `part.step`, `part.stpxZ` is `part.stpx`, and any other name is itself. An import keeps this
/// name: it holds the unpacked text.
pub fn unpacked_name(path: &str) -> &str {
    let packing = match crate::cad_extension(path).as_deref() {
        Some("stpz" | "stepz" | "stpa" | "stpxz") => "z".len(),
        Some("step.gz" | "stp.gz") => ".gz".len(),
        _ => 0,
    };
    path.get(..path.len().saturating_sub(packing)).unwrap_or(path)
}

/// `text`, a STEP file, packed as the name `path` says: a ZIP archive of one file for `.stpZ` and
/// `.stepZ`, GZip data for `.step.gz` and `.stp.gz`, and as it is for any other name. Nothing of
/// when or where it was packed goes in, so the same text gives the same bytes.
///
/// # Errors
/// The archive could not be written.
pub fn pack<'a>(path: &str, text: &'a [u8]) -> std::io::Result<Cow<'a, [u8]>> {
    let ending = crate::cad_extension(path);
    match ending.as_deref() {
        Some(ending @ ("stpz" | "stepz")) => {
            let name = std::path::Path::new(unpacked_name(path)).file_name().map(|name| name.to_string_lossy().into_owned());
            // A name some systems have no file by would be refused when the archive is read.
            let name = name.filter(|name| safe_zip::checked_path(name).is_ok());
            safe_zip::write(&[(&name.unwrap_or_else(|| format!("part.{}", ending.trim_end_matches('z'))), text)]).map(Cow::Owned)
        }
        Some("step.gz" | "stp.gz") => {
            let mut packed = flate2::GzBuilder::new().write(Vec::new(), flate2::Compression::default());
            packed.write_all(text)?;
            packed.finish().map(Cow::Owned)
        }
        _ => Ok(Cow::Borrowed(text)),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const STEP: &[u8] = b"ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n";
    const LIMIT: u64 = 1 << 16;

    fn gz(bytes: &[u8]) -> Vec<u8> {
        let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        out.write_all(bytes).unwrap();
        out.finish().unwrap()
    }

    fn zipped(files: &[(&str, &[u8])]) -> Vec<u8> {
        safe_zip::write(files).unwrap()
    }

    #[test]
    fn the_first_bytes_say_how_a_file_is_packed() {
        assert!(matches!(unpack(STEP, LIMIT).unwrap(), Cow::Borrowed(text) if text == STEP), "plain text is handed on as it is");
        assert_eq!(unpack(&zipped(&[("part.stp", STEP)]), LIMIT).unwrap(), STEP);
        assert_eq!(unpack(&gz(STEP), LIMIT).unwrap(), STEP);
        // Two GZip members are one file, as `cat a.gz b.gz` makes them.
        let (start, end) = STEP.split_at(20);
        assert_eq!(unpack(&[gz(start), gz(end)].concat(), LIMIT).unwrap(), STEP);
        assert!(is_packed(&gz(STEP)) && is_packed(&zipped(&[])) && !is_packed(STEP) && !is_packed(b""));
    }

    /// The one STEP file is found by its name or its contents, wherever it is in the archive, and
    /// what macOS adds beside it is no second one.
    #[test]
    fn the_only_step_file_of_an_archive_is_found() {
        let marked = [b"\xef\xbb\xbf\r\n/* made by hand */ ".as_slice(), STEP].concat();
        for files in [
            vec![("folder/", b"".as_slice()), ("folder/Part 1.STEP", STEP)],
            vec![("readme.txt", b"about the part"), ("ISO-10303.p21", STEP)],
            vec![("part.stp", STEP), ("__MACOSX/._part.stp", b"\0\x05\x16\x07"), ("._part.stp", b"\0\x05\x16\x07")],
            vec![("notes.pdf", b"%PDF"), ("part", STEP)],
        ] {
            assert_eq!(unpack(&zipped(&files), LIMIT).unwrap(), STEP, "{files:?}");
        }
        assert_eq!(unpack(&zipped(&[("part.txt", marked.as_slice())]), LIMIT).unwrap(), marked);
    }

    #[test]
    fn an_archive_without_exactly_one_step_file_is_refused_by_name() {
        let error = |files: &[(&str, &[u8])]| unpack(&zipped(files), LIMIT).unwrap_err();
        assert_eq!(error(&[]), Error::Empty);
        assert_eq!(error(&[("folder/", b"")]), Error::Empty);
        assert_eq!(error(&[("part.stpx", b"<xml/>"), ("readme.txt", b"")]), Error::NoStepFile("part.stpx, readme.txt".into()));
        let several = error(&[("a.stp", STEP), ("readme.txt", b""), ("sub/b.step", STEP), ("c", STEP)]);
        assert_eq!(several, Error::SeveralStepFiles(vec!["a.stp".into(), "sub/b.step".into(), "c".into()]));
        let many: Vec<String> = (0..12).map(|i| format!("p{i}.stp")).collect();
        let many: Vec<(&str, &[u8])> = many.iter().map(|name| (name.as_str(), STEP)).collect();
        let said = error(&many).to_string();
        assert!(said.contains("12 STEP files (p0.stp") && said.contains("p7.stp, 4 more"), "{said}");
        assert_eq!(error(&[("part.stp", &gz(STEP))]), Error::Nested);
        assert_eq!(unpack(&gz(&zipped(&[("part.stp", STEP)])), LIMIT).unwrap_err(), Error::Nested);
    }

    #[test]
    fn unsafe_encrypted_and_damaged_files_are_refused() {
        for name in ["../part.stp", "/part.stp", "a/../../part.stp"] {
            let error = unpack(&zipped(&[(name, STEP)]), LIMIT).unwrap_err();
            assert!(matches!(&error, Error::Zip(safe_zip::Error::UnsafeEntry { entry, .. }) if entry == name), "{name}: {error}");
        }
        let encrypted = safe_zip::tests::marked_encrypted(zipped(&[("part.stp", STEP)]));
        assert_eq!(unpack(&encrypted, LIMIT).unwrap_err(), Error::Zip(safe_zip::Error::Encrypted { entry: "part.stp".into() }));
        let (whole, archive) = (gz(STEP), zipped(&[("part.stp", STEP)]));
        for cut in [2, 9, whole.len() / 2, whole.len() - 1] {
            let error = unpack(&whole[..cut], LIMIT).unwrap_err();
            assert!(matches!(error, Error::GZip(_)), "{cut} of {} bytes: {error}", whole.len());
        }
        assert!(matches!(unpack(&archive[..archive.len() / 2], LIMIT), Err(Error::Zip(safe_zip::Error::NotAZip(_)))));
    }

    /// The limit is what the file unpacks to, counted as it inflates: what the file says of its own
    /// size changes nothing.
    #[test]
    fn a_file_that_unpacks_past_the_limit_is_refused() {
        let fits = [STEP, &vec![b' '; LIMIT as usize - STEP.len()]].concat();
        let over = [fits.as_slice(), b" "].concat();
        let packers: [fn(&[u8]) -> Vec<u8>; 2] = [gz, |bytes| zipped(&[("part.stp", bytes)])];
        for pack in packers {
            assert_eq!(unpack(&pack(&fits), LIMIT).unwrap().len() as u64, LIMIT);
            let packed = pack(&over);
            assert!((packed.len() as u64) < LIMIT / 8, "packs small: {}", packed.len());
            assert_eq!(unpack(&packed, LIMIT).unwrap_err(), Error::TooLarge { limit: LIMIT });
        }
        let mut lying = gz(&over);
        let size = lying.len() - 4;
        lying[size..].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(unpack(&lying, LIMIT).unwrap_err(), Error::TooLarge { limit: LIMIT }, "a GZip file that says it holds one byte");
        let beside = zipped(&[("part.stp", STEP), ("scan.bin", &fits)]);
        assert_eq!(unpack(&beside, LIMIT).unwrap_err(), Error::TooLarge { limit: LIMIT }, "all the files together");
        let said = Error::TooLarge { limit: 512 << 20 }.to_string();
        assert!(said.contains("more than 512 MB") && said.contains(limits::how_to_raise()), "{said}");
    }

    #[test]
    fn the_size_limit_counts_all_gzip_members_together() {
        let (start, end) = STEP.split_at(STEP.len() / 2);
        let packed = [gz(start), gz(end)].concat();
        let size = STEP.len() as u64;
        assert_eq!(unpack(&packed, size).unwrap(), STEP);
        assert_eq!(unpack(&packed, size - 1).unwrap_err(), Error::TooLarge { limit: size - 1 });
    }

    #[test]
    fn the_size_limit_includes_the_files_beside_the_step_file() {
        let notes = b"part notes";
        let preview = b"preview";
        let archive = zipped(&[("readme.txt", notes), ("part.stp", STEP), ("preview.bin", preview)]);
        let size = (notes.len() + STEP.len() + preview.len()) as u64;
        assert_eq!(unpack(&archive, size).unwrap(), STEP);
        assert_eq!(unpack(&archive, size - 1).unwrap_err(), Error::TooLarge { limit: size - 1 });
    }

    #[test]
    fn a_zip_can_hold_256_entries_including_the_step_file() {
        let names: Vec<_> = (1..=256).map(|i| format!("note{i}.txt")).collect();
        let mut files = vec![("part.stp", STEP)];
        files.extend(names.iter().map(|name| (name.as_str(), b"".as_slice())));
        assert_eq!(unpack(&zipped(&files[..256]), LIMIT).unwrap(), STEP);
        assert_eq!(unpack(&zipped(&files), LIMIT).unwrap_err(), Error::Zip(safe_zip::Error::TooManyEntries(256)));
    }

    #[test]
    fn a_packed_file_states_the_size_it_unpacks_to() {
        assert_eq!(stated_size(&gz(STEP)), Some(STEP.len() as u64));
        assert_eq!(stated_size(&zipped(&[("part.stp", STEP), ("readme.txt", b"four")])), Some(STEP.len() as u64 + 4));
        assert_eq!((stated_size(STEP), stated_size(b"PK\x03\x04"), stated_size(b"\x1f\x8b")), (None, None, None));
    }

    #[test]
    fn a_packed_files_name_is_the_step_files_with_its_ending() {
        for (path, name) in [
            ("/a.stpZ/part.stpZ", "/a.stpZ/part.stp"),
            ("PART.STPZ", "PART.STP"),
            ("part.stepz", "part.step"),
            ("part.v2.step.gz", "part.v2.step"),
            ("part.STP.GZ", "part.STP"),
            ("Assembly.stpA", "Assembly.stp"),
            ("Assembly.stpxZ", "Assembly.stpx"),
            ("part.step", "part.step"),
            ("part.igs.gz", "part.igs.gz"),
            ("part.gz", "part.gz"),
            ("stpz", "stpz"),
        ] {
            assert_eq!(unpacked_name(path), name);
        }
    }

    /// `open`'s main file of an archive of `files`.
    fn main_of(files: &[(&str, &[u8])], root: Option<&str>) -> Result<String, Error> {
        open(&zipped(files), root).map(|opened| {
            let package = opened.package.unwrap();
            assert!(package.file(&package.root).is_none());
            package.root
        })
    }

    fn step_with(section: &str) -> Vec<u8> {
        format!("ISO-10303-21;\nHEADER;\nENDSEC;\n{section}DATA;\nENDSEC;\nEND-ISO-10303-21;\n").into_bytes()
    }

    /// What the archive says of itself goes before what can be found out, and neither is the order.
    #[test]
    fn the_main_file_of_an_archive_is_found_without_a_guess() {
        let top = step_with("REFERENCE;\n#2=<../parts/a%20b.stp#pin>;\nENDSEC;\n");
        let part: &[u8] = &step_with("ANCHOR;\n<pin>=<deep/c.stp#pin>;\nENDSEC;\n");
        let files: [(&str, &[u8]); 3] = [("parts/a b.stp", part), ("top/top.stp", &top), ("parts/deep/c.stp", STEP)];
        let mut other_order = files;
        other_order.reverse();
        for files in [files, other_order] {
            assert_eq!(main_of(&files, None).unwrap(), "top/top.stp", "the one no other names");
            assert_eq!(main_of(&files, Some("parts/a b.stp")).unwrap(), "parts/a b.stp", "the one asked for");
        }
        let two: [(&str, &[u8]); 2] = [("a.stp", STEP), ("sub/b.step", STEP)];
        assert_eq!(main_of(&two, None).unwrap_err(), Error::SeveralRoots(vec!["a.stp".into(), "sub/b.step".into()]));
        let marked = [two.as_slice(), &[("ISO-10303.p21", STEP)]].concat();
        assert_eq!(main_of(&marked, None).unwrap(), "ISO-10303.p21");
        let index = b"; made by hand\r\n[scenegraph]\r\nNames = \"a.stp\"\r\n[Root Files]\r\nnames = \"sub\\b.step\"\r\n".as_slice();
        assert_eq!(main_of(&[marked.as_slice(), &[("stpa.ini", index)]].concat(), None).unwrap(), "sub/b.step", "the index goes first");
        // Each names the other.
        let circle = [step_with("REFERENCE;\n#2=<b.stp#x>;\nENDSEC;\n"), step_with("REFERENCE;\n#2=<a.stp#x>;\nENDSEC;\n")];
        let error = main_of(&[("a.stp", &circle[0]), ("b.stp", &circle[1])], None).unwrap_err();
        assert_eq!(error, Error::SeveralRoots(vec!["a.stp".into(), "b.stp".into()]));
    }

    /// A package may hold more files than an archive of one part, and has a limit of its own. What is
    /// packed twice is not opened in it either.
    #[test]
    fn a_package_has_limits_of_its_own() {
        let names: Vec<_> = (1..=4096).map(|i| format!("note{i}.txt")).collect();
        let mut files = vec![("part.stp", STEP)];
        files.extend(names.iter().map(|name| (name.as_str(), b"".as_slice())));
        assert_eq!(main_of(&files[..4096], None).unwrap(), "part.stp");
        assert_eq!(main_of(&files, None).unwrap_err(), Error::Zip(safe_zip::Error::TooManyEntries(4096)));
        for inner in [gz(STEP), zipped(&[("part.stp", STEP)])] {
            assert_eq!(main_of(&[("part.stp", &inner)], None).unwrap_err(), Error::Nested);
        }
    }

    #[test]
    fn a_main_file_that_is_not_there_is_refused_by_name() {
        let two: [(&str, &[u8]); 2] = [("a.stp", STEP), ("b.stp", STEP)];
        let names = || vec!["a.stp".to_owned(), "b.stp".to_owned()];
        assert_eq!(main_of(&two, Some("c.stp")).unwrap_err(), Error::NoSuchRoot { root: "c.stp".into(), files: names() });
        let index = |text: &'static str| main_of(&[two.as_slice(), &[("stpa.ini", text.as_bytes())]].concat(), None);
        assert_eq!(index("[root files]\nNames = \"c.stp\"\n").unwrap_err(), Error::IndexNamesNone { named: vec!["c.stp".into()], files: names() });
        assert_eq!(index("[root files]\nNames = \"b.stp\" \"a.stp\"").unwrap_err(), Error::SeveralRoots(vec!["b.stp".into(), "a.stp".into()]));
        assert_eq!(index("[root files]\nNames = b.stp ; the lid").unwrap(), "b.stp");
        assert_eq!(index("[root files]\nNames = b.stp ; before that \"a.stp\"").unwrap(), "b.stp");
        assert_eq!(index("[root files]\nNames = \"b.stp\" ; before that \"a.stp\"").unwrap(), "b.stp");
        let named = index("[root files]\nNames = \"a;b.stp\" \"c.stp\" \"a;b.stp\"").unwrap_err();
        assert_eq!(named, Error::IndexNamesNone { named: vec!["a;b.stp".into(), "c.stp".into()], files: names() });
        assert_eq!(index("[root files]\nNames =").unwrap_err(), Error::SeveralRoots(names()), "an index that names nothing");
        assert_eq!(open(STEP, Some("a.stp")).unwrap_err(), Error::NoArchive);
        assert_eq!(open(&gz(STEP), Some("a.stp")).unwrap_err(), Error::NoArchive);
    }

    /// A watch that asks to stop at its `after`th look.
    struct StopAt {
        after: usize,
        looks: std::sync::atomic::AtomicUsize,
    }

    impl solidcraft_kernel::watch::Watch for StopAt {
        fn cancelled(&self) -> bool {
            self.looks.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= self.after
        }
        fn progress(&self, _: &'static str, _: usize, _: usize) {}
    }

    /// Many names are read in one pass, each once and in their order, and a cancelled read ends on the way.
    #[test]
    fn a_long_index_is_read_once_and_can_be_cancelled() {
        let mut text = String::from("[root files]\n");
        (0..20_000).chain(0..20_000).for_each(|n| text.push_str(&format!("Names = {n}.stp\n")));
        let names = root_names(text.as_bytes()).unwrap();
        assert_eq!(names.len(), 20_000);
        assert!(names.iter().enumerate().all(|(n, name)| *name == format!("{n}.stp")));
        let watch = std::sync::Arc::new(StopAt { after: 3, looks: Default::default() });
        let stopped = solidcraft_kernel::watch::watching(watch.clone(), || root_names(text.as_bytes()));
        assert_eq!(stopped.unwrap_err(), Error::Cancelled);
        assert_eq!(watch.looks.load(std::sync::atomic::Ordering::Relaxed), 4);
    }

    /// 8 MB that pack to a few KB stop on the way, not when they are all there.
    #[test]
    fn unpacking_stops_when_it_is_cancelled() {
        let long = [STEP, &vec![b' '; 8 << 20]].concat();
        for packed in [gz(&long), zipped(&[("part.stp", &long)])] {
            assert_eq!(open(&packed, None).unwrap().bytes.len(), long.len());
            for after in [0, 3] {
                let watch = std::sync::Arc::new(StopAt { after, looks: Default::default() });
                let opened = solidcraft_kernel::watch::watching(watch.clone(), || open(&packed, None));
                assert_eq!(opened.unwrap_err(), Error::Cancelled);
                assert_eq!(watch.looks.load(std::sync::atomic::Ordering::Relaxed), after + 1);
            }
        }
    }

    #[test]
    fn a_packed_export_holds_the_file_under_its_own_name() {
        let entries = |packed: &[u8]| {
            let mut archive = zip::ZipArchive::new(Cursor::new(packed)).unwrap();
            let names: Vec<String> = archive.file_names().map(|name| name.unwrap().into_owned()).collect();
            let mut text = Vec::new();
            std::io::Read::read_to_end(&mut archive.by_index(0).unwrap(), &mut text).unwrap();
            (names, text)
        };
        for (path, name) in [("/out/Part 1.stpZ", "Part 1.stp"), ("a.v2.STEPZ", "a.v2.STEP"), ("con.stpz", "part.stp")] {
            let packed = pack(path, STEP).unwrap();
            assert_eq!(entries(&packed), (vec![name.to_owned()], STEP.to_vec()), "{path}");
            assert_eq!(packed, pack(path, STEP).unwrap(), "the same bytes each time");
            assert_eq!(unpack(&packed, LIMIT).unwrap(), STEP);
        }
        for path in ["part.step.gz", "PART.STP.GZ"] {
            let packed = pack(path, STEP).unwrap();
            // RFC 1952: no flags, so no name, and no time.
            assert_eq!(packed[..8], [0x1f, 0x8b, 8, 0, 0, 0, 0, 0], "{path}");
            assert_eq!(unpack(&packed, LIMIT).unwrap(), STEP);
        }
        for path in ["part.step", "part.stp", "part.gz", "part.txt", "part"] {
            assert!(matches!(pack(path, STEP).unwrap(), Cow::Borrowed(text) if text == STEP), "{path}");
        }
    }
}
