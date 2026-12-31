use std::cell::Cell;
use std::io::{Cursor, Write};
use std::path::PathBuf;

use zip::write::SimpleFileOptions;

use super::*;

/// A 240 x 150 PNG header and a few bytes after it: enough for the reader, which never decodes.
fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    bytes
}

const DOCUMENT: &[u8] = br#"{"format":"solidcraft/51","name":"Filter cap","units":"mm","features":[]}"#;

/// A design container in a file of its own, removed when the test ends.
struct Design(PathBuf);

impl Design {
    fn new(test: &str, parts: &[(&str, &[u8])]) -> Self {
        let path = std::env::temp_dir().join(format!("solidcraft-design-preview-{test}-{}.sc", std::process::id()));
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        for (name, bytes) in parts {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        Design(path)
    }
}

impl Drop for Design {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

const CONTAINER: &[u8] = br#"{"format":"solidcraft-container/1"}"#;

#[test]
fn a_saved_design_gives_its_picture_and_model() {
    let picture_bytes = png(240, 150);
    let mesh = [b"SCMESH01".as_slice(), &9_u64.to_le_bytes(), &3_u64.to_le_bytes()].concat();
    let coordinates: Vec<u8> = [0.0_f64, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 2.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    let indices: Vec<u8> = [0_u32, 1, 2].iter().flat_map(|i| i.to_le_bytes()).collect();
    let mesh = [mesh, coordinates, indices].concat();
    let manifest = format!(r#"{{"format":"solidcraft-preview/1","build":"0.0.1","meshes":[{{"name":"Body1","offset":0,"length":{}}}]}}"#, mesh.len());
    let design = Design::new(
        "saved",
        &[
            ("container.json", CONTAINER),
            ("document.json", DOCUMENT),
            ("cache/thumbnail.png", &picture_bytes),
            ("cache/preview.json", manifest.as_bytes()),
            ("cache/preview.bin", &mesh),
        ],
    );
    let picture = picture(&design.0).unwrap();
    assert_eq!((picture.width, picture.height), (240, 150));
    assert_eq!(picture.png, picture_bytes);
    let model = model(&design.0).unwrap();
    assert_eq!(model.vertices.len(), 3);
    assert_eq!(model.vertices[0].position, [-1.0, -1.0, 0.0]);
}

#[test]
fn a_design_without_caches_has_neither() {
    let design = Design::new("no-caches", &[("container.json", CONTAINER), ("document.json", DOCUMENT)]);
    assert_eq!(picture(&design.0), None);
    assert_eq!(model(&design.0), None);
}

#[test]
fn the_pre_rename_container_is_read_too() {
    let picture_bytes = png(240, 150);
    let design = Design::new("solvecraft", &[("container.json", br#"{"format":"solvecraft-container/1"}"#), ("cache/thumbnail.png", &picture_bytes)]);
    assert!(picture(&design.0).is_some());
}

#[test]
fn other_files_and_containers_are_misses() {
    let picture_bytes = png(240, 150);
    let unknown =
        Design::new("unknown-container", &[("container.json", br#"{"format":"something-else/9"}"#), ("cache/thumbnail.png", &picture_bytes)]);
    assert_eq!(picture(&unknown.0), None);
    let no_container = Design::new("no-container", &[("cache/thumbnail.png", &picture_bytes)]);
    assert_eq!(picture(&no_container.0), None);
    // A plain JSON design (or any other file) is not a container.
    let path = std::env::temp_dir().join(format!("solidcraft-design-preview-json-{}.sc", std::process::id()));
    std::fs::write(&path, DOCUMENT).unwrap();
    assert_eq!(picture(&path), None);
    assert_eq!(model(&path), None);
    let _ = std::fs::remove_file(&path);
    assert_eq!(picture(Path::new("/nonexistent/solidcraft/design.sc")), None);
}

#[test]
fn hostile_pictures_are_misses() {
    assert_eq!(png_size(&png(240, 150)), Some((240, 150)));
    assert_eq!(png_size(&png(0, 150)), None);
    assert_eq!(png_size(&png(240, MAX_PICTURE_SIDE + 1)), None);
    assert_eq!(png_size(b"\x89PNG\r\n\x1a\n"), None);
    assert_eq!(png_size(b"GIF89a"), None);
    let not_png = Design::new("not-png", &[("container.json", CONTAINER), ("cache/thumbnail.png", b"<svg/>")]);
    assert_eq!(picture(&not_png.0), None);
    let huge = vec![0_u8; (MAX_PICTURE + 1) as usize];
    let oversized = Design::new("oversized", &[("container.json", CONTAINER), ("cache/thumbnail.png", &huge)]);
    assert_eq!(picture(&oversized.0), None);
}

#[test]
fn a_picture_fits_its_box_with_its_proportions() {
    let picture = Picture { png: Vec::new(), width: 240, height: 150 };
    assert_eq!(picture.fit(512.0, 512.0), Some((512.0, 320.0)));
    assert_eq!(picture.fit(64.0, 20.0), Some((32.0, 20.0)));
    assert_eq!(picture.fit(0.0, 512.0), None);
    assert_eq!(picture.fit(f64::NAN, 512.0), None);
    assert_eq!(picture.fit(-5.0, 512.0), None);
}

/// A file in memory that counts the bytes read from it.
struct Counted<'a>(Cursor<&'a [u8]>, &'a Cell<usize>);

impl Read for Counted<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.0.read(buf)?;
        self.1.set(self.1.get() + n);
        Ok(n)
    }
}

impl Seek for Counted<'_> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.0.seek(to)
    }
}

/// Whether `file` is taken as a container, and how many bytes were read to tell.
fn read_from(file: &[u8]) -> (bool, usize) {
    let read = Cell::new(0);
    let taken = container(Counted(Cursor::new(file), &read)).is_some();
    (taken, read.get())
}

/// A container with a picture and empty entries, `entries` in all.
fn with_entries(entries: usize) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in [("container.json", CONTAINER), ("cache/thumbnail.png", &png(240, 150))] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    for i in 2..entries {
        zip.start_file(format!("e{i}"), SimpleFileOptions::default()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// Where the last end record starts.
fn end_record(file: &[u8]) -> usize {
    file.windows(4).rposition(|v| v == b"PK\x05\x06").unwrap()
}

/// The list of entries is not read when the end record tells of more than a design has, whichever
/// of its numbers says so: only the end of the file is looked at.
#[test]
fn a_list_of_too_many_entries_is_refused_before_it_is_read() {
    let too_many = with_entries(70_000);
    let at = end_record(&too_many);
    assert_eq!(too_many[at + 10..at + 12], [0xff; 2], "a ZIP64 file says so in its end record");
    // The same file with a count within the limit: its other numbers still lead to the ZIP64 list.
    let mut small_count = too_many.clone();
    for field in [8, 10] {
        small_count[at + field..at + field + 2].copy_from_slice(&3_u16.to_le_bytes());
    }
    // A second end record, of one entry it doesn't have, after the real one.
    let mut second_record = too_many.clone();
    second_record.extend_from_slice(b"PK\x05\x06\0\0\0\0\x01\0\x01\0\0\0\0\0");
    second_record.extend_from_slice(&u32::try_from(too_many.len()).unwrap().to_le_bytes());
    second_record.extend_from_slice(&[0; 2]);
    for (name, file) in [("too many", too_many), ("a small count", small_count), ("a second end record", second_record)] {
        let (taken, read) = read_from(&file);
        assert!(!taken, "{name}");
        assert!(read < 100_000, "{name}: {read} of {} bytes read", file.len());
    }
}

/// A design with as many entries as the app writes at most is read; one more is refused.
#[test]
fn a_list_of_the_most_entries_is_read() {
    let most = with_entries(usize::from(MAX_ENTRIES));
    assert!(read_from(&most).0);
    let mut archive = container(Cursor::new(most.as_slice())).unwrap();
    assert_eq!(archive.len(), usize::from(MAX_ENTRIES));
    assert_eq!(part(&mut archive, "cache/thumbnail.png", MAX_PICTURE), Some(png(240, 150)));
    let one_more = with_entries(usize::from(MAX_ENTRIES) + 1);
    let (taken, read) = read_from(&one_more);
    assert!(!taken && read < 100_000, "{read} bytes read");
}

/// Few entries can still make a long list, with long names: it is refused by its size.
#[test]
fn a_list_longer_than_any_designs_is_refused_before_it_is_read() {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("container.json", SimpleFileOptions::default()).unwrap();
    zip.write_all(CONTAINER).unwrap();
    for i in 0..300 {
        zip.start_file(format!("{i:0>60000}"), SimpleFileOptions::default()).unwrap();
    }
    let file = zip.finish().unwrap().into_inner();
    let (taken, read) = read_from(&file);
    assert!(!taken && read < 100_000, "{read} of {} bytes read", file.len());
}

/// Every design kept from an earlier version is still read, and so is one with a comment.
#[test]
fn designs_of_earlier_versions_are_read() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/src/tests/fixtures");
    let mut containers = 0;
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "sc") {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        if bytes.starts_with(b"PK") {
            assert!(open(&path).is_some(), "{}", path.display());
            containers += 1;
        }
    }
    assert!(containers > 100, "{containers} designs");
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("container.json", SimpleFileOptions::default()).unwrap();
    zip.write_all(CONTAINER).unwrap();
    zip.set_comment("a comment").unwrap();
    assert!(read_from(&zip.finish().unwrap().into_inner()).0);
}
