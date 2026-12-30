use super::*;

const LIMITS: Limits = Limits {
    max_entries: 8,
    max_expanded: || 1 << 20,
    part_limit: |name| if name.ends_with(".big") { 1 << 20 } else { 1024 },
    level: |_, _| 1,
    check_size: |length| if length <= 1 << 20 { Ok(()) } else { Err("too large".into()) },
    cancelled: None,
};

/// Parts and blobs written are read back as they were; a blob is stored once, named by its hash,
/// and checked against it.
#[test]
fn parts_and_blobs_read_back() {
    let mut writer = Writer::new(LIMITS);
    writer.part("document.json", br#"{"a":1}"#, true).unwrap();
    let first = writer.blob(b"payload", "bin", false).unwrap();
    let again = writer.blob(b"payload", "bin", true).unwrap();
    assert_eq!(first, again, "the same payload is one blob");
    assert_eq!(first, Value::String(format!("blobs/{}.bin", digest(b"payload"))));
    let bytes = writer.finish().unwrap();
    assert!(is_container(&bytes));
    let mut reader = Reader::new(Cursor::new(bytes), LIMITS).unwrap();
    assert_eq!(reader.part_names().len(), 2);
    assert!(reader.has_part("document.json") && !reader.has_part("other.json"));
    assert_eq!(&*reader.document(64).unwrap(), br#"{"a":1}"#);
    let reference = serde_json::json!({"blob": first});
    assert_eq!(reader.blob(&reference, "blob", "bin").unwrap(), b"payload");
    assert!(reader.blob(&reference, "blob", "png").is_err(), "another extension");
    assert_eq!(reader.hydrated, 7);
    reader.hydrated = (LIMITS.max_expanded)();
    assert!(reader.blob(&reference, "blob", "bin").unwrap_err().to_string().contains("resolved payloads too large"));
}

/// A part past its limit, or more entries than the limit, are refused as they are written.
#[test]
fn budgets_are_kept_when_writing() {
    let mut writer = Writer::new(LIMITS);
    assert_eq!(writer.part("small.json", &[0; 1025], false), Err(FormatError::Invalid("part too large".into())));
    assert!(writer.part("large.big", &[0; 1025], true).is_ok());
    for i in 0..7 {
        writer.part(&format!("{i}.json"), b"x", false).unwrap();
    }
    let refused = writer.part("one-more.json", b"x", false).unwrap_err().to_string();
    assert_eq!(refused, "too many parts for one file, which holds at most 8");
    assert!(!writer.room(1, 0, 1 << 20), "no room for an entry past the limit");
}

/// A part that holds more bytes packed once more counts as those bytes on both sides: the writer
/// leaves the other parts only the room the reader has for them.
#[test]
fn a_part_packed_once_more_counts_unpacked() {
    let limit = (LIMITS.max_expanded)();
    let mut writer = Writer::new(LIMITS);
    writer.part("bodies.big", &[0; 1000], false).unwrap();
    writer.count_unpacked(1000, 500);
    assert_eq!(writer.expanded_space(1), limit - 1000, "never less than it is stored");
    writer.count_unpacked(1000, limit - 24);
    assert_eq!(writer.expanded_space(1), 24);
    writer.part("rest.json", &[0; 24], false).unwrap();
    let bytes = writer.finish().unwrap();
    let reader = Reader::new(Cursor::new(bytes), LIMITS).unwrap();
    assert!(reader.has_room_unpacked(1000, limit - 24));
    assert!(!reader.has_room_unpacked(1000, limit - 23));
    assert!(!reader.has_room_unpacked(1000, usize::MAX));
}

/// A name that is not UTF-8 is read as code page 437. Looking up such names, or names the
/// container lacks, takes no longer for the other parts it holds: with a search through all of
/// them for each, this took minutes.
#[test]
fn parts_with_old_names_are_found_at_once() {
    const COUNT: usize = 30_000;
    let limits = Limits { max_entries: 65_534, max_expanded: || 64 << 20, check_size: |_| Ok(()), ..LIMITS };
    let mut writer = Writer::new(limits);
    for i in 0..COUNT {
        writer.part(&format!("future/#{i}"), i.to_string().as_bytes(), false).unwrap();
    }
    let mut bytes = writer.finish().unwrap();
    let names: Vec<_> = bytes.windows(8).enumerate().filter_map(|(at, v)| (v == b"future/#").then_some(at)).collect();
    assert_eq!(names.len(), 2 * COUNT, "in front of each part and in the directory");
    for at in names {
        bytes[at + 7] = 0x82;
    }
    let mut reader = Reader::new(Cursor::new(bytes), limits).unwrap();
    let start = std::time::Instant::now();
    for i in 0..COUNT {
        assert_eq!(reader.limited_part(&format!("future/é{i}"), 16).unwrap(), i.to_string().as_bytes());
        assert!(!reader.has_part(&format!("future/#{i}")));
    }
    assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
    let missing = reader.limited_part("missing", 16).unwrap_err().to_string();
    assert!(missing.starts_with("required part `missing`: "), "{missing}");
}

#[test]
fn a_refused_part_does_not_consume_space_or_reserve_its_name() {
    let limits = Limits { max_expanded: || 8, ..LIMITS };
    let mut writer = Writer::new(limits);
    writer.part("document.json", b"123456", false).unwrap();
    assert!(writer.part("extra.bin", b"123", false).is_err());
    assert_eq!(writer.expanded_space(1), 2);
    writer.part("extra.bin", b"12", false).unwrap();
    let mut reader = Reader::new(Cursor::new(writer.finish().unwrap()), limits).unwrap();
    assert_eq!(reader.limited_part("extra.bin", 2).unwrap(), b"12");
}

#[test]
fn a_refused_blob_copy_does_not_consume_the_writer_budgets() {
    let mut source = Writer::new(LIMITS);
    let reference = source.blob(b"123", "bin", false).unwrap();
    let mut source = Reader::new(Cursor::new(source.finish().unwrap()), LIMITS).unwrap();

    let limits = Limits { max_expanded: || 8, ..LIMITS };
    let mut writer = Writer::new(limits);
    writer.part("document.json", b"123456", false).unwrap();
    assert!(writer.blob_reusing(b"123", "bin", false, Some(&mut source)).is_err());
    assert_eq!(writer.expanded_space(1), 2);
    assert_eq!(writer.resolved, 0);
    let small = writer.blob(b"12", "bin", false).unwrap();
    let mut reader = Reader::new(Cursor::new(writer.finish().unwrap()), limits).unwrap();
    assert!(!reader.has_part(reference.as_str().unwrap()));
    assert_eq!(reader.blob(&serde_json::json!({"blob": small}), "blob", "bin").unwrap(), b"12");
}

/// A thumbnail is kept only for the file it shows.
#[test]
fn a_thumbnail_is_keyed_to_its_file() {
    let picture = Thumbnail { format: "app-thumbnail/1", app: "1.0", size: [2, 1], max_bytes: 1024 };
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend_from_slice(&2u32.to_be_bytes());
    png.extend_from_slice(&1u32.to_be_bytes());
    assert!(picture.valid(&png));
    let mut writer = Writer::new(LIMITS);
    writer.part("document.json", b"{}", false).unwrap();
    picture.write(&mut writer, &png, b"{}", 8 << 20).unwrap();
    let mut reader = Reader::new(Cursor::new(writer.finish().unwrap()), LIMITS).unwrap();
    assert_eq!(picture.read(&mut reader, 64).unwrap(), png);
    let mut writer = Writer::new(LIMITS);
    writer.part("document.json", b"{\"changed\":1}", false).unwrap();
    picture.write(&mut writer, &png, b"{}", 8 << 20).unwrap();
    let mut reader = Reader::new(Cursor::new(writer.finish().unwrap()), LIMITS).unwrap();
    assert!(picture.read(&mut reader, 64).is_err(), "stale");
}

/// A blob copied from another container is written exactly as that container stores it: the file
/// is byte for byte the one encoding the same content writes, so a save that reuses an unchanged
/// import cannot produce a different design file.
#[test]
fn a_blob_copied_from_a_container_is_written_as_it_is_stored() {
    let payload = vec![7u8; 512];
    let mut writer = Writer::new(LIMITS);
    writer.part("document.json", b"{}", true).unwrap();
    let name = writer.blob(&payload, "bin", true).unwrap();
    let source = writer.finish().unwrap();

    let mut reader = Reader::new(Cursor::new(source.clone()), LIMITS).unwrap();
    let mut copy = Writer::new(LIMITS);
    copy.part("document.json", b"{}", true).unwrap();
    assert_eq!(copy.blob_reusing(&payload, "bin", true, Some(&mut reader)).unwrap(), name);
    let copied = copy.finish().unwrap();

    let mut encoded = Writer::new(LIMITS);
    encoded.part("document.json", b"{}", true).unwrap();
    assert_eq!(encoded.blob(&payload, "bin", true).unwrap(), name);
    assert_eq!(copied, encoded.finish().unwrap(), "a copied blob writes the container encoding it writes");

    // The copy reads back to the same content.
    let mut reader = Reader::new(Cursor::new(copied), LIMITS).unwrap();
    let reference = serde_json::json!({"blob": name});
    assert_eq!(reader.blob(&reference, "blob", "bin").unwrap(), &payload);
}

/// A part is copied only when its entry holds the content being saved, stored as this writer
/// stores it: a part whose name does not match its content (a hand-made or changed file), or one
/// stored uncompressed (an older save) where a compressed one is written, is encoded instead, so a
/// copy can never put other content, or a larger file, into a save.
#[test]
fn a_blob_whose_part_does_not_hold_the_content_is_encoded_not_copied() {
    let payload = vec![7u8; 512];
    let mut writer = Writer::new(LIMITS);
    let name = writer.blob(&payload, "bin", true).unwrap();
    let Some(name) = name.as_str() else { panic!("a blob is named by a string") };
    let mut expected = Writer::new(LIMITS);
    expected.blob(&payload, "bin", true).unwrap();
    let expected = expected.finish().unwrap();

    // The payload's name, holding other bytes of the same length, and the payload stored.
    let forged = |content: &[u8], method: zip::CompressionMethod| {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file(name, zip::write::SimpleFileOptions::default().compression_method(method)).unwrap();
        zip.write_all(content).unwrap();
        zip.finish().unwrap().into_inner()
    };
    for (what, source) in [
        ("other content under the payload's name", forged(&[8u8; 512], zip::CompressionMethod::Deflated)),
        ("the payload stored, not compressed", forged(&payload, zip::CompressionMethod::Stored)),
    ] {
        let mut reader = Reader::new(Cursor::new(source), LIMITS).unwrap();
        let mut copy = Writer::new(LIMITS);
        copy.blob_reusing(&payload, "bin", true, Some(&mut reader)).unwrap();
        assert_eq!(copy.finish().unwrap(), expected, "{what}: encoded, not copied");
    }

    // A part whose entry still says it holds the payload but whose deflated bytes were damaged
    // (on disk, after the design was opened) is encoded, not carried into the save.
    let mut damaged = Writer::new(LIMITS);
    damaged.blob(&payload, "bin", true).unwrap();
    let mut damaged = damaged.finish().unwrap();
    let (start, length) = {
        let mut zip = zip::ZipArchive::new(Cursor::new(damaged.clone())).unwrap();
        let part = zip.by_name(name).unwrap();
        (part.data_start().unwrap() as usize, part.compressed_size() as usize)
    };
    for byte in &mut damaged[start..start + length] {
        *byte ^= 0x5a;
    }
    let mut reader = Reader::new(Cursor::new(damaged), LIMITS).unwrap();
    let mut copy = Writer::new(LIMITS);
    copy.blob_reusing(&payload, "bin", true, Some(&mut reader)).unwrap();
    assert_eq!(copy.finish().unwrap(), expected, "damaged deflated bytes: encoded, not copied");

    // A name the source lacks is encoded.
    let mut writer = Writer::new(LIMITS);
    writer.blob(b"other", "bin", true).unwrap();
    let mut reader = Reader::new(Cursor::new(writer.finish().unwrap()), LIMITS).unwrap();
    let mut copy = Writer::new(LIMITS);
    copy.blob_reusing(&payload, "bin", true, Some(&mut reader)).unwrap();
    assert_eq!(copy.finish().unwrap(), expected, "absent: encoded");
}

#[test]
fn check_blob_named_validates_entry_and_budget_without_inflating_payload() {
    let payload = vec![9u8; 512];
    let mut writer = Writer::new(LIMITS);
    writer.part("document.json", b"{}", true).unwrap();
    let name = writer.blob(&payload, "bin", true).unwrap();
    let name = name.as_str().unwrap().to_owned();
    let mut bytes = writer.finish().unwrap();

    // Corrupt only the deflated payload bytes while leaving the ZIP directory and local header
    // intact: `check_blob_named` does not inflate the stream, whereas `blob_named` still fails.
    let (start, length) = {
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes.as_slice())).unwrap();
        let part = zip.by_name(&name).unwrap();
        (part.data_start().unwrap() as usize, part.compressed_size() as usize)
    };
    for byte in &mut bytes[start..start + length] {
        *byte ^= 0x5a;
    }

    let mut reader = Reader::new(Cursor::new(&bytes), LIMITS).unwrap();
    assert_eq!(reader.check_blob_named(&name, "bin").unwrap(), payload.len());
    assert!(!reader.has_cached_blob(&name));
    assert_eq!(reader.hydrated, payload.len());
    assert!(reader.check_blob_named(&name, "other").is_err(), "wrong extension");
    assert!(reader.check_blob_named("blobs/not-a-hash.bin", "bin").is_err(), "invalid hash name");
    assert!(reader.check_blob_named(&format!("blobs/{}.bin", "0".repeat(64)), "bin").is_err(), "missing entry");

    reader.hydrated = (LIMITS.max_expanded)();
    assert!(reader.check_blob_named(&name, "bin").unwrap_err().to_string().contains("resolved payloads too large"));

    let mut full = Reader::new(Cursor::new(&bytes), LIMITS).unwrap();
    assert!(full.blob_named(&name, "bin").is_err(), "external full read still inflates and rejects corrupt stream");
}

