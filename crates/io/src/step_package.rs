//! STEP files packed to save space. The CAx Implementor Forum's recommended practice "STEP File
//! Compression" 1.3 defines `.stpZ`: a ZIP archive holding one STEP file, never encrypted. It asks
//! an importer to read GZip too, which many programs write under the same name.
//!
//! [`unpack`] runs before a STEP reader and hands it the plain text, so any reader, whatever its
//! kernel, reads a packed file as it reads the same file unpacked. The first bytes say what a file
//! is, never its name: `part.stp` may hold a ZIP archive and `part.stpZ` plain text. Packed files
//! are untrusted: sizes are counted as the bytes inflate, and nothing is written to the disk.

use std::borrow::Cow;
use std::io::{Cursor, Read as _};

use crate::{limits, safe_zip};

/// Most entries a packed STEP file's archive may have: one STEP file, and what a program or an
/// operating system adds beside it.
const MAX_ENTRIES: usize = 256;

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
    #[error("the archive holds {count} STEP files ({names}), and a packed STEP file holds only one; unpack it and open the one you need")]
    SeveralStepFiles { count: usize, names: String },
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

/// The STEP text of `bytes`: of a ZIP archive its one STEP file, of GZip data what it inflates to,
/// and anything else as it is. `limit` is the most bytes the file may unpack to.
///
/// # Errors
/// The archive holds no STEP file or several, is encrypted, has an entry whose path is unsafe, is
/// damaged, or unpacks to more than `limit`.
pub fn unpack(bytes: &[u8], limit: u64) -> Result<Cow<'_, [u8]>, Error> {
    let text = match Packing::of(bytes) {
        None => return Ok(Cow::Borrowed(bytes)),
        Some(Packing::Zip) => unzip(bytes, limit)?,
        Some(Packing::GZip) => gunzip(bytes, limit)?,
    };
    if is_packed(&text) { Err(Error::Nested) } else { Ok(Cow::Owned(text)) }
}

/// [`unpack`] with the limit in force for STEP files, for a file about to be read.
///
/// # Errors
/// As [`unpack`].
pub fn step_file(bytes: &[u8]) -> Result<Cow<'_, [u8]>, Error> {
    unpack(bytes, limits::max_step_bytes() as u64)
}

fn unzip(bytes: &[u8], limit: u64) -> Result<Vec<u8>, Error> {
    let limits = safe_zip::Limits { max_entries: MAX_ENTRIES, max_entry_bytes: limit, max_total_bytes: limit };
    let files = safe_zip::read(bytes, limits).map_err(|e| match e {
        safe_zip::Error::EntryTooLarge { .. } | safe_zip::Error::TooLarge { .. } => Error::TooLarge { limit },
        e => Error::Zip(e),
    })?;
    let (mut step, other): (Vec<_>, Vec<_>) = files.into_iter().filter(|f| !is_system_file(&f.path)).partition(is_step_entry);
    match (step.pop(), step.as_slice()) {
        (Some(only), []) => Ok(only.bytes),
        (Some(last), rest) => {
            let names = listed(rest.iter().chain([&last]));
            Err(Error::SeveralStepFiles { count: rest.len() + 1, names })
        }
        (None, _) if other.is_empty() => Err(Error::Empty),
        (None, _) => Err(Error::NoStepFile(listed(other.iter()))),
    }
}

fn gunzip(bytes: &[u8], limit: u64) -> Result<Vec<u8>, Error> {
    let mut text = Vec::new();
    // One more byte than allowed tells a file over the limit from one that just fits.
    let read = flate2::bufread::MultiGzDecoder::new(bytes).take(limit.saturating_add(1)).read_to_end(&mut text);
    read.map_err(|e| Error::GZip(e.to_string()))?;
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

/// The names of `files` for a message: the first few, then how many more there are.
fn listed<'a>(files: impl Iterator<Item = &'a safe_zip::File>) -> String {
    let names: Vec<&str> = files.map(|f| f.path.as_str()).collect();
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
            solidcraft_format::zip_list::check_bytes(bytes).ok()?;
            let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
            let sizes = (0..archive.len().min(MAX_ENTRIES)).map(|index| archive.by_index_raw(index).map_or(0, |entry| entry.size()));
            Some(sizes.fold(0, u64::saturating_add))
        }
        Packing::GZip => bytes.last_chunk::<4>().map(|size| u64::from(u32::from_le_bytes(*size))),
    }
}

/// `path` as the file is named unpacked: `part.stpZ` is `part.stp`, `part.step.gz` is `part.step`,
/// and any other name is itself. An import keeps this name: it holds the unpacked text.
pub fn unpacked_name(path: &str) -> &str {
    let packing = match crate::cad_extension(path).as_deref() {
        Some("stpz" | "stepz") => "z".len(),
        Some("step.gz" | "stp.gz") => ".gz".len(),
        _ => 0,
    };
    path.get(..path.len().saturating_sub(packing)).unwrap_or(path)
}

/// Why SolidCraft does not read the STEP package or packed STEP XML file named `path`, by its
/// extension; `None` for any other file.
pub fn unread_kind(path: &str) -> Option<&'static str> {
    match crate::cad_extension(path)?.as_str() {
        "stpa" => Some(
            "a .stpA archive holds several STEP files that belong together, and SolidCraft does not read it yet; unpack it and open the STEP file you need",
        ),
        "stpxz" => Some("a .stpxZ file holds STEP data as XML, packed, and SolidCraft does not read it yet; unpack it and open the .stpx file in it"),
        _ => None,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::io::Write as _;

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
        assert_eq!(several, Error::SeveralStepFiles { count: 3, names: "a.stp, sub/b.step, c".into() });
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
            ("part.step", "part.step"),
            ("part.igs.gz", "part.igs.gz"),
            ("part.gz", "part.gz"),
            ("stpz", "stpz"),
        ] {
            assert_eq!(unpacked_name(path), name);
        }
        assert!(unread_kind("a.stpA").is_some_and(|why| why.contains(".stpA")));
        assert!(unread_kind("a.STPXZ").is_some() && unread_kind("a.stpx").is_none() && unread_kind("a.stpZ").is_none());
    }
}
