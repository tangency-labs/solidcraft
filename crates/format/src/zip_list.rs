//! Checks a ZIP's list of entries (its central directory) from the records at the end of the file,
//! before the `zip` crate reads the list. The container reader uses it, and so does
//! `solidcraft-design-preview`, so that a preview is read from the same files as a design.
//!
//! [`listed`] is for a design, which this app wrote. An archive of another program is written in more
//! ways (with a program in front of it, or with data after its end), and `zip` finds the list in all
//! of them. [`check`] and [`check_bytes`] refuse none of those for its form: they only bound how much
//! there is to read before the archive's first file is.

use std::io::{Cursor, Read, Seek, SeekFrom};

/// The end record without its comment.
const RECORD: usize = 22;
/// `zip` looks for the end record this far back at most: a comment is shorter than 64 KiB.
const TAIL: u64 = (1 << 16) + 256;
/// The fixed part of a list's entry, before its name.
const ENTRY: u64 = 46;
/// The largest list: 256 bytes for each of 65,534 entries, where a design's take about 100.
const MAX_LIST: u64 = 16 << 20;

const DAMAGED: &str = "damaged ZIP directory";

/// The most entries a list has. One more stands for "see the ZIP64 record", which is read here only
/// for the list's place.
const MAX_ENTRIES: usize = 65_534;

/// How many entries the ZIP in `source` lists, at most `max_entries` and never more than
/// 65,534. `Ok` means that `zip`, told that nothing is in front of the ZIP, reads this
/// list and no other one.
pub fn listed<R: Read + Seek>(source: &mut R, max_entries: usize) -> Result<usize, String> {
    let length = source.seek(SeekFrom::End(0)).map_err(text)?;
    let tail_start = length.saturating_sub(TAIL);
    let tail = bytes(source, tail_start, length - tail_start)?;
    let mut records = tail.windows(4).enumerate().rev().filter(|(_, v)| *v == b"PK\x05\x06").map(|(at, _)| at);
    let at = records.next().ok_or("missing ZIP directory")?;
    let only_record = records.next().is_none();
    let record = tail.get(at..).filter(|v| v.len() >= RECORD).ok_or("truncated ZIP directory")?;
    let record_start = tail_start + at as u64;

    let entries = number(record, 10, 2)?;
    let one_disk = number(record, 4, 2)? == 0 && number(record, 6, 2)? == 0 && number(record, 8, 2)? == entries;
    let whole = record.len() as u64 == RECORD as u64 + number(record, 20, 2)?;
    if entries > max_entries.min(MAX_ENTRIES) as u64 || !one_disk || !whole {
        return Err("too many entries or unsupported ZIP directory".into());
    }
    let (size, start) = (number(record, 12, 4)?, number(record, 16, 4)?);
    // A file of 4 GiB or more can't say where its list is here, and does so in a ZIP64 record.
    let zip64 = if size == u64::from(u32::MAX) || start == u64::from(u32::MAX) { zip64(source, record_start, entries)? } else { None };
    let list = zip64.unwrap_or(List { start, size, end: record_start });
    // Everything from the list to the end record counts, also what a ZIP64 record says it holds.
    let has_room = list.start.checked_add(entries * ENTRY).is_some_and(|end| end <= list.end);
    if !has_room || record_start - list.start > MAX_LIST {
        return Err(DAMAGED.into());
    }
    if entries == 0 {
        return Ok(0);
    }
    if bytes(source, list.start, 4)? != b"PK\x01\x02" {
        return Err(DAMAGED.into());
    }
    // Some programs write more between the list and its record. The file has to have only this
    // record then, so that there is no doubt about which list is meant.
    if list.start.checked_add(list.size) != Some(list.end) && !only_record {
        return Err(DAMAGED.into());
    }
    usize::try_from(entries).map_err(text)
}

/// The most entries of an archive held in memory, those of archives stored in it counted too. No
/// format read here comes near it.
const MOST: usize = 1 << 18;

/// Whether the archive in `bytes` can be opened without reading a list longer than any real one:
/// every entry of a list has a header of its own, wherever a reader finds the list. For a file that
/// is no ZIP, or one `zip` refuses anyway, this is `Ok`: its reader says what is wrong with it.
pub fn check_bytes(bytes: &[u8]) -> Result<(), String> {
    within(bytes, MOST)?;
    let mut source = Cursor::new(bytes);
    stated_within(&mut source, MOST)?;
    // A reader goes through a file a few times at most, however its list is found.
    opens_from(&mut source, (bytes.len() as u64).saturating_mul(4).saturating_add(TAIL))
}

fn within(bytes: &[u8], most: usize) -> Result<(), String> {
    match memchr::memmem::find_iter(bytes, b"PK\x01\x02").nth(most) {
        Some(_) => Err(DAMAGED.into()),
        None => Ok(()),
    }
}

/// [`check_bytes`] for an archive too large to hold in memory: whether `zip` finds and reads its
/// list from as many bytes as the largest list has.
pub fn check<R: Read + Seek + ?Sized>(source: &mut R) -> Result<(), String> {
    stated_within(source, MOST)?;
    opens_from(source, MAX_LIST + TAIL)
}