#[test]
fn a_container_over_the_expanded_limit_reports_the_whole_total() {
    let mut writer = Writer::new(LIMITS);
    writer.part("a.json", b"123456", false).unwrap();
    writer.part("b.json", b"123", false).unwrap();
    writer.part("c.json", b"12", false).unwrap();
    let bytes = writer.finish().unwrap();
    let limits = Limits { max_expanded: || 8, ..LIMITS };
    assert_eq!(Reader::new(Cursor::new(bytes), limits).err(), Some(FormatError::TooLarge { size: 11, limit: 8 }));
}

/// A part the caller deflated is the entry the writer makes itself: name, method, sizes, CRC-32,
/// date and attributes, read back as the same bytes and refused past the same limits.
#[test]
fn a_part_deflated_by_the_caller_is_a_plain_entry() {
    let bytes = [b"solid craft ".repeat(40), vec![7; 300]].concat();
    let mut plain = Writer::new(LIMITS);
    plain.part("cache/é.bin", &bytes, true).unwrap();
    let plain = plain.finish().unwrap();
    // The writer's own stream, cut in two.
    let mut archive = zip::ZipArchive::new(Cursor::new(&plain)).unwrap();
    let mut stream = Vec::new();
    archive.by_index_raw(0).unwrap().read_to_end(&mut stream).unwrap();
    let (head, tail) = stream.split_at(stream.len() / 2);
    let pieces = [head.to_vec(), tail.to_vec()];

    let mut writer = Writer::new(LIMITS);
    writer.track_parts(|_| true);
    writer.deflated_part("cache/é.bin", &bytes, &pieces).unwrap();
    writer.deflated_part("cache/é.bin", &bytes, &pieces).unwrap();
    assert_eq!(writer.deflated_part("large.json", &[0; 1025], &pieces), Err(FormatError::Invalid("part too large".into())));
    assert_eq!(writer.take_parts().unwrap(), [PartDigest { name: "cache/é.bin".into(), len: bytes.len() as u64, digest: sha256(&bytes) }]);
    writer.part("after.json", b"{}", true).unwrap();
    let written = writer.finish().unwrap();
    let mut reader = Reader::new(Cursor::new(&written), LIMITS).unwrap();
    assert_eq!(reader.part_names().len(), 2, "the same name is written once");
    assert_eq!(reader.limited_part("cache/é.bin", 1024).unwrap(), bytes);
    assert_eq!(reader.limited_part("after.json", 1024).unwrap(), b"{}");

    let facts = |bytes: &[u8]| {
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let entry = archive.by_index_raw(0).unwrap();
        (
            entry.name().unwrap().into_owned(),
            entry.compression(),
            entry.size(),
            entry.compressed_size(),
            entry.crc32(),
            entry.last_modified(),
            entry.unix_mode(),
        )
    };
    assert_eq!(facts(&written), facts(&plain));
}

