//! FreeCAD writes a colour list with no entries as `<ColorList file=""/>`. cadmpeg 0.7.13 takes
//! the empty name for a file of the archive, does not find it, and gives up on all of
//! `GuiDocument.xml`: every object's colours and visibility. An empty list says the object has no
//! colours of its own, so it is renamed out of cadmpeg's sight before the file is decoded (#45392).

use std::io::{Cursor, Read as _, Write as _};

use quick_xml::events::Event;
use zip::write::SimpleFileOptions;

const GUI: &str = "GuiDocument.xml";

/// The properties cadmpeg reads a colour-list file for.
const LISTS: [&str; 3] = ["DiffuseColor", "LineColorArray", "PointColorArray"];

/// The FreeCAD file `bytes` without its empty colour lists. `None` when it has none, or cannot be
/// read here: cadmpeg then reads it as it is and says what is wrong with it. `limit` caps the
/// unpacked size of `GuiDocument.xml`.
pub(crate) fn without_empty_lists(bytes: &[u8], limit: u64) -> Option<Vec<u8>> {
    let mut source = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut xml = String::new();
    source.by_name(GUI).ok()?.take(limit).read_to_string(&mut xml).ok()?;
    let renamed = rename_empty_lists(&xml)?;

    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    // Entries that overlap would be copied once each, into far more bytes than the file has.
    let mut packed = 0u64;
    for i in 0..source.len() {
        let entry = source.by_index_raw(i).ok()?;
        packed = packed.checked_add(entry.compressed_size())?;
        if packed > bytes.len() as u64 {
            return None;
        }
        if entry.name().is_ok_and(|name| name == GUI) {
            out.start_file(GUI, SimpleFileOptions::default()).ok()?;
            out.write_all(renamed.as_bytes()).ok()?;
        } else {
            out.raw_copy_file(entry).ok()?;
        }
    }
    Some(out.finish().ok()?.into_inner())
}

/// `xml` with each property of [`LISTS`] whose list names no file renamed. `None` when there is
/// none.
fn rename_empty_lists(xml: &str) -> Option<String> {
    let mut reader = quick_xml::Reader::from_str(xml);
    // Where the name ends in the tag of the property the reader is in, if it is one of `LISTS`.
    let mut property = None;
    let mut ends = Vec::new();
    loop {
        let start = usize::try_from(reader.buffer_position()).ok()?;
        match reader.read_event().ok()? {
            Event::Start(e) if e.name().as_ref() == b"Property" => {
                let tag = xml.get(start..usize::try_from(reader.buffer_position()).ok()?)?;
                let name = e.try_get_attribute("name").ok()?;
                property = name
                    .and_then(|a| LISTS.into_iter().find(|list| a.value.as_ref() == list.as_bytes()))
                    .and_then(|list| Some(start + tag.find(list)? + list.len()));
            }
            Event::Start(e) | Event::Empty(e) if e.name().as_ref() == b"ColorList" => {
                if e.try_get_attribute("file").ok()?.is_some_and(|a| a.value.is_empty()) {
                    ends.extend(property.take());
                }
            }
            Event::End(e) if e.name().as_ref() == b"Property" => property = None,
            Event::Eof => break,
            _ => {}
        }
    }
    if ends.is_empty() {
        return None;
    }
    // Built in one pass: inserting into a copy would move the rest of the file for each one.
    let mut out = String::with_capacity(xml.len() + ends.len() * "_empty".len());
    let mut done = 0;
    for end in ends {
        out.push_str(xml.get(done..end)?);
        out.push_str("_empty");
        done = end;
    }
    out.push_str(xml.get(done..)?);
    Some(out)
}
