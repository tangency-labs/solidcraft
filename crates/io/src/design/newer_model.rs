//! A model cache in a form that came after this build ([`solidcraft_doc::newer_model`]): what the
//! file holds as `cache/model.json` and `cache/bodies.bin` is kept as it is and written back there,
//! so the version that wrote it, or a later one, finds it again.

use super::*;
use solidcraft_doc::newer_model::NewerModel;

const MAX_APP: usize = 32;

/// The file's model manifest and what it calls its form, when that came after this build.
fn manifest<R: Read + Seek>(reader: &mut PackageReader<R>) -> Option<(Vec<u8>, Value, String)> {
    let [manifest, payload] = native_cache::ENTRIES;
    if !reader.has_part(manifest) || !reader.has_part(payload) {
        return None;
    }
    let bytes = reader.limited_part(manifest, native_cache::max_manifest()).ok()?;
    let read: Value = serde_json::from_slice(&bytes).ok()?;
    let format = read.get("format").and_then(Value::as_str).filter(|format| native_cache::is_later_format(format))?.to_string();
    Some((bytes, read, format))
}

pub(super) fn holds<R: Read + Seek>(reader: &mut PackageReader<R>) -> bool {
    manifest(reader).is_some()
}

/// Read the one the container holds for `document`, the design's own bytes, into `doc`. One saved
/// with another design's bytes says nothing of this one, as for a model this build reads.
pub(super) fn hydrate<R: Read + Seek>(doc: &mut Document, reader: &mut PackageReader<R>, document: &[u8]) {
    let Some((manifest, read, format)) = manifest(reader) else { return };
    let text = |key: &str| read.get(key).and_then(Value::as_str).map(str::to_string);
    let named = text("document");
    if named.as_ref().is_some_and(|named| *named != digest(document)) {
        return;
    }
    let payload = match reader.limited_part(native_cache::ENTRIES[1], max_design()) {
        Ok(payload) => payload,
        Err(why) => {
            log::warn!("the shapes a newer version saved with this design can't be kept: {why}");
            return;
        }
    };
    // Shown to the user: a version and nothing else.
    let version = |app: &String| app.len() <= MAX_APP && app.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'));
    let app = text("app").filter(version).unwrap_or_default();
    let model = NewerModel::new(app, format, named, manifest.into(), payload.into());
    let opened = doc.clone();
    doc.keep_newer_model(&model, opened);
}

/// Write the one `doc` carries as the file's model, `metadata` being the design's bytes in it.
/// `false` when there is none, the design no longer builds what it shows, or the file has no room.
pub(super) fn write(writer: &mut PackageWriter, doc: &Document, metadata: &[u8], budget: usize) -> Result<bool> {
    let Some(model) = doc.newer_model.as_ref().filter(|_| doc.newer_model_stands()) else { return Ok(false) };
    // It names the design by the digest of its bytes, which every save writes anew: that name alone
    // is changed.
    let manifest = match (&model.document, std::str::from_utf8(&model.manifest)) {
        (Some(named), Ok(text)) => text.replace(named.as_str(), &digest(metadata)).into_bytes(),
        _ => model.manifest.to_vec(),
    };
    if !writer.room(2, manifest.len().saturating_add(model.payload.len()), budget) {
        log::warn!("the design file has no room for the shapes a newer version saved with it: they are left out");
        return Ok(false);
    }
    let [manifest_entry, payload_entry] = native_cache::ENTRIES;
    writer.model_part(manifest_entry, &manifest)?;
    writer.model_part(payload_entry, &model.payload)?;
    Ok(true)
}