/// A save the user cancelled does not write a part the caller deflated, as it does not write one
/// the writer deflates; also when Cancel comes while the part is being copied.
#[test]
fn a_cancelled_part_deflated_by_the_caller_is_not_written() {
    use std::cell::Cell;
    thread_local!(static LEFT: Cell<u32> = const { Cell::new(0) });
    let limits = Limits { cancelled: Some(|| LEFT.with(|left| left.replace(left.get().saturating_sub(1)) == 0)), ..LIMITS };
    // An empty stream's bytes: one last block with nothing in it.
    let pieces = [vec![3], vec![0]];
    let written = |questions| {
        LEFT.with(|left| left.set(questions));
        let mut writer = Writer::new(limits);
        writer.track_parts(|_| true);
        let result = writer.deflated_part("cache/a.bin", b"", &pieces);
        (result, writer.take_parts().unwrap().len(), writer.names.contains("cache/a.bin"))
    };
    for questions in 0..3 {
        assert_eq!(written(questions), (Err(FormatError::Cancelled), 0, false), "Cancel at question {questions}");
    }
    assert_eq!(written(3), (Ok(()), 1, true));
}

/// A container whose end record says its list of entries is elsewhere is refused for that, before
/// the list is read. One that another program wrote again, with something after the list, opens.
#[test]
fn a_damaged_list_of_entries_is_refused_at_once() {
    let mut writer = Writer::new(LIMITS);
    writer.part("document.json", b"{}", false).unwrap();
    writer.part("a.json", b"1", false).unwrap();
    let bytes = writer.finish().unwrap();
    let end = bytes.len() - 22;
    let mut damaged = bytes.clone();
    damaged[end + 16] ^= 1;
    let refused = Reader::new(Cursor::new(damaged), LIMITS).err().unwrap();
    assert_eq!(refused, FormatError::Invalid("damaged ZIP directory".into()));
    let (body, record) = bytes.split_at(end);
    let written_again = [body, &[0; 40], record].concat();
    assert_eq!(&*Reader::new(Cursor::new(written_again), LIMITS).unwrap().document(64).unwrap(), b"{}");
}
