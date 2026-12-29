//! Checks a ZIP's list of entries (its central directory) from the records at the end of the file,
//! before the `zip` crate reads the list. The container reader uses it, and so does
//! `solidcraft-design-preview`, which includes this file: it is loaded by file managers and does
//! without the rest of this crate.

use std::io::{Read, Seek, SeekFrom};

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
/// [`MAX_ENTRIES`]. `Ok` means that `zip`, told that nothing is in front of the ZIP, reads this
/// list and no other one.
pub(crate) fn listed<R: Read + Seek>(source: &mut R, max_entries: usize) -> Result<usize, String> {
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
fn bytes<R: Read + Seek>(source: &mut R, start: u64, count: u64) -> Result<Vec<u8>, String> {
    source.seek(SeekFrom::Start(start)).map_err(text)?;
    let mut read = Vec::new();
    source.by_ref().take(count).read_to_end(&mut read).map_err(text)?;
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
