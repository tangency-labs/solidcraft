use std::io::Write;

use zip::write::SimpleFileOptions;

use super::*;

/// A ZIP of these stored parts.
fn package(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, bytes) in parts {
        zip.start_file(*name, stored).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn check(file: &[u8]) -> Result<usize, String> {
    listed(&mut Cursor::new(file), 100)
}

/// How many entries `zip` reads, told that nothing is in front of the ZIP.
fn read(file: &[u8]) -> Option<usize> {
    let config = zip::read::Config { archive_offset: zip::read::ArchiveOffset::Known(0) };
    zip::ZipArchive::with_config(config, Cursor::new(file)).ok().map(|zip| zip.len())
}

fn put(file: &mut [u8], at: usize, bytes: &[u8]) {
    file[at..at + bytes.len()].copy_from_slice(bytes);
}

/// `file` with `extra` between its list and its end record, as some programs write.
fn with_more_after_the_list(file: &[u8], extra: &[u8]) -> Vec<u8> {
    let (body, record) = file.split_at(file.len() - RECORD);
    [body, extra, record].concat()
}

/// `file` with its list told of by a ZIP64 record, as a file of 4 GiB or more has it.
fn as_zip64(file: &[u8]) -> Vec<u8> {
    let end = file.len() - RECORD;
    let field = |at: usize, size: usize| number(&file[end..], at, size).unwrap().to_le_bytes();
    let mut more = [b"PK\x06\x06".as_slice(), &44_u64.to_le_bytes(), &[45, 0, 45, 0], &[0; 8]].concat();
    for value in [field(8, 2), field(10, 2), field(12, 4), field(16, 4)] {
        more.extend(value);
    }
    more.extend([b"PK\x06\x07".as_slice(), &[0; 4], &(end as u64).to_le_bytes(), &1_u32.to_le_bytes()].concat());
    let mut file = with_more_after_the_list(file, &more);
    let end = file.len() - RECORD;
    put(&mut file, end + 12, &[0xff; 8]);
    file
}

/// Every form a design can have is read: as written here, empty, with a comment, as a file of
/// 4 GiB or more is written, and with more between the list and its record.
#[test]
fn whole_lists_are_read() {
    let two = package(&[("a", b"1"), ("b", b"2")]);
    let mut comment = two.clone();
    let end = comment.len();
    put(&mut comment, end - 2, &5_u16.to_le_bytes());
    comment.extend(b"hello");
    let inner = package(&[("a", b"1"), ("inner.zip", &two)]);
    for (name, file, entries) in [
        ("plain", two.clone(), 2),
        ("empty", package(&[]), 0),
        ("comment", comment, 2),
        ("ZIP64", as_zip64(&two), 2),
        ("ZIP in a part", inner.clone(), 2),
        ("ZIP in a part, ZIP64", as_zip64(&inner), 2),
        ("more after the list", with_more_after_the_list(&two, &[0; 76]), 2),
    ] {
        assert_eq!(check(&file), Ok(entries), "{name}");
        assert_eq!(read(&file), Some(entries), "{name}");
    }
    assert!(listed(&mut Cursor::new(&two), 1).is_err(), "more than the limit");
}

/// A list that isn't where its record says, or of another length, is refused.
#[test]
fn damaged_lists_are_refused() {
    let two = package(&[("a", b"1"), ("b", b"2")]);
    let (end, start) = (two.len() - RECORD, number(&two[two.len() - RECORD..], 16, 4).unwrap());
    let changed = |at: usize, bytes: &[u8]| {
        let mut file = two.clone();
        put(&mut file, end + at, bytes);
        file
    };
    let zip64 = as_zip64(&two);
    let mut other_count = zip64.clone();
    put(&mut other_count, end + 24, &[3, 0, 0, 0, 0, 0, 0, 0, 3]);
    let mut other_place = zip64.clone();
    put(&mut other_place, end + 48, &(start + 1).to_le_bytes());
    let inner = package(&[("a", b"1"), ("inner.zip", &two)]);
    for (name, file) in [
        ("no record", two[..end].to_vec()),
        ("cut short", two[..two.len() - 1].to_vec()),
        ("other count on this disk", changed(8, &[3])),
        ("a second disk", changed(4, &[1])),
        ("list starts later", changed(16, &(start as u32 + 1).to_le_bytes())),
        ("list starts past the end", changed(16, &(end as u32 + 1).to_le_bytes())),
        ("more entries than fit", changed(8, &[9, 0, 9, 0])),
        ("ZIP64, other count", other_count),
        ("ZIP64, list starts later", other_place),
        ("two records and more after the list", with_more_after_the_list(&inner, &[0; 76])),
    ] {
        assert!(check(&file).is_err(), "{name}");
    }
}

/// A list longer than any design's is refused, and only the ends of it are read.
#[test]
fn a_list_too_long_is_refused_unread() {
    let names: Vec<String> = (0..300).map(|i| format!("{i:0>60000}")).collect();
    let file = package(&names.iter().map(|name| (name.as_str(), b"".as_slice())).collect::<Vec<_>>());
    assert_eq!(listed(&mut Cursor::new(&file), 1000), Err(DAMAGED.into()));
}

/// What stands between the list and the end record is bounded too, also for a list of no entries:
/// here a ZIP64 record that says it is long.
#[test]
fn a_record_too_long_is_refused() {
    let empty = as_zip64(&package(&[]));
    assert_eq!(check(&empty), Ok(0));
    let longer = |extra: usize| {
        let mut file = empty.clone();
        put(&mut file, 4, &(44 + extra as u64).to_le_bytes());
        file.splice(56..56, std::iter::repeat_n(0, extra));
        file
    };
    assert_eq!(check(&longer(1000)), Ok(0));
    assert_eq!(read(&longer(1000)), Some(0));
    assert_eq!(check(&longer(MAX_LIST as usize)), Err(DAMAGED.into()));
}

/// A count that stands for a ZIP64 record's is refused, whatever limit is asked for.
#[test]
fn a_count_that_stands_for_another_is_refused() {
    let mut file = package(&[("a", b"1")]);
    let end = file.len() - RECORD;
    put(&mut file, end + 8, &[0xff; 4]);
    let refused = listed(&mut Cursor::new(&file), usize::MAX).unwrap_err();
    assert_eq!(refused, "too many entries or unsupported ZIP directory");
}

/// Whatever one byte of the records or the list is changed to, `zip` never reads another number of
/// entries than the check allowed.
#[test]
fn zip_reads_the_list_that_was_checked() {
    let two = package(&[("a", b"1"), ("b", b"2")]);
    let inner = package(&[("a", b"1"), ("inner.zip", &two), ("c", b"3")]);
    let (mut allowed, mut refused) = (0, 0);
    for file in [inner.clone(), as_zip64(&inner), with_more_after_the_list(&two, &[0; 76])] {
        for at in 0..file.len() {
            for value in [0, 1, 2, 3, 0x50, 0x7f, 0xff, file[at] ^ 1, file[at].wrapping_add(16)] {
                let mut changed = file.clone();
                changed[at] = value;
                match check(&changed) {
                    Ok(entries) => {
                        assert!(read(&changed).is_none_or(|n| n <= entries), "byte {at} as {value}");
                        allowed += 1;
                    }
                    Err(_) => refused += 1,
                }
            }
        }
    }
    assert!(allowed > 500 && refused > 500, "{allowed} allowed, {refused} refused");
}

/// An archive of another program is never refused for its form: with a program in front, with a
/// comment or other data after its end, with more after the list, as ZIP64, or no ZIP at all.
#[test]
fn every_form_of_another_programs_archive_is_let_through() {
    let two = package(&[("a", b"1"), ("b", b"2")]);
    let in_front = [&[7; 5000], two.as_slice()].concat();
    let behind = [two.as_slice(), &[7; 5000]].concat();
    for (name, file, entries) in [
        ("plain", two.clone(), 2),
        ("empty", package(&[]), 0),
        ("a program in front", in_front, 2),
        ("data after the end", behind, 2),
        ("more after the list", with_more_after_the_list(&two, &[0; 76]), 2),
        ("ZIP64", as_zip64(&two), 2),
        ("ZIP64, a program in front", [&[7; 5000], as_zip64(&two).as_slice()].concat(), 2),
    ] {
        assert_eq!(zip::ZipArchive::new(Cursor::new(&file)).unwrap().len(), entries, "{name}");
        assert_eq!((check_bytes(&file), super::check(&mut Cursor::new(&file))), (Ok(()), Ok(())), "{name}");
    }
    assert_eq!((check_bytes(b"text"), super::check(&mut Cursor::new(b"text"))), (Ok(()), Ok(())));
}

/// A ZIP64 archive stored in another one is let through wherever its end lies, also where the last
/// part of the file that is looked at starts between its two end records.
#[test]
fn an_archive_in_an_archive_is_let_through_wherever_it_ends() {
    let inner = as_zip64(&package(&[("a", b"1"), ("b", b"2")]));
    let before = vec![0; 3 * TAIL as usize];
    // What follows the inner archive when there is nothing after it: the list and the end record.
    let list = package(&[("before", &before), ("inner", &inner), ("after", b"")]).len() - before.len() - inner.len();
    for window in [1, 2] {
        let mut cut_off = 0;
        for past in 0..300 {
            let after = vec![0; window * TAIL as usize - list - 100 + past];
            let file = package(&[("before", &before), ("inner", &inner), ("after", &after)]);
            assert_eq!(zip::ZipArchive::new(Cursor::new(&file)).unwrap().len(), 3);
            assert_eq!((check_bytes(&file), super::check(&mut Cursor::new(&file))), (Ok(()), Ok(())), "{window} {past}");
            let start = file.len() - window * TAIL as usize;
            let of = |mark: &[u8]| memchr::memmem::find(&file, mark).unwrap();
            cut_off += usize::from((of(b"PK\x06\x06") + 1..=of(b"PK\x06\x07")).contains(&start));
        }
        assert!(cut_off > 50, "{window}: {cut_off}");
    }
}

/// One entry more than the most, or a list that takes more bytes than the most, is refused.
#[test]
fn another_programs_archive_is_bounded() {
    let three = package(&[("a", b"1"), ("b", b"2"), ("c", b"3")]);
    assert_eq!((within(&three, 3), within(&three, 2)), (Ok(()), Err(DAMAGED.into())));
    let zip64 = as_zip64(&three);
    let stated = |most| stated_within(&mut Cursor::new(&zip64), most);
    assert_eq!((stated(3), stated(2)), (Ok(()), Err(DAMAGED.into())));
    // The end record is looked for in all of this small file, and then the list is read.
    let needed = 2 * three.len() as u64;
    assert_eq!(opens_from(&mut Cursor::new(&three), needed), Ok(()));
    assert_eq!(opens_from(&mut Cursor::new(&three), three.len() as u64), Err(DAMAGED.into()));
}