/// Whether every ZIP64 record `zip` can use states at most `most` entries. The other end record
/// can't state more than 65,535.
fn stated_within<R: Read + Seek + ?Sized>(source: &mut R, most: usize) -> Result<(), String> {
    let length = source.seek(SeekFrom::End(0)).map_err(text)?;
    // The end record is in the last `TAIL` bytes, and no program writes a ZIP64 record of 64 KiB.
    let start = length.saturating_sub(2 * TAIL);
    let tail = bytes(source, start, length - start)?;
    let field = |at: usize, size: usize| number(tail.get(at..).unwrap_or_default(), 0, size);
    // An end record farther back is an inner archive's, whose ZIP64 record can be cut off here.
    let used = |end: &usize| (tail.len() - end) as u64 <= TAIL;
    for end in memchr::memmem::find_iter(&tail, b"PK\x05\x06").filter(used) {
        let Some(locator) = end.checked_sub(20).filter(|&at| tail.get(at..).is_some_and(|v| v.starts_with(b"PK\x06\x07"))) else { continue };
        if tail.len() < end + RECORD || !(field(end + 10, 2)? == 0xffff || field(end + 12, 4)? == 0xffff_ffff || field(end + 16, 4)? == 0xffff_ffff) {
            continue;
        }
        let before = tail.get(..locator).unwrap_or_default();
        let mut found = false;
        for record in memchr::memmem::find_iter(before, b"PK\x06\x06").filter(|at| at + 56 <= locator) {
            // As `zip` has it, the record runs up to the locator.
            if field(record + 4, 8)?.checked_add(12) == Some((locator - record) as u64) {
                found = true;
                if field(record + 32, 8)? > most as u64 {
                    return Err(DAMAGED.into());
                }
            }
        }
        if !found && start > 0 {
            return Err(DAMAGED.into());
        }
    }
    Ok(())
}

fn opens_from<R: Read + Seek + ?Sized>(source: &mut R, bytes: u64) -> Result<(), String> {
    let mut bounded = Bounded { source, left: bytes, over: false };
    // Whatever else is wrong, the archive's own reader tells.
    drop(zip::ZipArchive::new(&mut bounded));
    if bounded.over { Err(DAMAGED.into()) } else { Ok(()) }
}

/// A source that gives `left` more bytes, and then fails.
struct Bounded<'a, R: ?Sized> {
    source: &'a mut R,
    left: u64,
    over: bool,
}

impl<R: Read + ?Sized> Read for Bounded<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let room = usize::try_from(self.left).unwrap_or(usize::MAX).min(buf.len());
        if room == 0 && !buf.is_empty() {
            self.over = true;
            return Err(std::io::Error::other(DAMAGED));
        }
        let read = self.source.read(buf.get_mut(..room).unwrap_or_default())?;
        self.left = self.left.saturating_sub(read as u64);
        Ok(read)
    }
}

impl<R: Seek + ?Sized> Seek for Bounded<'_, R> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.source.seek(to)
    }
}

/// Where a list is, and where the record that tells of it starts.
struct List {
    start: u64,
    size: u64,
    end: u64,
}

/// The list of `entries` entries that the ZIP64 record tells of, if there is one before the end
/// record at `record_start`.
fn zip64<R: Read + Seek>(source: &mut R, record_start: u64, entries: u64) -> Result<Option<List>, String> {
    let Some(locator_start) = record_start.checked_sub(20) else { return Ok(None) };
    let locator = bytes(source, locator_start, 20)?;
    if !locator.starts_with(b"PK\x06\x07") {
        return Ok(None);
    }
    let at = number(&locator, 8, 8)?;
    let room = locator_start.checked_sub(at).filter(|&room| room >= 56).ok_or(DAMAGED)?;
    let record = bytes(source, at, 56)?;
    let one_disk = number(&locator, 4, 4)? == 0 && number(&locator, 16, 4)? <= 1 && number(&record, 16, 8)? == 0;
    let same_count = number(&record, 24, 8)? == entries && number(&record, 32, 8)? == entries;
    let whole = number(&record, 4, 8)?.checked_add(12) == Some(room);
    if !record.starts_with(b"PK\x06\x06") || !one_disk || !same_count || !whole {
        return Err(DAMAGED.into());
    }
    Ok(Some(List { start: number(&record, 48, 8)?, size: number(&record, 40, 8)?, end: at }))
}

/// `count` bytes of `source` from `start`.
fn bytes<R: Read + Seek + ?Sized>(source: &mut R, start: u64, count: u64) -> Result<Vec<u8>, String> {
    source.seek(SeekFrom::Start(start)).map_err(text)?;
    let mut read = Vec::new();
    Read::take(&mut *source, count).read_to_end(&mut read).map_err(text)?;
    if read.len() as u64 == count { Ok(read) } else { Err("truncated ZIP directory".into()) }
}

/// The number written in the `size` bytes of `record` from `at`, the lowest byte first.
fn number(record: &[u8], at: usize, size: usize) -> Result<u64, String> {
    let digits = record.get(at..at + size).ok_or("truncated ZIP directory")?;
    Ok(digits.iter().rev().fold(0, |n, &digit| n << 8 | u64::from(digit)))
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
#[path = "zip_list_tests.rs"]
mod tests;
