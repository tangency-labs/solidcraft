//! Versioned design packages. Entries are never extracted to filesystem paths. The optional
//! model cache is only read back by the build that wrote it, for the exact document it was
//! written with.
use cad_geom::det::DetMath;
use std::collections::{BTreeMap, BTreeSet, HashSet};
#[cfg(test)]
use std::io::Write;
use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};
use std::sync::Arc;

mod deflate;
mod drawing;
mod import_cache;
mod native_cache;
mod provenance;
mod repeats;
mod text;
mod thumbnail;
pub use drawing::{FileKind, file_kind, read_drawing, read_drawing_file, write_drawing_container};
pub use import_cache::ImportCache;
pub use native_cache::{
    CacheStanding, import_store_identity, max_model_records, read_design_geometry, take_last_cache_partial, take_last_cache_refusal,
};
pub use provenance::{
    OpenPgpSignature, OpenPgpSigner, ProvenanceChain, ProvenanceRecord, ProvenanceReport, ProvenanceSave, ProvenanceSigner, ProvenanceStatus,
    ProvenanceSummary, SignatureSource, Signer,
};
pub use text::{design_text, large_file_text};
pub use thumbnail::{THUMBNAIL_SIZE, read_design_thumbnail, read_design_thumbnail_file};

use serde_json::{Map, Value, json};
use solidcraft_doc::{Document, FeatureKind, MeshData};
use solidcraft_format::container::{Limits, Reader, Writer, digest};

use crate::{IoError, Result, design_metadata::replace};

const VERSION: &str = "solidcraft-container/1";
const LEGACY_VERSION: &str = "solvecraft-container/1";
const PREVIEW_VERSION: &str = "solidcraft-preview/2";
const FORM_DRAFT_ENTRY: &str = "recovery/form.json";
/// Maximum expanded size of the editor source in a recovery package.
pub const MAX_FORM_DRAFT_BYTES: usize = 64 << 20;
/// The most entries of a design file: what a ZIP without ZIP64 can say. Each different mesh is one,
/// so a design of many small bodies has thousands. 0.70 and earlier read at most 10,000.
const MAX_ENTRIES: usize = 65_534;
/// The design file limit in force ([`crate::limits`]): the largest design file read or saved.
fn max_design() -> usize {
    crate::limits::max_design_bytes()
}
/// An embedded STEP source may be as large as an import accepts. It is always stored
/// Deflate-compressed, so the file itself stays within the design file limit (#3221).
fn max_step_part() -> usize {
    crate::limits::max_step_bytes()
}
/// Deflate level for STEP sources. Level 1 uses fixed Huffman codes: a 270 MiB STEP export
/// shrank to 70 MB in 1.6 s, at level 2 to 47 MB in 3.1 s; higher levels gain little more.
const STEP_LEVEL: i64 = 2;
/// An embedded mesh may be as large as a STEP source. One bigger than the design file is
/// stored Deflate-compressed, so a compressible large import can be saved (#6600). The file
/// itself stays within the design file limit.
fn max_mesh_part() -> usize {
    crate::limits::max_step_bytes()
}
/// A Fast save deflates a mesh larger than this, at level 1 ([`part_level`]). A mesh is
/// coordinates and vertex indices, which deflate to about a third. A design that links a part
/// placed many times holds one mesh per placement: on the assembly of #24539, 168 MB of linked
/// meshes deflated to 61 MB in about a second. A smaller mesh is stored, since it saves little.
const FAST_MESH_DEFLATE_BYTES: usize = 1 << 20;
/// Every other part is bounded by the file size limit.
fn max_part() -> usize {
    max_design()
}
fn max_expanded() -> usize {
    expanded_in(in_force())
}
fn in_force() -> crate::limits::FileLimits {
    crate::limits::FileLimits { step: max_step_part() as u64, design: max_design() as u64 }
}
fn expanded_in(limits: crate::limits::FileLimits) -> usize {
    usize::try_from(limits.step.saturating_add(limits.design)).unwrap_or(usize::MAX)
}
fn part_limit_in(name: &str, limits: crate::limits::FileLimits) -> usize {
    let limit = if name == FORM_DRAFT_ENTRY {
        MAX_FORM_DRAFT_BYTES as u64
    } else if name.ends_with(".step") || name.ends_with(".records") || name.ends_with(".mesh") {
        limits.step
    } else {
        limits.design
    };
    usize::try_from(limit).unwrap_or(usize::MAX)
}
const MESH_MAGIC: &[u8; 8] = b"SCMESH01";
const SHADED_MESH_MAGIC: &[u8; 8] = b"SCMESH02";
const POINTS_MAGIC: &[u8; 8] = b"SCPNTS01";
const COMPLEX_MAGIC: &[u8; 8] = b"SCCPLX01";
const MAX_PREVIEW_BYTES: usize = 8 << 20;
const MAX_PREVIEW_TRIANGLES: usize = 100_000;
/// The most bodies the import records parts of one design may hold together. A part is counted
/// once however many imports name it, since they share what it holds ([`RecordsParts`]). An import
/// holds at most [`solidcraft_kernel::IMPORT_MAX_BODIES`] (100,000), so this is ten imports
/// of the most bodies one can have, far more than any design keeps. A body takes about 512 bytes
/// in memory, so the bodies of a design's records parts stay near 512 MB, and the bodies of one
/// part more (51 MB) while it is refused. Records written inline in `document.json` are not counted
/// here, as they are read with it. Without this bound, some 6,000 different parts of 10,000 tiny
/// bodies each fit in what a design may expand to, each about a kilobyte compressed, so a design
/// file of a few megabytes would fill some 30 GB. Only the bodies are bounded so. The other lists
/// of records (the warnings, the tree, and a body's path, face origins, paint, B-rep and mesh) are
/// read with no bound of their own, so they cost what parsing their JSON costs. For lists of empty
/// strings that is roughly 8 to 16 times their text, and up to about twice that in the B-rep,
/// whose curves, surfaces, shells and loops serde copies into a buffer before it reads them, all
/// within the size limits of the parts. A newer build's design costs more, as it parses the text
/// twice more as JSON values ([`records_whole`]). A memory budget for parsing all of a design's
/// JSON (`document.json` and records alike) is left for later.
const MAX_RECORD_BODIES: usize = 1_000_000;

/// Untrusted, display-only evaluated meshes. Never used for editing, picking or measurement.
#[derive(Default)]
pub struct DesignPreview {
    /// One mesh per body, in the design's coordinates. A read preview holds every mesh in full.
    pub meshes: Vec<MeshData>,
    /// For a writer: `instances[i]` says that `meshes[i]` is an earlier mesh placed again, so the
    /// file keeps that mesh once and this one's placement (a part placed twenty times, #31607).
    /// Such a mesh needs only its name and colour here. Shorter than `meshes`, or empty: the rest
    /// are stored in full. Always empty in a read preview.
    pub instances: Vec<Option<PreviewInstance>>,
}

/// A display mesh that is another one of the same [`DesignPreview`], moved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewInstance {
    /// Index of the mesh shown: an earlier one, stored in full.
    pub of: usize,
    /// Where it goes: a point `p` of that mesh shows at `[p.x p.y p.z 1] · placement`
    /// (`solidcraft_doc::Mat`, `cad_geom::affine::Matrix`).
    pub placement: [[f64; 4]; 4],
}

/// A preview entry that is an earlier entry placed again: this magic, the entry's index (u64) and
/// its placement's sixteen numbers, row by row (f64), all little-endian.
const PLACED_COPY_MAGIC: &[u8; 8] = b"SCCOPY01";
const PLACED_COPY_LEN: usize = 8 + 8 + 16 * 8;

fn encode_placed_copy(copy: &PreviewInstance) -> Result<Vec<u8>> {
    if copy.placement.as_flattened().iter().any(|v| !v.is_finite() || v.abs() > 1e9) {
        return Err(invalid("preview placement"));
    }
    let mut bytes = Vec::new();
    bytes.extend_from_slice(PLACED_COPY_MAGIC);
    bytes.extend_from_slice(&u64::try_from(copy.of).map_err(invalid)?.to_le_bytes());
    for v in copy.placement.as_flattened() {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    Ok(bytes)
}

/// The copy `bytes` describe, when they are a placed copy's entry; its numbers are checked, its
/// index is the caller's to check.
fn decode_placed_copy(bytes: &[u8]) -> Option<Result<PreviewInstance>> {
    let rest = bytes.strip_prefix(PLACED_COPY_MAGIC)?;
    Some((|| {
        if bytes.len() != PLACED_COPY_LEN {
            return Err(invalid("preview placement length"));
        }
        let mut numbers = rest.as_chunks::<8>().0.iter();
        let of =
            numbers.next().map(|b| u64::from_le_bytes(*b)).and_then(|n| usize::try_from(n).ok()).ok_or_else(|| invalid("preview placement index"))?;
        let mut placement = [[0.0; 4]; 4];
        for cell in placement.as_flattened_mut() {
            *cell = numbers
                .next()
                .map(|b| f64::from_le_bytes(*b))
                .filter(|v| v.is_finite() && v.abs() <= 1e9)
                .ok_or_else(|| invalid("preview placement"))?;
        }
        Ok(PreviewInstance { of, placement })
    })())
}

/// Fast favors interactive file operations; Compact trades CPU time for space.
pub use solidcraft_format::container::Compression as DesignCompression;

fn invalid(message: impl std::fmt::Display) -> IoError {
    IoError::Invalid(format!("design container: {message}"))
}

/// What building a container a watched save cancelled returns.
fn cancelled() -> IoError {
    IoError::Invalid("save cancelled".into())
}

/// The shared container's refusals are a design container's; a cancelled build is a cancelled
/// save.
impl From<solidcraft_format::FormatError> for IoError {
    fn from(e: solidcraft_format::FormatError) -> Self {
        match e {
            solidcraft_format::FormatError::Cancelled => cancelled(),
            solidcraft_format::FormatError::TooLarge { size, limit } => invalid(format!(
                "expanded package too large ({} unpacked; the limit is {}). {}",
                crate::limits::describe(size),
                crate::limits::describe(limit),
                crate::limits::how_to_raise()
            )),
            e => invalid(e),
        }
    }
}

/// What opening a drawing file as a design says. Which kind a file is comes from its name, so a
/// drawing saved under a design's name opens once it has a drawing's (#34211).
pub(crate) const DRAWING_NOT_A_DESIGN: &str =
    "this file is a SolidCraft drawing, not a design: give it a .scdwg name and open that (the design it draws opens with it)";

/// Detect the package signature independently of the file name.
pub fn is_design_container(bytes: &[u8]) -> bool {
    solidcraft_format::container::is_container(bytes)
}

fn fields(pairs: impl IntoIterator<Item = (&'static str, Value)>) -> Map<String, Value> {
    pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

/// A design container's budgets ([`crate::limits`]).
const LIMITS: Limits = Limits {
    max_entries: MAX_ENTRIES,
    max_expanded,
    part_limit,
    level: part_level,
    check_size: |length| crate::limits::check(crate::limits::Kind::Design, length),
    cancelled: Some(crate::safe_write::cancelled),
};

/// The budgets of a save. The file limit guards opening untrusted files; a design that grew past it
/// is still written in full, never refused (data loss), and the caller says it is over the limit.
const SAVE_LIMITS: Limits = Limits { max_expanded: || usize::MAX, part_limit: |_| usize::MAX, ..LIMITS };

thread_local! {
    /// The limits [`exceeds_expanded_limits`] checks against while it reads a directory.
    static CHECKED_AGAINST: std::cell::Cell<crate::limits::FileLimits> = const { std::cell::Cell::new(crate::limits::FileLimits::DEFAULT) };
}

fn checked_expanded() -> usize {
    expanded_in(CHECKED_AGAINST.with(std::cell::Cell::get))
}

fn checked_part_limit(name: &str) -> usize {
    part_limit_in(name, CHECKED_AGAINST.with(std::cell::Cell::get))
}

/// [`WRITTEN_LIMITS`] opening against the limits [`exceeds_expanded_limits`] is given.
const CHECKED_LIMITS: Limits = Limits { max_expanded: checked_expanded, part_limit: checked_part_limit, ..WRITTEN_LIMITS };

/// Whether the directory of container `bytes` exceeds a part or total opening limit of `limits`,
/// as [`DesignContainerReader::exceeds_expanded_open_limit`] reports for the limits in force. False
/// when the bytes can't be read as a container at all.
pub fn exceeds_expanded_limits(bytes: &[u8], limits: crate::limits::FileLimits) -> bool {
    let before = CHECKED_AGAINST.with(|checked| checked.replace(limits));
    let exceeds =
        Reader::with_open_limits(Cursor::new(bytes), WRITTEN_LIMITS, Some(CHECKED_LIMITS)).is_ok_and(|reader| reader.exceeds_expanded_open_limit);
    CHECKED_AGAINST.with(|checked| checked.set(before));
    exceeds
}

/// [`LIMITS`] for reading back a container this process just wrote: no open-size check, since the
/// bytes don't come from outside and a save may be over that limit (#18686).
const WRITTEN_LIMITS: Limits = Limits { check_size: |_| Ok(()), ..SAVE_LIMITS };

/// Deflate level for the saved model (`cache/bodies.bin` and `cache/model.json`). The encoded
/// bodies repeat a lot, and level 1's fixed Huffman codes leave about half of it on disk: the
/// bodies of a 1,280-body design took 1.77 MB at level 1 and 0.93 MB at level 6, for 32 ms more
/// in a save of about 180 ms, and they read back faster (#19988).
pub const SAVED_MODEL_LEVEL: i64 = 6;

/// The Deflate levels a save may be asked to write the saved model at.
pub const SAVED_MODEL_LEVELS: std::ops::RangeInclusive<u8> = solidcraft_doc::metadata::CACHE_LEVELS;

/// The level one save writes the saved model at (#19988), from what may name one, first to last:
/// the save's own `explicit` level (`file.save`'s `cache_level`), the level the design `file`
/// carries ([`solidcraft_doc::Metadata::cache_level`]), the `preference` of whoever saves (the
/// window's "Saved model compression", which an organization's policy may have set), then
/// [`SAVED_MODEL_LEVEL`]. A level outside [`SAVED_MODEL_LEVELS`] names nothing.
pub fn saved_model_level(explicit: Option<u8>, file: Option<u8>, preference: Option<u8>) -> u8 {
    let default = u8::try_from(SAVED_MODEL_LEVEL).unwrap_or(*SAVED_MODEL_LEVELS.start());
    [explicit, file, preference].into_iter().flatten().find(|level| SAVED_MODEL_LEVELS.contains(level)).unwrap_or(default)
}

thread_local! {
    /// The level the saves this thread is writing were asked for ([`with_saved_model_level`]).
    static ASKED_SAVED_MODEL_LEVEL: std::cell::Cell<Option<u8>> = const { std::cell::Cell::new(None) };
}

/// Run `write` (a save on this thread) with the saved model deflated at `level` instead of
/// [`SAVED_MODEL_LEVEL`]; `None` changes nothing. A level outside [`SAVED_MODEL_LEVELS`] is
/// brought into it. Nothing else in the file changes, and every release reads any level. The
/// level before is back when `write` returns, however it returns.
pub fn with_saved_model_level<T>(level: Option<u8>, write: impl FnOnce() -> T) -> T {
    struct Restore(Option<u8>);
    impl Drop for Restore {
        fn drop(&mut self) {
            ASKED_SAVED_MODEL_LEVEL.with(|asked| asked.set(self.0));
        }
    }
    let Some(level) = level else { return write() };
    let level = level.clamp(*SAVED_MODEL_LEVELS.start(), *SAVED_MODEL_LEVELS.end());
    let _restore = Restore(ASKED_SAVED_MODEL_LEVEL.with(|asked| asked.replace(Some(level))));
    write()
}

/// The Deflate level of a part: the saved model takes the level the save was asked for
/// ([`with_saved_model_level`]), else the design's own (the writers set it), else [`SAVED_MODEL_LEVEL`]; STEP sources take [`STEP_LEVEL`], and
/// so does a mesh past the file limit: level 1 of a large payload leaves more on disk, and that
/// part exists only because compression is what makes it fit. Everything else is level 1.
fn part_level(name: &str, length: usize) -> i64 {
    if native_cache::ENTRIES.contains(&name) {
        ASKED_SAVED_MODEL_LEVEL.with(|asked| asked.get()).map_or(SAVED_MODEL_LEVEL, i64::from)
    } else if name.ends_with(".step") || name.ends_with(".records") || (name.ends_with(".mesh") && length > max_part()) {
        STEP_LEVEL
    } else {
        1
    }
}

/// [`part_level`] as the Deflate encoder takes it.
fn deflate_level(name: &str, length: usize) -> u32 {
    u32::try_from(part_level(name, length).clamp(0, 9)).unwrap_or(1)
}

/// A design container being written, within [`LIMITS`].
struct PackageWriter(Writer);

impl std::ops::Deref for PackageWriter {
    type Target = Writer;
    fn deref(&self) -> &Writer {
        &self.0
    }
}

impl std::ops::DerefMut for PackageWriter {
    fn deref_mut(&mut self) -> &mut Writer {
        &mut self.0
    }
}

/// The uncompressed size a part may have. STEP, import record and mesh blobs may be larger than
/// the design file because they are stored compressed when they would not fit otherwise.
fn part_limit(name: &str) -> usize {
    part_limit_in(name, in_force())
}

impl PackageWriter {
    fn new() -> PackageWriter {
        PackageWriter(Writer::for_save(SAVE_LIMITS, max_expanded))
    }
    /// Add a part of the saved model, compressed: a large one on several threads ([`deflate`]).
    fn model_part(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        if deflate::in_pieces(bytes.len()) {
            Ok(self.0.deflated_part(name, bytes, &deflate::deflated(bytes, deflate_level(name, bytes.len()))?)?)
        } else {
            Ok(self.0.part(name, bytes, true)?)
        }
    }
    /// [`Self::model_part`] for the packed bodies ([`repeats::pack`]), counted as long as they are
    /// unpacked, so the parts after them leave the reader room to unpack them.
    fn model_bodies(&mut self, name: &str, packed: &[u8]) -> Result<()> {
        self.model_part(name, packed)?;
        self.0.count_unpacked(packed.len(), repeats::unpacked_length(packed).unwrap_or(packed.len()));
        Ok(())
    }
    fn finish(self) -> Result<Vec<u8>> {
        Ok(self.0.finish()?)
    }
}

/// Can an import's STEP text be imported? The limit of a file being imported is the limit of
/// its format, not the design file's (#2721): a STEP within the import limit is imported, and
/// the design file limit applies to the design that is saved, which refuses it there.
pub fn check_step_importable(step: &str) -> Result<()> {
    check_step_importable_bytes(step.len())
}

/// [`check_step_importable`] from a known serialised UTF-8 byte length, without allocating text.
pub fn check_step_importable_bytes(bytes: usize) -> Result<()> {
    crate::limits::check(crate::limits::Kind::Step, bytes as u64).map_err(|e| IoError::Invalid(format!("STEP {e}")))?;
    Ok(())
}

/// Write a compact container, deduplicating payloads by SHA-256. Mesh arrays are
/// stored directly for low save/open latency unless a mesh exceeds the file limit;
/// larger meshes, STEP sources and small metadata use Deflate. Use the explicit
/// Compact option to compress smaller meshes too.
pub fn write_design_container(doc: &Document) -> Result<Vec<u8>> {
    write_design_container_with_compression(doc, DesignCompression::Fast)
}

/// Write a container with an explicit payload compression policy.
pub fn write_design_container_with_compression(doc: &Document, compression: DesignCompression) -> Result<Vec<u8>> {
    write_design_container_with_preview(doc, compression, None)
}

/// Optional display cache failure never prevents saving the authoritative design.
pub fn write_design_container_with_preview(doc: &Document, compression: DesignCompression, preview: Option<&DesignPreview>) -> Result<Vec<u8>> {
    write_design_container_with_cache(doc, compression, preview, None)
}

/// Save an optional model cache (the evaluated timeline's bodies) without making document
/// saving depend on it. Display meshes remain separately opt-in; no evaluation or meshing
/// happens here.
pub fn write_design_container_with_cache(
    doc: &Document,
    compression: DesignCompression,
    preview: Option<&DesignPreview>,
    geometry: Option<&solidcraft_doc::SavedModel>,
) -> Result<Vec<u8>> {
    write_design_container_with_thumbnail(doc, compression, preview, geometry, None)
}

/// Include a bounded portable PNG picture when one is already available.
/// Unsupported headers or oversized pictures are omitted without changing the design.
pub fn write_design_container_with_thumbnail(
    doc: &Document,
    compression: DesignCompression,
    preview: Option<&DesignPreview>,
    geometry: Option<&solidcraft_doc::SavedModel>,
    thumbnail: Option<&[u8]>,
) -> Result<Vec<u8>> {
    let _span = solidcraft_profile::span("io", "write_design_container_with_thumbnail");
    // A design's own level is for every save of it, also one that goes straight to this writer; a
    // level the save was asked for still wins (#19988).
    let own = if ASKED_SAVED_MODEL_LEVEL.with(|asked| asked.get()).is_none() { doc.metadata.cache_level() } else { None };
    with_saved_model_level(own, || {
        reopens(write_container(doc, compression, preview, geometry, thumbnail, max_design(), ContainerContents::Design, None)?)
    })
}

/// The design as it is, for a report (a crash, a bug report): written even when this build would
/// not open it again, since that may be the fault being reported. Saving uses the writers above.
pub fn write_design_container_as_is(doc: &Document) -> Result<Vec<u8>> {
    write_container(doc, DesignCompression::Fast, None, None, None, max_design(), ContainerContents::AsIs, None)
}

/// How container payload blobs are validated when reading a design back.
///
/// External opens (`read_design`, `open`) always use [`Self::Full`]: every blob is inflated,
/// SHA-256 verified against its content-addressed `blobs/<sha256>.<ext>` name, and decoded.
/// [`reopens`] — the self-check immediately after [`write_container`] — uses
/// [`Self::WrittenStructureOnly`]: `write_container` just serialized, SHA-256-hashed, and
/// compressed (or verified byte-for-byte in `copy_part` when reusing) every `step_blob`,
/// `records_blob`, and `mesh_blob` in the same call, so re-inflating and re-hashing those
/// compressed payloads seconds later is redundant. Structure-only mode still parses and validates
/// the full ZIP directory, local headers, `container.json`, `document.json` (and every
/// `Document` schema/validation rule), `drawings/`, and every blob reference's existence,
/// `blobs/<sha256>.<ext>` name, part limit, and resolved budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BlobReadMode {
    Full,
    WrittenStructureOnly,
}

#[cfg(test)]
thread_local! {
    /// Count of `step_blob`, `records_blob`, and `mesh_blob` payloads inflated from the ZIP on
    /// this thread during `read_document` / `reopens` (used by unit tests).
    static REOPENS_BLOBS_INFLATED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn reset_reopens_blobs_inflated() {
    REOPENS_BLOBS_INFLATED.with(|count| count.set(0));
}

#[cfg(test)]
fn reopens_blobs_inflated() -> usize {
    REOPENS_BLOBS_INFLATED.with(std::cell::Cell::get)
}

/// Verify local ZIP headers for optional sidecar entries (`provenance`, `preview`, `thumbnail`,
/// `saved_model`) when present, without inflating compressed payloads.
fn check_written_container_parts<R: Read + Seek>(reader: &mut PackageReader<R>) -> Result<()> {
    for name in [provenance::ENTRY, "cache/preview.json", "cache/preview.bin", "cache/thumbnail.json", "cache/thumbnail.png"]
        .into_iter()
        .chain(native_cache::ENTRIES)
    {
        if reader.has_part(name) {
            reader.check_part_header(name, part_limit(name))?;
        }
    }
    Ok(())
}

/// Design file bytes, refused when this build would not open them again (a value a command let
/// through that the reader refuses): the save says why instead of writing a file that will not
/// reopen. They are read without the open-size limits (#18686), and for a container just written
/// by [`write_container`], blob inflation/re-hashing of `step_blob`, `records_blob`, and
/// `mesh_blob` is skipped while keeping full ZIP directory, manifest, `document.json`, and blob
/// reference checks.
pub(crate) fn reopens(bytes: Vec<u8>) -> Result<Vec<u8>> {
    crate::limits::reading_back(|| {
        if is_design_container(&bytes) {
            let mut reader = DesignContainerReader::new(Cursor::new(bytes.as_slice()))?;
            check_written_container_parts(&mut reader.reader)?;
            read_document_within(&mut reader.reader, MAX_RECORD_BODIES, BlobReadMode::WrittenStructureOnly)
        } else {
            crate::read_design(&bytes)
        }
    })
    .map_err(|e| IoError::Invalid(format!("this design would not open again, so it was not written: {e}")))?;
    Ok(bytes)
}

/// Write an autosave. The recovery-only editor data and base design are in the
/// same package so a single atomic replacement can never mix their revisions.
pub fn write_recovery_container(doc: &Document, draft: Option<&[u8]>) -> Result<Vec<u8>> {
    write_container(doc, DesignCompression::Fast, None, None, None, max_design(), ContainerContents::Recovery(draft), None)
}

/// [`write_recovery_container`] copying an import's blob from `previous`, the copy this one
/// replaces, as it is stored there instead of deflating it again, when that part holds the same
/// content (see [`write_design_container_reusing`]). This writer wrote it, at the same level, so
/// the bytes are the same as without it. A copy that cannot be copied from never fails this one.
pub fn write_recovery_container_reusing(doc: &Document, draft: Option<&[u8]>, previous: &[u8]) -> Result<Vec<u8>> {
    match write_container(doc, DesignCompression::Fast, None, None, None, max_design(), ContainerContents::Recovery(draft), Some(previous)) {
        Err(_) if !crate::safe_write::cancelled() => write_recovery_container(doc, draft),
        result => result,
    }
}

/// [`write_design_container_with_thumbnail`] reusing what `reuse` already holds: `reuse` is the
/// container the design was opened from, and an import's blob it holds is copied as it is stored
/// there instead of being encoded again, when its entry carries the content this save writes (its
/// name is the content's SHA-256, and its length, CRC-32 and compression match). When that part
/// was written by this writer the bytes are identical; any other container's entry is the same
/// content kept as it was saved, which reads back the same. A part that does not match is
/// encoded, so `reuse` can never put content other than the document's into the file.
#[allow(clippy::too_many_arguments)]
pub fn write_design_container_reusing(
    doc: &Document,
    compression: DesignCompression,
    preview: Option<&DesignPreview>,
    geometry: Option<&solidcraft_doc::SavedModel>,
    thumbnail: Option<&[u8]>,
    reuse: &[u8],
) -> Result<Vec<u8>> {
    let _span = solidcraft_profile::span("io", "write_design_container_with_thumbnail");
    // Reusing is only ever a shortcut: a source that cannot be copied from (damaged or cut short
    // on disk) never fails a save the document alone would make.
    reopens(match write_container(doc, compression, preview, geometry, thumbnail, max_design(), ContainerContents::Design, Some(reuse)) {
        Err(_) if !crate::safe_write::cancelled() => {
            write_container(doc, compression, preview, geometry, thumbnail, max_design(), ContainerContents::Design, None)
        }
        result => result,
    }?)
}

/// Write a container with one signed provenance record appended to `save.chain` (see
/// [`ProvenanceSave`]). The signature covers the document, the container header and every
/// authoritative part beside them; the optional caches are not signed.
pub fn write_design_container_with_provenance(
    doc: &Document,
    compression: DesignCompression,
    preview: Option<&DesignPreview>,
    geometry: Option<&solidcraft_doc::SavedModel>,
    thumbnail: Option<&[u8]>,
    save: &ProvenanceSave<'_>,
) -> Result<Vec<u8>> {
    let _span = solidcraft_profile::span("io", "write_design_container_with_provenance");
    reopens(write_container(doc, compression, preview, geometry, thumbnail, max_design(), ContainerContents::Signed(save), None)?)
}

enum ContainerContents<'a> {
    Design,
    AsIs,
    Recovery(Option<&'a [u8]>),
    Signed(&'a ProvenanceSave<'a>),
}

/// The common container writer. The budget bounds the optional caches (tests pass less).
#[allow(clippy::too_many_arguments)]
fn write_container(
    doc: &Document,
    compression: DesignCompression,
    preview: Option<&DesignPreview>,
    geometry: Option<&solidcraft_doc::SavedModel>,
    thumbnail: Option<&[u8]>,
    budget: usize,
    contents: ContainerContents<'_>,
    reuse: Option<&[u8]>,
) -> Result<Vec<u8>> {
    let saved = if matches!(contents, ContainerContents::AsIs) { std::borrow::Cow::Borrowed(doc) } else { doc.with_closed_pattern_seeds()? };
    // Caches built for the open edit may still show the old copies.
    let (preview, geometry, thumbnail) = match &saved {
        std::borrow::Cow::Borrowed(_) => (preview, geometry, thumbnail),
        std::borrow::Cow::Owned(_) => (None, None, None),
    };
    let doc = saved.as_ref();
    doc.render.validate().map_err(invalid)?;
    if doc.plugin_data.keys().filter(|key| solidcraft_doc::plugin_data::valid_key(key)).take(solidcraft_doc::plugin_data::MAX_FILES + 1).count()
        > solidcraft_doc::plugin_data::MAX_FILES
    {
        return Err(invalid(format!("plugin data exceeds {} files", solidcraft_doc::plugin_data::MAX_FILES)));
    }
    // A source that is not a container it can read is not reused; it never fails the save.
    let mut reuse = reuse.and_then(|bytes| PackageReader::new(Cursor::new(bytes)).ok());
    let mut writer = PackageWriter::new();
    if matches!(contents, ContainerContents::Signed(_)) {
        writer.track_parts(provenance::is_authoritative);
    }
    let enforce_record_limits = !matches!(contents, ContainerContents::AsIs);
    let mut record_bodies = 0usize;
    let mut seen_record_blobs = std::collections::BTreeSet::<String>::new();
    // Each feature's record goes to text as it is made: as JSON values the features of a large design
    // take many times their text. A newer build's file is put back together from their values.
    let whole = doc.newer_file.is_some();
    let mut features = Vec::new();
    let mut features_text = Vec::new();
    for feature in &solidcraft_doc::in_file(doc).features {
        let replacements = match &feature.kind {
            FeatureKind::Import { step, records, .. } => {
                // STEP is text and shrinks several times: always compressed, so an import as large
                // as MAX_STEP_BYTES still fits in a design file.
                let blob = blob_reusing(&mut writer, reuse.as_mut(), step.as_bytes(), "step", true)?;
                let mut replaced = fields([("step", Value::String(String::new())), ("step_blob", blob)]);
                // An import kept as records: they go in a part of their own, compressed as STEP.
                if let Some(r) = records {
                    if enforce_record_limits && r.bodies.len() > solidcraft_kernel::IMPORT_MAX_BODIES {
                        return Err(invalid(format!("import has more than {} bodies", solidcraft_kernel::IMPORT_MAX_BODIES)));
                    }
                    let text = solidcraft_kernel::records_text(r)?;
                    let (rec_blob, copied) = blob_reusing_copied(&mut writer, reuse.as_mut(), text.as_bytes(), "records", true)?;
                    if enforce_record_limits
                        && let Some(name) = rec_blob.as_str()
                        && seen_record_blobs.insert(name.to_owned())
                    {
                        record_bodies = record_bodies.saturating_add(r.bodies.len());
                        if record_bodies > MAX_RECORD_BODIES {
                            return Err(invalid(format!("imports of more than {} bodies in all", MAX_RECORD_BODIES)));
                        }
                        if !copied {
                            let _: solidcraft_kernel::ImportRecords =
                                serde_json::from_str(&text).map_err(|e| invalid(format!("import records would not open again: {e}")))?;
                        }
                    }
                    replaced.insert("records".into(), Value::Null);
                    replaced.insert("records_blob".into(), rec_blob);
                }
                replaced
            }
            FeatureKind::MeshImport { meshes, .. } => {
                let mut metadata = Vec::with_capacity(meshes.len());
                for mesh in meshes {
                    let bytes = encode_mesh(mesh)?;
                    // Fast saves store a small mesh and deflate a large one
                    // ([`FAST_MESH_DEFLATE_BYTES`], #24539). One past the file limit is always
                    // deflated, or it could never be saved (#6600). Compact deflates every mesh.
                    let compress = compression == DesignCompression::Compact || bytes.len() > FAST_MESH_DEFLATE_BYTES || bytes.len() > max_part();
                    let blob = writer.blob(&bytes, "mesh", compress)?;
                    let mut value = replace(mesh, fields([("positions", json!([])), ("triangles", json!([])), ("corner_normals", json!([]))]))
                        .map_err(invalid)?;
                    value.as_object_mut().ok_or_else(|| invalid("mesh metadata"))?.insert("mesh_blob".into(), blob);
                    metadata.push(value);
                }
                fields([("meshes", Value::Array(metadata))])
            }
            _ => Map::new(),
        };
        // Extra reference fields are added after serializing existing fields.
        let step_blob = replacements.get("step_blob").cloned();
        let records_blob = replacements.get("records_blob").cloned();
        let mut value = replace(feature.as_saved().as_ref(), replacements).map_err(invalid)?;
        for (key, blob) in [("step_blob", step_blob), ("records_blob", records_blob)] {
            if let Some(blob) = blob {
                value.as_object_mut().ok_or_else(|| invalid("feature metadata"))?.insert(key.into(), blob);
            }
        }
        if whole {
            features.push(value);
        } else {
            features_text.push(if features_text.is_empty() { b'[' } else { b',' });
            serde_json::to_writer(&mut features_text, &value).map_err(invalid)?;
        }
    }
    let mut canvases = Vec::with_capacity(doc.canvases.len());
    for canvas in &doc.canvases {
        let bytes = canvas.bytes();
        if !matches!(canvas.format.as_str(), "png" | "jpeg") || bytes.len() > solidcraft_doc::canvas::MAX_CANVAS_BYTES {
            return Err(invalid("invalid canvas format or size"));
        }
        let blob = writer.blob(bytes, &canvas.format, false)?;
        let mut value = serde_json::to_value(canvas).map_err(invalid)?;
        let object = value.as_object_mut().ok_or_else(|| invalid("canvas metadata"))?;
        // The bytes are the blob; an empty `data` keeps the record readable by older releases.
        object.insert("data".into(), json!(""));
        object.insert("image_blob".into(), blob);
        canvases.push(value);
    }
    let mut clouds = Vec::with_capacity(doc.point_clouds.len());
    for cloud in &doc.point_clouds {
        cloud.check().map_err(invalid)?;
        let blob = writer.blob(&encode_cloud(cloud)?, "points", compression == DesignCompression::Compact)?;
        let mut value = replace(cloud, fields([("points", json!("")), ("colors", json!(""))])).map_err(invalid)?;
        let record = value.as_object_mut().ok_or_else(|| invalid("point cloud metadata"))?;
        record.insert("points_blob".into(), blob);
        // Its segments, triangles and properties' numbers are a part of their own; the record keeps
        // their shape with empty numbers.
        if let Some(complex) = encode_complex(&cloud.complex)? {
            record.insert("complex_blob".into(), writer.blob(&complex, "complex", compression == DesignCompression::Compact)?);
        }
        clouds.push(value);
    }
    let mut replacements = fields([("features", Value::Array(features)), ("canvases", Value::Array(canvases)), ("drawings", Value::Null)]);
    if !clouds.is_empty() {
        replacements.insert("point_clouds".into(), Value::Array(clouds));
    }
    if !doc.render.resources.is_empty() || !doc.render.texture_resources.is_empty() {
        let mut changes = Map::new();
        if !doc.render.resources.is_empty() {
            let mut resources = Map::new();
            for (id, resource) in doc.render.resources.iter() {
                let blob = writer.blob(resource.bytes(), "hdr", false)?;
                resources.insert(id.to_string(), json!({"kind":"radiance_hdr","data":"","hdr_blob":blob}));
            }
            changes.insert("resources".into(), Value::Object(resources));
        }
        if !doc.render.texture_resources.is_empty() {
            let mut resources = Map::new();
            for (id, resource) in doc.render.texture_resources.iter() {
                let blob = writer.blob(resource.bytes(), "texture", false)?;
                resources.insert(id.to_string(), json!({"kind":"opaque_texture","data":"","texture_blob":blob,"provenance":resource.provenance()}));
            }
            changes.insert("texture_resources".into(), Value::Object(resources));
        }
        let render = replace(doc.render.as_ref(), changes).map_err(invalid)?;
        replacements.insert("render".into(), render);
    }
    let mut metadata = replace(doc, replacements).map_err(invalid)?;
    // The drawings have entries of their own, and plugin data goes beside the design, a part each,
    // as it came: `document.json` is the same with them or without.
    if let Some(object) = metadata.as_object_mut() {
        object.remove("drawings");
        object.remove("plugin_data");
        object.remove("markup_images");
        // The parts the drawings' images are, named where a release that can't read the drawings'
        // records (0.45.0) looks before it keeps a part, so its save keeps them.
        let mut parts: Vec<String> = doc
            .drawings
            .iter()
            .flat_map(|d| {
                d.images
                    .iter()
                    .map(|i| solidcraft_doc::blob::part_name(&i.data, &i.format))
                    .chain(d.newer_file.iter().flat_map(|file| file.part_names().map(String::from)))
            })
            .collect();
        parts.sort();
        parts.dedup();
        if !parts.is_empty() {
            object.insert("drawing_parts".into(), json!(parts));
        }
    }
    doc.write_identification_slots(&mut metadata).map_err(invalid)?;
    solidcraft_doc::newer_file::restore(doc, &mut metadata);
    doc.plugin_data.write_omissions(&mut metadata);
    let features_text = (!whole && !doc.features.is_empty()).then(|| {
        features_text.push(b']');
        features_text
    });
    // The tree takes many times its text: not held while the model cache is made (#37011).
    let metadata = design_json(metadata, features_text)?;
    writer.part("document.json", &metadata, true)?;
    // What a newer build's file holds beside the design goes back as it came.
    let mut container = doc.newer_file.as_ref().and_then(|file| file.container.clone()).unwrap_or_else(|| json!({"format": VERSION}));
    if let Some(generator) = &doc.container_generator {
        if !is_generator_metadata(generator) {
            return Err(invalid("container generator must be a string or object"));
        }
        if let Some(fields) = container.as_object_mut() {
            fields.insert("generator".into(), generator.clone());
        }
    }
    let container_bytes = serde_json::to_vec(&container).map_err(invalid)?;
    if container_bytes.len() > 4096 {
        return Err(invalid("container metadata too large"));
    }
    writer.part("container.json", &container_bytes, false)?;
    for (name, bytes) in doc.newer_file.iter().flat_map(|file| &file.parts) {
        // A signed save writes the chain the caller carries; older raw records cannot be checked
        // here, so they are replaced rather than kept beside the new entry.
        if matches!(contents, ContainerContents::Signed(_)) && name.starts_with("provenance/") {
            continue;
        }
        writer.part(name, bytes, true)?;
    }
    drawing::write(&mut writer, doc)?;
    for (key, data) in &doc.plugin_data {
        writer.part(&format!("{}{key}", solidcraft_doc::plugin_data::PREFIX), data, true)?;
    }
    for (name, data) in &doc.markup_images {
        writer.part(&format!("{}{name}", solidcraft_doc::markup_image::PREFIX), data, false)?;
    }
    // The signature binds every authoritative part written above (never the optional caches), and
    // is written before them so their budget sees its bytes.
    match contents {
        ContainerContents::Recovery(Some(draft)) => writer.part(FORM_DRAFT_ENTRY, draft, true)?,
        ContainerContents::Signed(save) => provenance::write(save, &mut writer, &metadata, &container_bytes, &doc.format, &doc.format_pending)?,
        ContainerContents::Design | ContainerContents::AsIs | ContainerContents::Recovery(None) => {}
    }
    // The model cache is optional: one that does not fit the container keeps fewer states, or is
    // left out, never a failed save. Encoding it is a save's longest step: not begun once cancelled.
    if crate::safe_write::cancelled() {
        return Err(cancelled());
    }
    native_cache::take_last_cache_refusal();
    native_cache::take_last_cache_partial();
    let cache = match geometry {
        // Named after the kernel the design runs on.
        Some(g) => {
            match doc.runs_on.run(|| native_cache::encode_model_with_budget(g, &metadata, writer.file_space(2, budget), writer.expanded_space(2))) {
                Ok(cache) => Some(cache),
                Err(_) if crate::safe_write::cancelled() => return Err(cancelled()),
                Err(_) => None,
            }
        }
        None => None,
    };
    if let Some((manifest, data)) = cache {
        native_cache::take_last_cache_refusal();
        let [manifest_entry, payload_entry] = native_cache::ENTRIES;
        // Deflated whatever the policy: the encoded bodies shrink about fourfold to tenfold, faster
        // than the extra bytes would be written and read.
        writer.model_part(manifest_entry, &manifest)?;
        writer.model_bodies(payload_entry, &data)?;
    }
    if let Some((manifest, data)) = preview.and_then(|p| encode_preview(p, &metadata).ok())
        && writer.room(2, manifest.len().saturating_add(data.len()), budget)
    {
        writer.part("cache/preview.json", &manifest, false)?;
        // Deflated: the window's saves keep it in every design (#19328), and the meshes shrink
        // well, so a design grows by much less than the meshes' raw size.
        writer.part("cache/preview.bin", &data, true)?;
    }
    if let Some(png) = thumbnail {
        thumbnail::write(&mut writer, png, &metadata)?;
    }
    let bytes = writer.finish()?;
    Ok(bytes)
}

/// A design's record as text, with `features`, the text of its features, in place of the ones it has.
fn design_json(record: Value, features: Option<Vec<u8>>) -> Result<Vec<u8>> {
    let (Value::Object(fields), Some(features)) = (&record, features) else { return serde_json::to_vec(&record).map_err(invalid) };
    let mut out = Vec::with_capacity(features.len() + 4096);
    for (key, value) in fields {
        out.push(if out.is_empty() { b'{' } else { b',' });
        serde_json::to_writer(&mut out, key).map_err(invalid)?;
        out.push(b':');
        if key == "features" {
            out.extend_from_slice(&features);
        } else {
            serde_json::to_writer(&mut out, value).map_err(invalid)?;
        }
    }
    out.push(b'}');
    Ok(out)
}

fn validate_mesh(mesh: &MeshData) -> Result<()> {
    if !mesh.positions.len().is_multiple_of(3)
        || !mesh.triangles.len().is_multiple_of(3)
        || mesh.positions.iter().any(|v| !v.is_finite() || v.abs() > 1e9)
        || mesh.triangles.iter().any(|&v| v as usize >= mesh.positions.len() / 3)
        || !mesh.fan_diagonals.len().is_multiple_of(2)
        || mesh.fan_diagonals.as_chunks::<2>().0.iter().any(|d| d.iter().any(|&v| v as usize >= mesh.positions.len() / 3))
        || (!mesh.corner_normals.is_empty() && mesh.triangles.len().checked_mul(3) != Some(mesh.corner_normals.len()))
        || mesh.corner_normals.as_chunks::<3>().0.iter().any(|n| {
            let length = n[0].det_hypot(n[1]).det_hypot(n[2]);
            !length.is_finite() || length == 0.0
        })
    {
        return Err(invalid("invalid mesh coordinates or indices"));
    }
    Ok(())
}

/// Encoded blob length, or `None` when it would pass the mesh part limit or overflow.
fn mesh_encoded_len(positions: usize, triangles: usize) -> Option<usize> {
    positions
        .checked_mul(8)
        .and_then(|v| triangles.checked_mul(4).and_then(|t| v.checked_add(t)))
        .and_then(|v| v.checked_add(24))
        .filter(|&n| n <= max_mesh_part())
}

fn encode_mesh(mesh: &MeshData) -> Result<Vec<u8>> {
    let legacy_size = mesh_encoded_len(mesh.positions.len(), mesh.triangles.len()).ok_or_else(|| invalid("mesh too large"))?;
    let size = if mesh.corner_normals.is_empty() {
        legacy_size
    } else {
        mesh.corner_normals
            .len()
            .checked_mul(8)
            .and_then(|n| n.checked_add(legacy_size))
            .and_then(|n| n.checked_add(8))
            .filter(|&n| n <= max_mesh_part())
            .ok_or_else(|| invalid("mesh shading normals too large"))?
    };
    validate_mesh(mesh)?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(size).map_err(|_| invalid("could not reserve mesh blob"))?;
    bytes.extend_from_slice(if mesh.corner_normals.is_empty() { MESH_MAGIC } else { SHADED_MESH_MAGIC });
    bytes.extend_from_slice(&(mesh.positions.len() as u64).to_le_bytes());
    bytes.extend_from_slice(&(mesh.triangles.len() as u64).to_le_bytes());
    if !mesh.corner_normals.is_empty() {
        bytes.extend_from_slice(&(mesh.corner_normals.len() as u64).to_le_bytes());
    }
    for value in mesh.positions.iter() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for value in mesh.triangles.iter() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for value in mesh.corner_normals.iter() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    Ok(bytes)
}

fn decode_mesh(bytes: &[u8], mesh: &mut MeshData) -> Result<()> {
    let shaded = bytes.get(..8) == Some(SHADED_MESH_MAGIC.as_slice());
    if !shaded && bytes.get(..8) != Some(MESH_MAGIC.as_slice()) {
        return Err(invalid("unsupported mesh blob version"));
    }
    let count = |range: std::ops::Range<usize>| -> Result<usize> {
        let array: [u8; 8] = bytes.get(range).ok_or_else(|| invalid("truncated mesh blob"))?.try_into().map_err(invalid)?;
        usize::try_from(u64::from_le_bytes(array)).map_err(invalid)
    };
    let positions = count(8..16)?;
    let triangles = count(16..24)?;
    let normals = if shaded { count(24..32)? } else { 0 };
    let header = if shaded { 32 } else { 24 };
    let middle = positions.checked_mul(8).and_then(|n| n.checked_add(header)).ok_or_else(|| invalid("mesh size overflow"))?;
    let normal_start = triangles.checked_mul(4).and_then(|n| n.checked_add(middle)).ok_or_else(|| invalid("mesh size overflow"))?;
    let total = normals.checked_mul(8).and_then(|n| n.checked_add(normal_start)).ok_or_else(|| invalid("mesh size overflow"))?;
    if total != bytes.len()
        || !positions.is_multiple_of(3)
        || !triangles.is_multiple_of(3)
        || (normals != 0 && triangles.checked_mul(3) != Some(normals))
    {
        return Err(invalid("invalid mesh blob lengths"));
    }
    mesh.positions =
        bytes.get(header..middle).ok_or_else(|| invalid("truncated mesh"))?.as_chunks::<8>().0.iter().map(|&v| f64::from_le_bytes(v)).collect();
    mesh.triangles =
        bytes.get(middle..normal_start).ok_or_else(|| invalid("truncated mesh"))?.as_chunks::<4>().0.iter().map(|&v| u32::from_le_bytes(v)).collect();
    mesh.corner_normals = bytes
        .get(normal_start..)
        .ok_or_else(|| invalid("truncated mesh normals"))?
        .as_chunks::<8>()
        .0
        .iter()
        .map(|&v| f64::from_le_bytes(v))
        .collect();
    validate_mesh(mesh)
}

/// A point cloud's points and colours: the magic, the point count and whether there are
/// colours (u64 each, little-endian), then x, y, z per point (f32) and r, g, b per point.
fn encode_cloud(cloud: &solidcraft_doc::point_cloud::PointCloud) -> Result<Vec<u8>> {
    let n = cloud.points.len();
    let colored = !cloud.colors.is_empty();
    // No open-size filter: a save writes a design over that limit and says so (#18686); a
    // coloured cloud of the points a cloud may hold can be past it.
    let size = n.checked_mul(if colored { 15 } else { 12 }).and_then(|b| b.checked_add(24)).ok_or_else(|| invalid("point cloud too large"))?;
    let mut bytes = Vec::with_capacity(size);
    bytes.extend_from_slice(POINTS_MAGIC);
    bytes.extend_from_slice(&(n as u64).to_le_bytes());
    bytes.extend_from_slice(&u64::from(colored).to_le_bytes());
    bytes.extend_from_slice(&cloud.points.to_bytes());
    if colored {
        bytes.extend_from_slice(&cloud.colors.0);
    }
    Ok(bytes)
}

/// A cloud's segments, triangles and properties' numbers, `None` when it has none: the magic, then
/// the segment and triangle index counts, the property count and each property's value count (u64
/// each, little-endian), then the indices (u32) and each property's values (f32) in order.
fn encode_complex(complex: &solidcraft_doc::point_cloud::Complex) -> Result<Option<Vec<u8>>> {
    let (segments, triangles) = (&complex.segments.0, &complex.triangles.0);
    if segments.is_empty() && triangles.is_empty() && complex.columns.iter().all(|c| c.values.0.is_empty()) {
        return Ok(None);
    }
    let words = complex.columns.iter().fold(segments.len().saturating_add(triangles.len()), |n, c| n.saturating_add(c.values.0.len()));
    let header = 8 * (4 + complex.columns.len());
    let size = words.checked_mul(4).and_then(|b| b.checked_add(header)).filter(|&b| b <= crate::limits::max_design_bytes());
    let mut bytes = Vec::with_capacity(size.ok_or_else(|| invalid("point cloud too large"))?);
    bytes.extend_from_slice(COMPLEX_MAGIC);
    for n in [segments.len(), triangles.len(), complex.columns.len()].into_iter().chain(complex.columns.iter().map(|c| c.values.0.len())) {
        bytes.extend_from_slice(&(n as u64).to_le_bytes());
    }
    for i in segments.iter().chain(triangles.iter()) {
        bytes.extend_from_slice(&i.to_le_bytes());
    }
    for v in complex.columns.iter().flat_map(|c| c.values.0.iter()) {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    Ok(Some(bytes))
}

/// A complex blob's length in bytes, its `header` and then 4 bytes for each index and value, or
/// `None` when that does not fit in a `usize` (a 32-bit build, such as the web app, reading the
/// counts of a shared file).
fn complex_len(header: usize, segments: usize, triangles: usize, counts: &[usize]) -> Option<usize> {
    counts.iter().try_fold(segments.checked_add(triangles)?, |n, &c| n.checked_add(c))?.checked_mul(4)?.checked_add(header)
}

/// Fills `complex`, read from its record with empty numbers, from its part ([`encode_complex`]).
/// What the numbers mean is checked with the points ([`decode_cloud`]).
fn decode_complex(bytes: &[u8], complex: &mut solidcraft_doc::point_cloud::Complex) -> Result<()> {
    use solidcraft_doc::point_cloud::{Floats, Indices, MAX_CELLS, MAX_COLUMNS, MAX_POINTS};
    if bytes.get(..8) != Some(COMPLEX_MAGIC.as_slice()) {
        return Err(invalid("unsupported point cloud complex blob version"));
    }
    let mut at = 8;
    let mut word = || -> Result<usize> {
        let array: [u8; 8] = bytes.get(at..at + 8).ok_or_else(|| invalid("truncated point cloud complex"))?.try_into().map_err(invalid)?;
        at += 8;
        usize::try_from(u64::from_le_bytes(array)).map_err(invalid)
    };
    let (segments, triangles, columns) = (word()?, word()?, word()?);
    if segments > 2 * MAX_CELLS || triangles > 3 * MAX_CELLS || columns > MAX_COLUMNS || columns != complex.columns.len() {
        return Err(invalid("invalid point cloud complex"));
    }
    let mut counts = Vec::with_capacity(columns);
    for _ in 0..columns {
        counts.push(word()?.min(MAX_POINTS.max(MAX_CELLS) + 1));
    }
    if complex_len(at, segments, triangles, &counts) != Some(bytes.len()) {
        return Err(invalid("invalid point cloud complex lengths"));
    }
    let mut values = bytes[at..].as_chunks::<4>().0.iter();
    let mut take = |n: usize| values.by_ref().take(n).copied().collect::<Vec<[u8; 4]>>();
    complex.segments = Indices(take(segments).into_iter().map(u32::from_le_bytes).collect());
    complex.triangles = Indices(take(triangles).into_iter().map(u32::from_le_bytes).collect());
    for (column, n) in complex.columns.iter_mut().zip(counts) {
        column.values = Floats(take(n).into_iter().map(f32::from_le_bytes).collect());
    }
    Ok(())
}

fn decode_cloud(bytes: &[u8], cloud: &mut solidcraft_doc::point_cloud::PointCloud) -> Result<()> {
    use solidcraft_doc::point_cloud::{Colors, MAX_POINTS, Points};
    if bytes.get(..8) != Some(POINTS_MAGIC.as_slice()) {
        return Err(invalid("unsupported point cloud blob version"));
    }
    let word = |range: std::ops::Range<usize>| -> Result<u64> {
        let array: [u8; 8] = bytes.get(range).ok_or_else(|| invalid("truncated point cloud blob"))?.try_into().map_err(invalid)?;
        Ok(u64::from_le_bytes(array))
    };
    let n = usize::try_from(word(8..16)?).ok().filter(|&n| n <= MAX_POINTS).ok_or_else(|| invalid("point cloud too large"))?;
    let colored = match word(16..24)? {
        0 => false,
        1 => true,
        _ => return Err(invalid("invalid point cloud blob")),
    };
    let middle = 24 + n * 12;
    if bytes.len() != middle + if colored { n * 3 } else { 0 } {
        return Err(invalid("invalid point cloud blob lengths"));
    }
    cloud.points = Points::from_bytes(bytes.get(24..middle).ok_or_else(|| invalid("truncated point cloud"))?)
        .ok_or_else(|| invalid("invalid point coordinates"))?;
    cloud.colors = if colored {
        Colors::from_bytes(bytes.get(middle..).ok_or_else(|| invalid("truncated point cloud"))?).ok_or_else(|| invalid("invalid point colours"))?
    } else {
        Colors::default()
    };
    cloud.check().map_err(invalid)
}

/// Fills `cloud`, read from its record with empty points and numbers, from the parts its record
/// names, and checks it whole. Every reader of a container reads its clouds here.
fn hydrate_cloud<R: Read + Seek>(
    reader: &mut PackageReader<R>,
    refs: Option<&PointCloudBlobRefs>,
    cloud: &mut solidcraft_doc::point_cloud::PointCloud,
) -> Result<()> {
    if !cloud.points.is_empty() || !cloud.colors.is_empty() {
        return Err(invalid("ambiguous embedded points and blob"));
    }
    if let Some(BlobField::Present(opt)) = refs.map(|r| &r.complex_blob) {
        let complex_name = opt.as_deref().ok_or_else(|| invalid("missing `complex_blob` reference"))?;
        decode_complex(reader.blob_named(complex_name, "complex")?, &mut cloud.complex)?;
    }
    let points_name = refs.and_then(|r| r.points_blob.as_deref()).ok_or_else(|| invalid("missing `points_blob` reference"))?;
    decode_cloud(reader.blob_named(points_name, "points")?, cloud)
}

/// A design container being read, within [`LIMITS`].
struct PackageReader<R: Read + Seek>(Reader<R>);

impl<R: Read + Seek> std::ops::Deref for PackageReader<R> {
    type Target = Reader<R>;
    fn deref(&self) -> &Reader<R> {
        &self.0
    }
}

impl<R: Read + Seek> std::ops::DerefMut for PackageReader<R> {
    fn deref_mut(&mut self) -> &mut Reader<R> {
        &mut self.0
    }
}

/// Add `bytes` as a blob, or copy it from `reuse` — the container the design was opened from —
/// when that holds this content stored as this writer stores it ([`Writer::blob_reusing`] checks
/// the part's name, length and CRC-32 against `bytes`): the bytes written either way read back
/// as the same content.
fn blob_reusing(
    writer: &mut PackageWriter,
    reuse: Option<&mut PackageReader<Cursor<&[u8]>>>,
    bytes: &[u8],
    extension: &str,
    compressed: bool,
) -> Result<Value> {
    writer.blob_reusing(bytes, extension, compressed, reuse.map(|r| &mut r.0)).map_err(IoError::from)
}

fn blob_reusing_copied(
    writer: &mut PackageWriter,
    reuse: Option<&mut PackageReader<Cursor<&[u8]>>>,
    bytes: &[u8],
    extension: &str,
    compressed: bool,
) -> Result<(Value, bool)> {
    writer.blob_reusing_copied(bytes, extension, compressed, reuse.map(|r| &mut r.0)).map_err(IoError::from)
}

impl<R: Read + Seek> PackageReader<R> {
    fn new(source: R) -> Result<Self> {
        Ok(Self(Reader::new(source, LIMITS)?))
    }
}

fn encode_preview(preview: &DesignPreview, document: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
    if preview.meshes.is_empty() || preview.meshes.len() > 1024 {
        return Err(invalid("preview body count"));
    }
    let mut data = Vec::new();
    let mut entries = Vec::new();
    let mut triangles = 0usize;
    // The bounds count what a reader gets back: a placed copy as the whole mesh it shows, so the
    // same designs keep a preview as when every copy was stored in full. `full[i]` is entry i's
    // length stored in full, `None` for a copy.
    let mut expanded = 0usize;
    let mut full: Vec<Option<usize>> = Vec::new();
    for (index, mesh) in preview.meshes.iter().enumerate() {
        let copy = preview.instances.get(index).and_then(Option::as_ref);
        let (shown, shown_len) = match copy {
            // Only an earlier mesh stored in full can be shown again.
            Some(copy) => match (preview.meshes.get(copy.of), full.get(copy.of).copied().flatten()) {
                (Some(shown), Some(len)) => (shown, Some(len)),
                _ => return Err(invalid("preview placed copy")),
            },
            None => (mesh, None),
        };
        triangles = triangles.saturating_add(shown.triangles.len() / 3);
        let size = shown
            .positions
            .len()
            .saturating_mul(8)
            .saturating_add(shown.triangles.len().saturating_mul(4))
            .saturating_add(shown.corner_normals.len().saturating_mul(8))
            .saturating_add(32);
        if expanded.saturating_add(size) > MAX_PREVIEW_BYTES || triangles > MAX_PREVIEW_TRIANGLES || mesh.name.len() > 1024 {
            return Err(invalid("preview budget"));
        }
        // A mesh smaller than a placement is written whole where it is placed: the stored bytes
        // then never pass the bytes a reader gets back.
        let placement = copy.filter(|_| shown_len.is_some_and(|len| len >= PLACED_COPY_LEN));
        let bytes = match (placement, copy) {
            (Some(copy), _) => encode_placed_copy(copy)?,
            (None, Some(copy)) => {
                let mut whole = shown.clone();
                whole.positions = cad_geom::placed_copy::placed_points(&copy.placement, &shown.positions).into();
                whole.corner_normals = cad_geom::placed_copy::placed_directions(&copy.placement, &shown.corner_normals).into();
                encode_mesh(&whole)?
            }
            (None, None) => encode_mesh(mesh)?,
        };
        // The reader refuses a payload past the bound, so a preview it could not read is not written.
        if data.len().saturating_add(bytes.len()) > MAX_PREVIEW_BYTES {
            return Err(invalid("preview payload budget"));
        }
        expanded = expanded.saturating_add(shown_len.unwrap_or(bytes.len()));
        full.push(placement.is_none().then_some(bytes.len()));
        entries.push(json!({"name":mesh.name,"color":mesh.color,"offset":data.len(),"length":bytes.len()}));
        data.extend_from_slice(&bytes);
    }
    let manifest = serde_json::to_vec(&json!({
        "format":PREVIEW_VERSION, "build":env!("CARGO_PKG_VERSION"),
        "document":digest(document), "payload":digest(&data), "meshes":entries
    }))
    .map_err(invalid)?;
    if manifest.len() > 65_536 {
        return Err(invalid("preview manifest budget"));
    }
    Ok((manifest, data))
}

/// Read only an optional provisional display cache; any corruption/incompatibility is a miss.
/// The normal design reader must still validate and rebuild before enabling the design.
pub fn read_design_preview(bytes: &[u8]) -> Option<DesignPreview> {
    if bytes.len() > max_design() || !is_design_container(bytes) {
        return None;
    }
    DesignContainerReader::new(Cursor::new(bytes)).ok()?.preview()
}

/// Verify a container's provenance entry in memory. `None` when the file has no entry or is not a
/// container; a bad entry is reported, never an error.
pub fn read_design_provenance(bytes: &[u8]) -> Option<ProvenanceReport> {
    if bytes.len() > max_design() || !is_design_container(bytes) {
        return None;
    }
    DesignContainerReader::new(Cursor::new(bytes)).ok()?.provenance()
}

/// The provenance records a container carries, without verifying them. That is what a save
/// appends to; verification is [`read_design_provenance`].
pub fn read_design_provenance_chain(bytes: &[u8]) -> Option<ProvenanceChain> {
    if bytes.len() > max_design() || !is_design_container(bytes) {
        return None;
    }
    DesignContainerReader::new(Cursor::new(bytes)).ok()?.provenance_chain()
}

/// [`read_design_provenance_chain`] for a container this process just wrote: no open-size limit,
/// since the bytes don't come from outside. A save over that limit keeps its history for the next
/// save (#18686).
pub fn written_design_provenance_chain(bytes: &[u8]) -> Option<ProvenanceChain> {
    if !is_design_container(bytes) {
        return None;
    }
    DesignContainerReader::from_written_bytes(bytes).ok()?.provenance_chain()
}

/// [`read_design_provenance`] for a file on disk (or the browser's storage).
pub fn read_design_provenance_file(path: &str) -> Option<ProvenanceReport> {
    read_design_provenance_file_checked(path).ok().flatten()
}

/// [`read_design_provenance_file`], but a file that cannot be read is an error: a caller that
/// asks for a check must not report a missing or unreadable file as an unsigned one.
pub fn read_design_provenance_file_checked(path: &str) -> Result<Option<ProvenanceReport>> {
    let mut source = open_regular_file(path)?;
    if !is_container_source(&mut source)? {
        return Ok(None);
    }
    let mut reader = DesignContainerReader::new(source)?;
    Ok(reader.provenance())
}

/// What a design file's provenance says without verifying it, for a list that shows a design
/// before it is opened. Reads the entry only.
pub fn read_design_provenance_summary_file(path: &str) -> Option<ProvenanceSummary> {
    let mut source = open_regular_file(path).ok()?;
    if !is_container_source(&mut source).ok()? {
        return None;
    }
    let chain = DesignContainerReader::new(source).ok()?.provenance_chain()?;
    provenance::summarize_chain(&chain)
}

/// Whether a design file carries a provenance entry, without verifying it. Cheap: it reads the
/// container directory, not the payloads.
pub fn has_design_provenance(path: &str) -> bool {
    let Ok(mut source) = open_regular_file(path) else { return false };
    if !is_container_source(&mut source).unwrap_or(false) {
        return false;
    }
    DesignContainerReader::new(source).is_ok_and(|reader| reader.has_provenance())
}

/// [`read_design_provenance_chain`] for a file on disk (or the browser's storage).
pub fn read_design_provenance_chain_file(path: &str) -> Option<ProvenanceChain> {
    let mut source = open_regular_file(path).ok()?;
    if !is_container_source(&mut source).ok()? {
        return None;
    }
    DesignContainerReader::new(source).ok()?.provenance_chain()
}

fn read_preview<R: Read + Seek>(reader: &mut PackageReader<R>) -> Result<DesignPreview> {
    let container: Value = serde_json::from_slice(&reader.limited_part("container.json", 4096)?).map_err(invalid)?;
    if !matches!(container.get("format").and_then(Value::as_str), Some(VERSION | LEGACY_VERSION)) {
        return Err(invalid("unsupported container version"));
    }
    let manifest: Value = serde_json::from_slice(&reader.limited_part("cache/preview.json", 65_536)?).map_err(invalid)?;
    if manifest.get("format").and_then(Value::as_str) != Some(PREVIEW_VERSION)
        || manifest.get("build").and_then(Value::as_str) != Some(env!("CARGO_PKG_VERSION"))
    {
        return Err(invalid("incompatible preview"));
    }
    if manifest.get("document").and_then(Value::as_str) != Some(digest(&reader.document(16 << 20)?).as_str()) {
        return Err(invalid("stale preview"));
    }
    let data = reader.limited_part("cache/preview.bin", MAX_PREVIEW_BYTES)?;
    if manifest.get("payload").and_then(Value::as_str) != Some(digest(&data).as_str()) {
        return Err(invalid("damaged preview"));
    }
    let entries =
        manifest.get("meshes").and_then(Value::as_array).filter(|m| !m.is_empty() && m.len() <= 1024).ok_or_else(|| invalid("preview bodies"))?;
    let mut preview = DesignPreview::default();
    let mut end = 0usize;
    let mut triangles = 0usize;
    // As the writer counts them: a placed copy is the whole mesh it shows, so a small file cannot
    // unfold into more than a preview may hold. `full[i]` is entry i's length stored in full,
    // `None` for a copy.
    let mut expanded = 0usize;
    let mut full: Vec<Option<usize>> = Vec::new();
    for entry in entries {
        let offset = entry.get("offset").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()).ok_or_else(|| invalid("preview offset"))?;
        let length = entry.get("length").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()).ok_or_else(|| invalid("preview length"))?;
        if offset != end {
            return Err(invalid("overlapping preview bodies"));
        }
        end = end.checked_add(length).ok_or_else(|| invalid("preview overflow"))?;
        let mut mesh = MeshData {
            name: String::new(),
            positions: Vec::new().into(),
            triangles: Vec::new().into(),
            color: None,
            corner_normals: Default::default(),
            fan_diagonals: Default::default(),
        };
        let bytes = data.get(offset..end).ok_or_else(|| invalid("truncated preview"))?;
        let shown_len = match decode_placed_copy(bytes) {
            // An earlier mesh stored in full, placed again: this body's mesh is that one, moved.
            Some(copy) => {
                let copy = copy?;
                let (Some(shown), Some(len)) = (preview.meshes.get(copy.of), full.get(copy.of).copied().flatten()) else {
                    return Err(invalid("preview placed copy"));
                };
                // The shape is the earlier mesh's; the name and colour are this entry's, read below.
                mesh = shown.clone();
                mesh.name = String::new();
                mesh.color = None;
                mesh.positions = cad_geom::placed_copy::placed_points(&copy.placement, &shown.positions).into();
                mesh.corner_normals = cad_geom::placed_copy::placed_directions(&copy.placement, &shown.corner_normals).into();
                validate_mesh(&mesh)?;
                full.push(None);
                len
            }
            None => {
                decode_mesh(bytes, &mut mesh)?;
                full.push(Some(length));
                length
            }
        };
        expanded = expanded.saturating_add(shown_len);
        triangles = triangles.saturating_add(mesh.triangles.len() / 3);
        if triangles > MAX_PREVIEW_TRIANGLES || expanded > MAX_PREVIEW_BYTES {
            return Err(invalid("preview triangles"));
        }
        mesh.name = entry.get("name").and_then(Value::as_str).filter(|n| n.len() <= 1024).ok_or_else(|| invalid("preview name"))?.into();
        if !entry.get("color").is_none_or(Value::is_null) {
            let color: [f32; 3] = serde_json::from_value(entry.get("color").cloned().unwrap_or(Value::Null)).map_err(invalid)?;
            if color.iter().any(|v| !v.is_finite() || !(0.0..=1.0).contains(v)) {
                return Err(invalid("preview color"));
            }
            mesh.color = Some(color);
        }
        preview.meshes.push(mesh);
    }
    if end != data.len() {
        return Err(invalid("trailing preview data"));
    }
    Ok(preview)
}

/// A bounded container reader over a seekable source.
///
/// Opening inspects the directory, not the source blobs. `preview` reads only the
/// optional display entries and document metadata; `read_document` then resolves
/// and validates authoritative blobs against the same retained metadata snapshot.
/// Concurrent source changes either retain that document or fail validation.
/// This type does not turn untrusted cached data into editable geometry.
pub struct DesignContainerReader<R: Read + Seek> {
    reader: PackageReader<R>,
    /// The fitted rounds of a model cache another build wrote, once a cache's manifest was read:
    /// [`Self::read_document`] keeps their radii.
    other_rounds: Option<native_cache::OtherRounds>,
}

impl<'a> DesignContainerReader<Cursor<&'a [u8]>> {
    /// Inspect only bytes this process just wrote. Report the expanded opening limit separately so
    /// an oversized save can still inspect its cache and keep its provenance chain.
    pub fn from_written_bytes(bytes: &'a [u8]) -> Result<Self> {
        Ok(Self { reader: PackageReader(Reader::with_open_limits(Cursor::new(bytes), WRITTEN_LIMITS, Some(LIMITS))?), other_rounds: None })
    }

    /// Whether the directory of the just-written container exceeds a part or total opening limit.
    pub fn exceeds_expanded_open_limit(&self) -> bool {
        self.reader.exceeds_expanded_open_limit
    }
}

impl<R: Read + Seek> DesignContainerReader<R> {
    /// Open a container (not plain JSON), enforcing the same budgets as byte IO.
    pub fn new(source: R) -> Result<Self> {
        Ok(Self { reader: PackageReader::new(source)?, other_rounds: None })
    }

    /// Optional display-only data. Corruption or incompatibility is a cache miss.
    pub fn preview(&mut self) -> Option<DesignPreview> {
        // An explicitly saved mesh avoids tessellation. Native cache is the default
        // fallback, generating a bounded provisional mesh without source imports.
        read_preview(&mut self.reader).ok().or_else(|| {
            let document = self.reader.document(16 << 20).ok()?;
            native_cache::geometry_preview(&document, &self.geometry()?).ok()
        })
    }

    /// The preview mesh the file holds, `None` when it has none: unlike [`Self::preview`], none is
    /// made from the model cache.
    pub fn stored_preview(&mut self) -> Option<DesignPreview> {
        read_preview(&mut self.reader).ok()
    }

    /// Portable PNG picture only; no source blobs or geometry are evaluated.
    pub fn thumbnail(&mut self) -> Option<Vec<u8>> {
        thumbnail::read(&mut self.reader).ok()
    }

    /// Verify the provenance entry against this file's authoritative content. `None` when the
    /// file has no entry; a malformed or unverifiable entry is a report, never an error, so the
    /// design still opens. The verification reads and hashes every authoritative part.
    pub fn provenance(&mut self) -> Option<ProvenanceReport> {
        provenance::verify(&mut self.reader)
    }

    /// Whether the container carries a provenance entry, read or not: a file with one must not
    /// adopt its excluded model cache, even when the entry is malformed.
    pub fn has_provenance(&self) -> bool {
        self.reader.has_part(provenance::ENTRY)
    }

    /// The provenance records, unverified: what a save appends to.
    pub fn provenance_chain(&mut self) -> Option<ProvenanceChain> {
        provenance::read_chain(&mut self.reader)
    }

    /// Whether both model-cache entries were included. Only the container directory is
    /// inspected, so this never decodes or evaluates geometry (#18815).
    pub fn has_model_cache(&self) -> bool {
        native_cache::ENTRIES.iter().all(|entry| self.reader.has_part(entry))
    }

    /// The saved model, when this build wrote it for exactly this document.
    pub fn geometry(&mut self) -> Option<solidcraft_doc::SavedModel> {
        let document = self.reader.document(16 << 20).ok()?;
        native_cache::read_geometry_with(&mut self.reader, &document).ok()
    }

    /// [`Self::geometry`], a model cache another build computed too, saying which it read.
    pub fn geometry_any_build(&mut self) -> Option<(solidcraft_doc::SavedModel, CacheStanding)> {
        let document = self.reader.document(16 << 20).ok()?;
        native_cache::read_geometry_any_build(&mut self.reader, &document).ok()
    }

    /// Consume the reader, resolving every required blob before returning a document. A fillet
    /// that reduces its radius to fit keeps the one it had in a model another build saved
    /// ([`solidcraft_doc::SavedRadii`]).
    pub fn read_document(mut self) -> Result<Document> {
        let mut doc = read_document(&mut self.reader)?;
        self.keep_saved_radii(&mut doc);
        Ok(doc)
    }

    /// Give `doc`'s reduced fillets the radii another build's model cache in this file has for
    /// them. A signed file's cache is not covered by its signature, so its fillets get none.
    fn keep_saved_radii(&mut self, doc: &mut Document) {
        if !doc.reduces_fillets() {
            return;
        }
        let signed = self.has_provenance();
        if !signed && self.other_rounds.is_none() {
            // The caller read no cache: its manifest is read here.
            let _ = self.manifest_before_document();
        }
        // Only the bodies a reduced round was made on are read.
        let kept = self.other_rounds.take().filter(|_| !signed).map(|rounds| (rounds.by_another(), rounds.keep(&mut self.reader, doc)));
        let (by_another, fillets, why) = match kept {
            Some((by_another, unknown)) => (by_another, unknown, "the file's model does not hold it"),
            // A design in this version's format was reduced by it, or nearly so.
            None if !self.reader.document(max_design()).is_ok_and(|bytes| older_format(&bytes)) => return,
            None => {
                let why = if signed { "a signed file's model is not read" } else { "the file was saved without its model" };
                (true, doc.fillets_without_saved_radii().into_iter().map(|n| format!("`{n}`")).collect(), why)
            }
        };
        if !fillets.is_empty() {
            doc.load_warnings.push(format!(
                "{}: the radius is reduced to fit, and the round it was saved with is not known ({why}), so it is the largest that fits now, which can be larger than it was",
                first_few(&fillets)
            ));
        }
        // No model has a size for a fillet that was suppressed when it was saved.
        let suppressed: Vec<String> =
            if by_another { doc.suppressed_fillets_without_saved_radii().into_iter().map(|n| format!("`{n}`")).collect() } else { Vec::new() };
        if !suppressed.is_empty() {
            doc.load_warnings.push(format!(
                "{}: suppressed when the file was saved, so a radius it was reduced to before is not known; unsuppressed, it gets the largest that fits now, which can be larger than it was",
                first_few(&suppressed)
            ));
        }
    }

    /// The model cache's manifest and how it stands, noting its fitted rounds when another
    /// build wrote it ([`Self::read_document`]).
    fn manifest_before_document(&mut self) -> Option<(Value, CacheStanding)> {
        if !self.has_model_cache() {
            return None;
        }
        // Opening needs these same bytes for the authoritative document anyway. Point cloud
        // properties can exceed the metadata budget of a standalone preview.
        let document = self.reader.document(max_design()).ok()?;
        let (manifest, standing) = native_cache::read_manifest(&mut self.reader, &document).ok()?;
        self.other_rounds = Some(native_cache::OtherRounds::of(&manifest));
        Some((manifest, standing))
    }

    /// [`Self::cache_before_document`], a stale cache's bodies left unread: `Err` with its
    /// manifest, read and checked as that reads it ([`UnreadStale`]).
    fn cache_or_stale_manifest(&mut self) -> Option<std::result::Result<(solidcraft_doc::SavedModel, CacheStanding), Value>> {
        match self.manifest_before_document()? {
            (manifest, CacheStanding::Stale) => Some(Err(manifest)),
            (manifest, standing) => native_cache::decode_geometry(&mut self.reader, manifest).ok().map(|model| Ok((model, standing))),
        }
    }

    /// [`Self::geometry`] when [`Self::read_document`] follows: it validates the document.
    fn geometry_before_document(&mut self) -> Option<solidcraft_doc::SavedModel> {
        // This caller never displays stale bodies, so stop at their manifest.
        self.cache_or_stale_manifest()?.ok().map(|(model, _)| model)
    }

    /// The model cache another build wrote for exactly this document, decoded. `None` for a signed
    /// file, and for a cache this build takes, which is told by its manifest and not decoded.
    fn stale_geometry(&mut self) -> Option<solidcraft_doc::SavedModel> {
        if self.has_provenance() || !self.has_model_cache() {
            return None;
        }
        let document = self.reader.document(max_design()).ok()?;
        match native_cache::read_manifest(&mut self.reader, &document).ok()? {
            (manifest, CacheStanding::Stale) => native_cache::decode_geometry(&mut self.reader, manifest).ok(),
            (_, CacheStanding::Current) => None,
        }
    }

    /// [`Self::geometry_before_document`], a stale cache too, saying which it read.
    fn cache_before_document(&mut self) -> Option<(solidcraft_doc::SavedModel, CacheStanding)> {
        let (manifest, standing) = self.manifest_before_document()?;
        native_cache::decode_geometry(&mut self.reader, manifest).ok().map(|model| (model, standing))
    }

    /// What this container's design is read from, as a digest: `document.json` and every other
    /// part by name and content, but the caches (`cache/`) and the blobs, which the parts name by
    /// the SHA-256 of their bytes and which reading checks against it. An imported file is not
    /// read again for it: its name is its digest.
    fn content_digest(&mut self) -> Result<String> {
        let mut parts = BTreeMap::new();
        for (name, index) in self.reader.indexed_part_names() {
            if name.starts_with("cache/") || name.starts_with("blobs/") {
                continue;
            }
            let bytes = if name == "document.json" {
                self.reader.document(max_design())?
            } else {
                self.reader.limited_part_at(index, part_limit(&name))?.into()
            };
            #[cfg(test)]
            CONTENT_BYTES.with(|n| n.set(n.get() + bytes.len()));
            parts.insert(name, digest(&bytes));
        }
        Ok(digest(json!(parts).to_string().as_bytes()))
    }
}

#[cfg(test)]
thread_local! {
    // The bytes `DesignContainerReader::content_digest` read and hashed (tests count them).
    static CONTENT_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What an export stamp records of a design, and what a check of a stamped export compares it with
/// ([`design_stamp_facts`]). Digests are SHA-256 in lowercase hex.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesignStampFacts {
    /// The design's content fingerprint ([`design_content_sha256`]).
    pub content: String,
    /// The verified provenance, for a container that carries a provenance entry.
    pub provenance: Option<ProvenanceReport>,
    /// The SHA-256 of the newest provenance record's exact bytes: the head of the chain, which
    /// names the whole signed history. None without a readable chain.
    pub head: Option<String>,
    /// The content fingerprint each verified record signed, oldest first.
    pub signed_contents: Vec<String>,
}

fn hex_digest(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        // Writing to a `String` cannot fail.
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// A design's stamp facts from its file's bytes: its content fingerprint and, for a container with
/// a provenance entry, what that entry says. A plain JSON design has no provenance.
pub fn design_stamp_facts(bytes: &[u8]) -> Result<DesignStampFacts> {
    let content = design_content_sha256(bytes)?;
    let verified = if is_design_container(bytes) {
        let mut reader = PackageReader::new(Cursor::new(bytes))?;
        provenance::verify_with_contents(&mut reader)
    } else {
        None
    };
    let (provenance, contents) = match verified {
        Some((report, contents)) => (Some(report), contents),
        None => (None, Vec::new()),
    };
    let head = provenance.as_ref().and_then(|report| report.chain.records.last()).map(|record| hex_digest(&provenance::sha256(record)));
    Ok(DesignStampFacts { content, provenance, head, signed_contents: contents.iter().map(|digest| hex_digest(digest)).collect() })
}

/// [`design_stamp_facts`] for a design file on disk (or the browser's storage).
pub fn design_stamp_facts_file(path: &str) -> Result<DesignStampFacts> {
    let source = open_regular_file(path)?;
    let mut bytes = Vec::new();
    source.take((max_design() as u64).saturating_add(1)).read_to_end(&mut bytes).map_err(invalid)?;
    design_stamp_facts(&bytes)
}

fn hash_container_content<R: Read + Seek>(reader: &mut PackageReader<R>, document: &[u8]) -> Result<String> {
    use sha2::{Digest, Sha256};

    let mut hash = Sha256::new();
    hash.update(b"container\0");
    hash.update(provenance::sha256(document));
    let mut names: Vec<(String, usize)> = reader.indexed_part_names().into_iter().filter(|(name, _)| provenance::is_authoritative(name)).collect();
    names.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    for (name, index) in names {
        hash.update((name.len() as u64).to_le_bytes());
        hash.update(name.as_bytes());
        hash.update(provenance::sha256(&reader.limited_part_at(index, part_limit(&name))?));
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn hash_plain_json_content(bytes: &[u8]) -> Result<String> {
    use sha2::{Digest, Sha256};

    // Plain designs have no cache entries. Ignore layout of JSON text and object order.
    let doc: Value = serde_json::from_slice(bytes).map_err(invalid)?;
    if !doc.get("format").and_then(Value::as_str).is_some_and(|f| solidcraft_doc::format::version_of(f).is_some()) {
        return Err(invalid("this JSON is not a SolidCraft design"));
    }
    let mut hash = Sha256::new();
    hash.update(b"json\0");
    hash.update(serde_json::to_vec(&doc).map_err(invalid)?);
    Ok(format!("{:x}", hash.finalize()))
}

/// Fingerprint the authored design. A container contributes its document and every other
/// authoritative part, by name and uncompressed content. Model/display caches, signatures,
/// container packaging metadata, compression and entry order do not contribute.
pub fn design_content_sha256(bytes: &[u8]) -> Result<String> {
    crate::limits::check(crate::limits::Kind::Design, bytes.len() as u64).map_err(invalid)?;
    if is_design_container(bytes) {
        let mut reader = PackageReader::new(Cursor::new(bytes))?;
        if drawing::container_kind(&mut reader)? == FileKind::Drawing {
            return Err(invalid("this file is a SolidCraft drawing, not a design"));
        }
        let document = reader.document(max_design())?;
        hash_container_content(&mut reader, &document)
    } else {
        hash_plain_json_content(bytes)
    }
}

#[derive(serde::Deserialize)]
struct LinkPath {
    path: String,
    /// The fingerprint of the file as the design last read it (`DesignLink::file_sha256`).
    #[serde(default)]
    file_sha256: Option<String>,
    /// Present when an importer read the file (`DesignLink::importer`).
    #[serde(default)]
    importer: Option<serde::de::IgnoredAny>,
}

/// Serde skips the rest of the document, including any inline geometry.
#[derive(serde::Deserialize)]
struct ComponentLinks {
    #[serde(default, deserialize_with = "design_format_tag")]
    format: Option<String>,
    #[serde(default)]
    links: std::collections::BTreeMap<u64, LinkPath>,
    /// The design was saved without its linked bodies (`Document::linked_bodies_left_out`).
    #[serde(default)]
    linked_bodies_left_out: bool,
}

/// A component link of a design that keeps its linked bodies in its own file
/// ([`read_design_kept_links_bytes`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeptLink {
    /// The file the link names, as the design stores it (relative to its own folder once saved).
    pub path: String,
    /// The fingerprint of that file as the design last read it; `None` for a link made before
    /// one was kept.
    pub file_sha256: Option<String>,
    /// An importer read the file, which then has no content fingerprint.
    pub importer: bool,
}

fn design_format_tag<'de, D: serde::Deserializer<'de>>(input: D) -> std::result::Result<Option<String>, D::Error> {
    <String as serde::Deserialize>::deserialize(input).map(Some)
}

/// Whether a document with this format tag is a design. The design reader also accepts untagged
/// format 1 documents.
fn check_design_format(tag: Option<&str>) -> Result<()> {
    if tag.is_some_and(|tag| solidcraft_doc::format::version_of(tag).is_none_or(|n| n == 0)) {
        return Err(invalid("this file is not a SolidCraft design"));
    }
    Ok(())
}

impl ComponentLinks {
    fn checked(self) -> Result<Self> {
        check_design_format(self.format.as_deref())?;
        Ok(self)
    }

    fn paths(self) -> Result<Vec<String>> {
        Ok(self.checked()?.links.into_values().map(|link| link.path).collect())
    }
}

/// What `T` takes of a package's document; serde skips the rest.
fn read_package_document_part<T: serde::de::DeserializeOwned>(reader: &mut PackageReader<impl Read + Seek>) -> Result<T> {
    reader.read_part_with("document.json", max_design(), |part, _| serde_json::from_reader(BufReader::new(part)).map_err(invalid))
}

/// Read only the component links from an already read design. There is no evaluation or blob
/// hydration.
pub fn read_design_link_paths_bytes(bytes: &[u8]) -> Result<Vec<String>> {
    component_links_bytes(bytes)?.paths()
}

fn component_links_bytes(bytes: &[u8]) -> Result<ComponentLinks> {
    crate::limits::check(crate::limits::Kind::Design, bytes.len() as u64).map_err(invalid)?;
    if is_design_container(bytes) {
        read_package_document_part(&mut PackageReader::new(Cursor::new(bytes))?)
    } else {
        serde_json::from_slice(bytes).map_err(invalid)
    }
}

/// The component links of an already read design whose bodies the design holds in its own file,
/// each with the fingerprint of the file it read them from, read from `document.json` alone. A
/// design saved without its linked bodies reads them from their files again as it opens, so it
/// gives none; so does a link to a design that came from the session (no file).
pub fn read_design_kept_links_bytes(bytes: &[u8]) -> Result<Vec<KeptLink>> {
    let links = component_links_bytes(bytes)?.checked()?;
    if links.linked_bodies_left_out {
        return Ok(Vec::new());
    }
    Ok(links
        .links
        .into_values()
        .filter(|link| !link.path.is_empty())
        .map(|link| KeptLink { path: link.path, file_sha256: link.file_sha256, importer: link.importer.is_some() })
        .collect())
}

/// What the document of a design says of the kernel that can't build it.
#[derive(serde::Deserialize)]
struct KernelKept {
    #[serde(default, deserialize_with = "solidcraft_doc::kernel_stamp::KeptOnSolidcore::if_readable")]
    kept_on_solidcore: Option<solidcraft_doc::kernel_stamp::KeptOnSolidcore>,
}

/// What the design file at `path` says of a kernel that can't build it, read from `document.json`
/// alone. `None` also for a file that can't be read so: opening it says why.
pub fn read_kept_on_solidcore(path: &str) -> Option<solidcraft_doc::kernel_stamp::KeptOnSolidcore> {
    read_document_part_file::<KernelKept>(path, None, |_| true).ok()??.kept_on_solidcore
}

/// [`read_kept_on_solidcore`] for the bytes of a design file.
pub fn read_kept_on_solidcore_bytes(bytes: &[u8]) -> Option<solidcraft_doc::kernel_stamp::KeptOnSolidcore> {
    crate::limits::check(crate::limits::Kind::Design, bytes.len() as u64).ok()?;
    let kept: Option<KernelKept> = if is_design_container(bytes) {
        read_package_document_part(&mut PackageReader::new(Cursor::new(bytes)).ok()?).ok()
    } else {
        serde_json::from_slice(bytes).ok()
    };
    kept?.kept_on_solidcore
}

/// Inspect a design's component link paths and authored content SHA-256 fingerprint in a single
/// pass over its bytes.
///
/// For `.sc` containers this opens the ZIP archive once and decompresses `document.json` once,
/// computing both [`read_design_link_paths_bytes`] and [`design_content_sha256`] from the same
/// buffer while preserving each function's independent success/error semantics.
pub fn inspect_design_links_and_content_sha256(bytes: &[u8]) -> (Result<Vec<String>>, Result<String>) {
    if let Err(e) = crate::limits::check(crate::limits::Kind::Design, bytes.len() as u64) {
        let msg = e.to_string();
        return (Err(invalid(&msg)), Err(invalid(msg)));
    }
    if is_design_container(bytes) {
        let mut reader = match PackageReader::new(Cursor::new(bytes)) {
            Ok(reader) => reader,
            Err(e) => {
                let msg = e.to_string();
                return (Err(IoError::Invalid(msg)), Err(e));
            }
        };
        let document = reader.document(max_design()).map_err(IoError::from);
        let link_paths = match &document {
            Ok(doc) => serde_json::from_slice::<ComponentLinks>(doc).map_err(invalid).and_then(ComponentLinks::paths),
            Err(e) => Err(IoError::Invalid(e.to_string())),
        };
        let content_sha256 = (|| -> Result<String> {
            if drawing::container_kind(&mut reader)? == FileKind::Drawing {
                return Err(invalid("this file is a SolidCraft drawing, not a design"));
            }
            let doc = document?;
            hash_container_content(&mut reader, &doc)
        })();
        (link_paths, content_sha256)
    } else {
        let link_paths = serde_json::from_slice::<ComponentLinks>(bytes).map_err(invalid).and_then(ComponentLinks::paths);
        let content_sha256 = hash_plain_json_content(bytes);
        (link_paths, content_sha256)
    }
}

/// Read a dependency's component links without buffering its document or reading its other
/// container payloads. Paths a design names must pass the design-path policy first. Skip a
/// document that would exceed the remaining scan budget and return `None`.
pub fn read_design_link_paths_file(path: &str, from: Option<&str>, scan_left: &mut u64) -> Result<Option<Vec<String>>> {
    let links: Option<ComponentLinks> = read_document_part_file(path, from, |length| {
        let Some(left) = scan_left.checked_sub(length) else { return false };
        *scan_left = left;
        true
    })?;
    links.map(ComponentLinks::paths).transpose()
}

/// What `T` takes of the document of the design file at `path`, which the design at `from` names,
/// with nothing else of the file read. `None`: `charge`, asked with the document's length, said
/// no.
fn read_document_part_file<T: serde::de::DeserializeOwned>(path: &str, from: Option<&str>, mut charge: impl FnMut(u64) -> bool) -> Result<Option<T>> {
    crate::vfs::check_design_path(path, from).map_err(invalid)?;
    let mut source = open_regular_file(path)?;
    if is_container_source(&mut source)? {
        let mut reader = PackageReader::new(source)?;
        if !charge(reader.part_length("document.json")?) {
            return Ok(None);
        }
        return read_package_document_part(&mut reader).map(Some);
    }
    let length = source.seek(SeekFrom::End(0)).map_err(invalid)?;
    crate::limits::check(crate::limits::Kind::Design, length).map_err(invalid)?;
    if !charge(length) {
        return Ok(None);
    }
    source.seek(SeekFrom::Start(0)).map_err(invalid)?;
    let mut source = source.take(length + 1);
    let part = serde_json::from_reader(BufReader::new(&mut source)).map_err(invalid)?;
    if source.limit() != 1 {
        return Err(invalid("design length changed while checking links"));
    }
    Ok(Some(part))
}

/// A component of a design that is a link, as [`read_design_linked_components_file`] reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkedComponent {
    /// The file the link names, as the design stores it (relative to its own folder once saved).
    /// Empty for a design that came from the session and has no file.
    pub path: String,
    /// The file is a design, not a STEP file or one an importer read.
    pub design: bool,
    /// The selected row of that design's configurations, by id.
    pub configuration: Option<u64>,
    /// The components the link keeps for the ones of its design: the component in this design,
    /// by the linked design's component id. `None`: the link keeps no components.
    pub components: Option<std::collections::BTreeMap<u64, u64>>,
}

/// The linked components of the design file at `path`, which the design at `from` names, by
/// component id. Only the links are read, no geometry, as in [`read_design_link_paths_file`].
pub fn read_design_linked_components_file(path: &str, from: Option<&str>) -> Result<std::collections::BTreeMap<u64, LinkedComponent>> {
    #[derive(serde::Deserialize)]
    struct Tree {
        #[serde(default)]
        components: std::collections::BTreeMap<u64, u64>,
    }
    #[derive(serde::Deserialize)]
    struct Link {
        path: String,
        #[serde(default)]
        step_names: Option<serde::de::IgnoredAny>,
        #[serde(default)]
        importer: Option<serde::de::IgnoredAny>,
        #[serde(default)]
        configuration: Option<u64>,
        #[serde(default)]
        tree: Option<Tree>,
    }
    #[derive(serde::Deserialize)]
    struct Links {
        #[serde(default, deserialize_with = "design_format_tag")]
        format: Option<String>,
        #[serde(default)]
        links: std::collections::BTreeMap<u64, Link>,
    }
    let read: Option<Links> = read_document_part_file(path, from, |_| true)?;
    let read = read.ok_or_else(|| invalid("the design's links were not read"))?;
    check_design_format(read.format.as_deref())?;
    Ok(read
        .links
        .into_iter()
        .map(|(id, link)| {
            let design = link.step_names.is_none() && link.importer.is_none();
            (id, LinkedComponent { path: link.path, design, configuration: link.configuration, components: link.tree.map(|tree| tree.components) })
        })
        .collect())
}

pub(super) fn read(bytes: &[u8]) -> Result<Document> {
    DesignContainerReader::new(Cursor::new(bytes))?.read_document()
}

/// Whether a recovery container holds an unfinished Form draft. This reads
/// only the bounded part directory, without hydrating design or draft data.
pub fn has_form_recovery_draft(bytes: &[u8]) -> Result<bool> {
    if !is_design_container(bytes) {
        return Ok(false);
    }
    Ok(PackageReader::new(Cursor::new(bytes))?.has_part(FORM_DRAFT_ENTRY))
}

/// Read the document and its editor source from one recovery package.
/// Legacy plain JSON and packages without an editor open normally.
pub fn read_recovery_container(bytes: &[u8]) -> Result<(Document, Option<Vec<u8>>)> {
    if !is_design_container(bytes) {
        return Ok((crate::read_design(bytes)?, None));
    }
    let mut container = DesignContainerReader::new(Cursor::new(bytes))?;
    let mut doc = read_document(&mut container.reader)?;
    container.keep_saved_radii(&mut doc);
    let reader = &mut container.reader;
    let draft = reader.has_part(FORM_DRAFT_ENTRY).then(|| reader.limited_part(FORM_DRAFT_ENTRY, MAX_FORM_DRAFT_BYTES)).transpose()?;
    Ok((doc, draft))
}

/// Open from disk (or browser VFS), publishing only provisional display before
/// authoritative blob hydration, with the model the file keeps when this build saved it for
/// exactly this document ([`solidcraft_doc::Model::adopt`] takes it as the evaluation). Desktop
/// keeps one seekable file handle instead of buffering the complete archive. JSON continues
/// through the normal migrations.
pub fn read_design_file(path: &str, notify: Option<impl FnOnce(DesignPreview)>) -> Result<(Document, Option<solidcraft_doc::SavedModel>)> {
    let _span = solidcraft_profile::span("io", "read_design_file");
    let mut source = open_regular_file(path)?;
    if is_container_source(&mut source)? {
        let mut reader = DesignContainerReader::new(source)?;
        // A design with its model opens without a picture first: the model is the session.
        let model = reader.geometry_before_document();
        if let Some(notify) = notify
            && model.is_none()
            && let Ok(preview) = read_preview(&mut reader.reader)
        {
            notify(preview);
        }
        Ok((reader.read_document()?, model))
    } else {
        let mut bytes = Vec::new();
        source.take((max_design() as u64).saturating_add(1)).read_to_end(&mut bytes).map_err(invalid)?;
        Ok((crate::read_design(&bytes)?, None))
    }
}

/// A design container already in memory, with the model it keeps as [`read_design_file`] reads
/// it, except that a container with a provenance entry gives no model: a signed design is
/// evaluated from its timeline, never from a cache its signature does not cover. The entry and
/// the model come from the same bytes, so the decision is about the file the model came from.
pub fn read_design_with_model(bytes: &[u8]) -> Result<(Document, Option<solidcraft_doc::SavedModel>)> {
    let (doc, model, _) = read_design_for_rebuild(bytes, false)?;
    Ok((doc, model))
}

/// As [`read_design_with_model`], optionally identifying a rebuild for reuse. The key
/// comes from the same reader as the document. Signed containers never supply either
/// a model or a key, even when their provenance cannot be decoded.
pub fn read_design_for_rebuild(bytes: &[u8], identify: bool) -> Result<(Document, Option<solidcraft_doc::SavedModel>, Option<String>)> {
    let _span = solidcraft_profile::span("io", "read_design_file");
    let mut reader = DesignContainerReader::new(Cursor::new(bytes))?;
    if reader.has_provenance() {
        return Ok((reader.read_document()?, None, None));
    }
    let model = reader.geometry_before_document();
    let read = if identify && model.is_none() { reader.content_digest().ok() } else { None };
    // A rebuild that ignores a file's older geometry must never satisfy an Open
    // that compares the two and keeps differing saved bodies. Separate their keys
    // without decoding obsolete geometry (#32539). With no model, both can share.
    let separate = reader.has_model_cache();
    let doc = reader.read_document()?;
    let key = read.map(|read| {
        let content = content_digest(&read, &doc);
        if separate { format!("rebuild:{content}") } else { content }
    });
    Ok((doc, model, key))
}

/// A design container already in memory, with the model cache another build wrote for exactly
/// its document ([`DesignFile::stale`]), which [`read_design_with_model`] leaves out. `None` for a
/// plain JSON design, a signed one, one without a cache, or one whose cache this build takes.
pub fn read_design_with_stale_model(bytes: &[u8]) -> Option<(Document, solidcraft_doc::SavedModel)> {
    if !is_design_container(bytes) {
        return None;
    }
    let mut reader = DesignContainerReader::new(Cursor::new(bytes)).ok()?;
    let model = reader.stale_geometry()?;
    Some((reader.read_document().ok()?, model))
}

/// The model of [`read_design_with_stale_model`] without its document, for a caller that has read
/// the design from these `bytes`. A cache this build takes is told by its manifest, so its bodies
/// are not decoded a second time.
pub fn read_stale_model(bytes: &[u8]) -> Option<solidcraft_doc::SavedModel> {
    if !is_design_container(bytes) {
        return None;
    }
    DesignContainerReader::new(Cursor::new(bytes)).ok()?.stale_geometry()
}

/// The model a design file (`bytes`) keeps, this build's or another's, as the kernel this is called on
/// computed it: what a rebuild on another kernel is compared with. `None` for a file that keeps none
/// of that kernel, and for a signed one, whose signature does not cover it.
pub fn read_kept_model(bytes: &[u8]) -> Option<solidcraft_doc::SavedModel> {
    if !is_design_container(bytes) {
        return None;
    }
    let mut reader = DesignContainerReader::new(Cursor::new(bytes)).ok()?;
    if reader.has_provenance() || !reader.has_model_cache() {
        return None;
    }
    let document = reader.reader.document(max_design()).ok()?;
    let (manifest, _) = native_cache::read_manifest(&mut reader.reader, &document).ok()?;
    native_cache::decode_geometry(&mut reader.reader, manifest).ok()
}

/// A design file read for opening ([`read_design_file_once`]): its document, the model it keeps,
/// whether it is signed, its provenance records and, when asked, the signature check, all from
/// one reading of the file.
pub struct DesignFile {
    pub doc: Document,
    /// The native file this design came from, for checking external changes before a save.
    pub disk: Option<crate::design_lock::FileStamp>,
    /// The model the file keeps; `None` for a signed file, which is evaluated from its timeline
    /// (its signature does not cover the cache).
    pub model: Option<solidcraft_doc::SavedModel>,
    /// The file has a provenance entry.
    pub signed: bool,
    /// Its provenance records, unverified: what a save appends to.
    pub chain: Option<ProvenanceChain>,
    /// The signature check, when asked for; `None` for a file without an entry.
    pub report: Option<ProvenanceReport>,
    /// The model cache another build wrote for exactly this document (another version, or the
    /// same one on another platform: [`CacheStanding::Stale`]), when the file keeps no current
    /// one. Its bodies may be shown while this build evaluates the design; it is never the
    /// design's model, never saved as one, and `None` for a signed file.
    pub stale: Option<solidcraft_doc::SavedModel>,
    /// A signed file's model cache, from this build or another, read only for a window
    /// ([`read_design_file_to_show`]): its final state is shown, view-only, while this build
    /// evaluates the design from its timeline, since the signature does not cover it. Never the
    /// design's model, never compared with or kept, and `None` for an unsigned file.
    pub shown: Option<solidcraft_doc::SavedModel>,
    /// What the design was read from, as a digest, when the file keeps no model this build takes
    /// and is not signed: what names the model a build keeps for it
    /// ([`ImportCache::design_key`]). `None` otherwise, and for a container whose parts cannot be
    /// read again.
    pub content: Option<String>,
}

/// The digest of what a design was read from (`read`: its file's bytes for a plain JSON design,
/// else [`DesignContainerReader::content_digest`]) and of the format this build read it as, so a
/// build that reads the file otherwise names another design, as the document written out again
/// did. That is never written out: an imported STEP is hashed as the file holds it.
fn content_digest(read: &str, doc: &Document) -> String {
    digest(json!([read, doc.format, doc.format_pending]).to_string().as_bytes())
}

/// A container file's bytes, for a save to copy blobs whose content has not changed since the
/// design was opened; `None` when the file is not a container or cannot be read. Bounded by the
/// design limit, which bounds what a container can be.
pub fn read_container_bytes(path: &str) -> Option<Vec<u8>> {
    let mut source = open_regular_file(path).ok()?;
    if !is_container_source(&mut source).ok()? {
        return None;
    }
    let mut bytes = Vec::new();
    source.take((max_design() as u64).saturating_add(1)).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// The file each component link of a design names, as the design stores it (relative to its own
/// folder once saved), read from `document.json` alone: no geometry, blob, cache or preview is
/// read or evaluated, so scanning a folder of designs for what they link costs one small part
/// each. A link to a design that came from the session names no file and is left out. A drawing
/// names no component links. The file is read as opening one reads it: inside the folders this
/// process may use, a regular file, within the design size limit.
pub fn read_design_link_paths(path: &str) -> Result<Vec<String>> {
    use serde::Deserialize;
    /// The part of a design's JSON that names its links' files.
    #[derive(Deserialize)]
    struct Links {
        #[serde(default)]
        links: BTreeMap<String, Link>,
    }
    #[derive(Deserialize)]
    struct Link {
        #[serde(default)]
        path: String,
    }
    let mut source = open_regular_file(path)?;
    let links: Links = if is_container_source(&mut source)? {
        let mut reader = PackageReader::new(source)?;
        if drawing::container_kind(&mut reader)? == FileKind::Drawing {
            return Ok(Vec::new());
        }
        // Read where the reader keeps it: the document's bytes are not copied again.
        let document = reader.document(max_design())?;
        serde_json::from_slice(&document).map_err(invalid)?
    } else {
        let mut bytes = Vec::new();
        source.take((max_design() as u64).saturating_add(1)).read_to_end(&mut bytes).map_err(invalid)?;
        if bytes.len() > max_design() {
            return Err(invalid("design too large"));
        }
        serde_json::from_slice(&bytes).map_err(invalid)?
    };
    Ok(links.links.into_values().map(|link| link.path).filter(|path| !path.is_empty()).collect())
}

/// The model cache another build wrote for a design ([`DesignFile::stale`]), as
/// [`read_design_file_to_open`] gives it: its manifest read and checked, its bodies not yet. An
/// open that took the model it keeps for the design uses it for nothing, so it reads it only
/// where it uses it (#29815), from the same open file.
pub struct UnreadStale {
    source: FileSource,
    manifest: Value,
}

impl UnreadStale {
    /// The model, as [`DesignFile::stale`] holds it when read at once: `None` when it cannot be read.
    pub fn read(self) -> Option<solidcraft_doc::SavedModel> {
        let mut reader = PackageReader::new(self.source).ok()?;
        native_cache::decode_geometry(&mut reader, self.manifest).ok()
    }
}

/// Another handle on the open file `source`, to read a stale cache later from ([`UnreadStale`]).
#[cfg(not(target_arch = "wasm32"))]
fn spare_handle(source: &FileSource) -> Option<FileSource> {
    source.0.try_clone().ok().map(crate::vfs::NotedFile)
}

/// None in a browser, which reads a stale cache at once.
#[cfg(target_arch = "wasm32")]
fn spare_handle(_: &FileSource) -> Option<FileSource> {
    None
}

/// [`read_design_file`] for opening a design: the document, model, signature presence,
/// provenance records and (with `verify`) the signature check all come from one open file, so
/// they describe the same bytes.
pub fn read_design_file_once(path: &str, notify: Option<impl FnOnce(DesignPreview)>, verify: bool) -> Result<DesignFile> {
    read_design_file_for(path, notify, verify, false, None)
}

/// [`read_design_file_once`] for a window, which shows a signed file's model cache while the
/// design is evaluated from its timeline ([`DesignFile::shown`]). Nothing else reads that cache:
/// a script's or the CLI's open never decodes it.
pub fn read_design_file_to_show(path: &str, notify: Option<impl FnOnce(DesignPreview)>, verify: bool) -> Result<DesignFile> {
    read_design_file_for(path, notify, verify, true, None)
}

/// [`read_design_file_once`], or with `show` [`read_design_file_to_show`], for an open that reads
/// another build's model cache only where it uses it: an unsigned file's is given unread
/// ([`UnreadStale`]) rather than in [`DesignFile::stale`].
pub fn read_design_file_to_open(
    path: &str,
    notify: Option<impl FnOnce(DesignPreview)>,
    verify: bool,
    show: bool,
) -> Result<(DesignFile, Option<UnreadStale>)> {
    let mut unread = None;
    let file = read_design_file_for(path, notify, verify, show, Some(&mut unread))?;
    Ok((file, unread))
}

fn read_design_file_for(
    path: &str,
    notify: Option<impl FnOnce(DesignPreview)>,
    verify: bool,
    show_signed: bool,
    unread: Option<&mut Option<UnreadStale>>,
) -> Result<DesignFile> {
    let _span = solidcraft_profile::span("io", "read_design_file");
    let mut source = open_regular_file(path)?;
    #[cfg(not(target_arch = "wasm32"))]
    let disk = crate::design_lock::FileStamp::from_file(&source.0);
    #[cfg(target_arch = "wasm32")]
    let disk: Option<crate::design_lock::FileStamp> = None;
    if !is_container_source(&mut source)? {
        let mut bytes = Vec::new();
        source.take((max_design() as u64).saturating_add(1)).read_to_end(&mut bytes).map_err(invalid)?;
        let doc = crate::read_design(&bytes)?;
        let content = Some(content_digest(&digest(&bytes), &doc));
        return Ok(DesignFile {
            doc,
            disk: disk.map(|stamp| stamp.with_bytes(&bytes)),
            model: None,
            signed: false,
            chain: None,
            report: None,
            stale: None,
            shown: None,
            content,
        });
    }
    let spare = unread.as_ref().and_then(|_| spare_handle(&source));
    let mut reader = DesignContainerReader::new(&mut source)?;
    let signed = reader.has_provenance();
    let cache = match spare.filter(|_| !signed) {
        // An unsigned file's stale cache, for an open that reads it only where it uses it.
        Some(spare) => reader.cache_or_stale_manifest().map(|read| read.map_err(|manifest| UnreadStale { source: spare, manifest })),
        None if signed && !show_signed => None,
        None => reader.cache_before_document().map(Ok),
    };
    let (model, stale, shown) = match cache {
        Some(Ok((model, _))) if signed => (None, None, Some(model)),
        Some(Ok((model, CacheStanding::Current))) => (Some(model), None, None),
        Some(Ok((model, CacheStanding::Stale))) => (None, Some(model), None),
        Some(Err(stale)) => {
            if let Some(unread) = unread {
                *unread = Some(stale);
            }
            (None, None, None)
        }
        None => (None, None, None),
    };
    if let Some(notify) = notify
        && model.is_none()
        && let Ok(preview) = read_preview(&mut reader.reader)
    {
        notify(preview);
    }
    let chain = reader.provenance_chain();
    let report = if verify { reader.provenance() } else { None };
    // Only when an open looks for a model kept for the design ([`DesignFile::content`]).
    let read = if model.is_none() && !signed { reader.content_digest().ok() } else { None };
    let doc = reader.read_document()?;
    let content = read.map(|read| content_digest(&read, &doc));
    // Read the same open file, after notifying the caller of its preview. The container
    // reader seeks between entries, so the bytes it visits need not cover the whole file.
    #[cfg(not(target_arch = "wasm32"))]
    let disk = disk.map(|stamp| stamp.with_file_digest(&mut source.0));
    Ok(DesignFile { doc, disk, model, signed, chain, report, stale, shown, content })
}

#[cfg(not(target_arch = "wasm32"))]
type FileSource = crate::vfs::NotedFile;
#[cfg(target_arch = "wasm32")]
type FileSource = Cursor<Vec<u8>>;

/// A file to read: inside the folders this process may use, a regular file, and at most
/// the largest design file allowed (`limits`), read from its start.
fn open_regular_file(path: &str) -> Result<FileSource> {
    #[cfg(not(target_arch = "wasm32"))]
    let mut source = {
        crate::vfs::check(path).map_err(invalid)?;
        let metadata = std::fs::metadata(path).inspect_err(crate::vfs::unread).map_err(invalid)?;
        if !metadata.is_file() {
            return Err(invalid("not a regular file"));
        }
        crate::limits::check(crate::limits::Kind::Design, metadata.len()).map_err(invalid)?;
        let file = std::fs::File::open(path).inspect_err(crate::vfs::unread).map_err(invalid)?;
        if !file.metadata().map_err(invalid)?.is_file() {
            return Err(invalid("not a regular file"));
        }
        crate::vfs::NotedFile(file)
    };
    #[cfg(target_arch = "wasm32")]
    let mut source = Cursor::new(crate::vfs::read(path, max_design()).map_err(invalid)?);
    let size = source.seek(SeekFrom::End(0)).map_err(invalid)?;
    crate::limits::check(crate::limits::Kind::Design, size).map_err(invalid)?;
    source.seek(SeekFrom::Start(0)).map_err(invalid)?;
    Ok(source)
}

/// Whether a source starts as a container does, leaving it at its start.
fn is_container_source(source: &mut FileSource) -> Result<bool> {
    let mut prefix = [0u8; 4];
    let size = source.seek(SeekFrom::End(0)).map_err(invalid)?;
    source.seek(SeekFrom::Start(0)).map_err(invalid)?;
    if size >= 4 {
        source.read_exact(&mut prefix).map_err(invalid)?;
    }
    source.seek(SeekFrom::Start(0)).map_err(invalid)?;
    Ok(is_design_container(&prefix))
}

/// Whether a newer build's import records read as this build's with nothing left over: saved
/// again, they are what the file has (serde passes over a field this build does not have, which
/// a save would then drop).
fn records_read_whole(text: &[u8]) -> Result<()> {
    // As records first, which refuses more bodies than an import makes before the text is read
    // as values.
    let records: solidcraft_kernel::ImportRecords = serde_json::from_slice(text).map_err(invalid)?;
    records_whole(text, &records)
}

/// [`records_read_whole`] for records already read from `text`.
fn records_whole(text: &[u8], records: &solidcraft_kernel::ImportRecords) -> Result<()> {
    let original: Value = serde_json::from_slice(text).map_err(invalid)?;
    let again: Value = serde_json::from_str(&solidcraft_kernel::records_text(records)?).map_err(invalid)?;
    if again != original {
        return Err(invalid("records with fields this build does not read"));
    }
    Ok(())
}

/// The STEP and records parts of one design being read. Parts are named by their content, so
/// several imports may name one part. Each part is read the first time an import names it, and
/// every import that names it shares the same text or records. The records hold at most
/// [`MAX_RECORD_BODIES`] bodies together.
struct RecordsParts {
    /// One UTF-8 source per STEP part, regardless of how many imports use it.
    steps: BTreeMap<String, Arc<str>>,
    /// Each part read so far, by name, with its records or why they do not read.
    read: BTreeMap<String, std::result::Result<Arc<solidcraft_kernel::ImportRecords>, String>>,
    /// The bodies of the parts kept so far.
    bodies: usize,
    /// The most bodies the parts kept may hold together.
    limit: usize,
    /// A newer build's design, whose records must also read whole ([`records_whole`]).
    newer: bool,
}

/// Inflate and SHA-256-verify a `step`, `records`, or `mesh` blob, recording actual inflations
/// in tests so `reopens()` can assert zero redundant payload decompression.
fn read_inflated_blob<'a, R: Read + Seek>(reader: &'a mut PackageReader<R>, name: &str, extension: &str) -> Result<&'a [u8]> {
    #[cfg(test)]
    let was_cached = reader.has_cached_blob(name);
    let bytes = reader.blob_named(name, extension)?;
    #[cfg(test)]
    if !was_cached {
        REOPENS_BLOBS_INFLATED.with(|count| count.set(count.get() + 1));
    }
    Ok(bytes)
}

fn resolve_import_blobs<R: Read + Seek>(
    reader: &mut PackageReader<R>,
    records_parts: &mut RecordsParts,
    step: &mut Arc<str>,
    records: &mut Option<solidcraft_kernel::SharedRecords>,
    step_name: Option<&str>,
    records_name: Option<Option<&str>>,
    mode: BlobReadMode,
) -> Result<()> {
    if !step.is_empty() {
        return Err(invalid("ambiguous embedded STEP and blob"));
    }
    let step_name = step_name.ok_or_else(|| invalid("missing `step_blob` reference"))?;
    match mode {
        BlobReadMode::Full => {
            // Charge every reference against the resolved budget, even when its text is shared.
            let bytes = read_inflated_blob(reader, step_name, "step")?;
            if let Some(text) = records_parts.steps.get(step_name) {
                *step = Arc::clone(text);
            } else {
                *step = std::str::from_utf8(bytes).map_err(invalid)?.into();
                records_parts.steps.insert(step_name.to_owned(), Arc::clone(step));
            }
        }
        BlobReadMode::WrittenStructureOnly => {
            reader.check_blob_named(step_name, "step")?;
        }
    }
    if let Some(opt) = records_name {
        if records.is_some() {
            return Err(invalid("ambiguous embedded import records and blob"));
        }
        let rec_name = opt.ok_or_else(|| invalid("missing `records_blob` reference"))?;
        match mode {
            BlobReadMode::Full => {
                *records = Some(solidcraft_kernel::SharedRecords::from(records_parts.get_named(reader, rec_name)?));
            }
            BlobReadMode::WrittenStructureOnly => {
                reader.check_blob_named(rec_name, "records")?;
            }
        }
    }
    Ok(())
}

fn resolve_mesh_blob<R: Read + Seek>(reader: &mut PackageReader<R>, mesh: &mut MeshData, mesh_name: Option<&str>, mode: BlobReadMode) -> Result<()> {
    let mesh_name = mesh_name.ok_or_else(|| invalid("missing `mesh_blob` reference"))?;
    match mode {
        BlobReadMode::Full => decode_mesh(read_inflated_blob(reader, mesh_name, "mesh")?, mesh),
        BlobReadMode::WrittenStructureOnly => {
            reader.check_blob_named(mesh_name, "mesh")?;
            Ok(())
        }
    }
}

impl RecordsParts {
    fn new(newer: bool, limit: usize) -> Self {
        Self { steps: BTreeMap::new(), read: BTreeMap::new(), bodies: 0, limit, newer }
    }

    /// The records of the part named `name`.
    fn get_named<R: Read + Seek>(&mut self, reader: &mut PackageReader<R>, name: &str) -> Result<Arc<solidcraft_kernel::ImportRecords>> {
        // Every reference still counts against what a design may expand to.
        let text = read_inflated_blob(reader, name, "records")?;
        if let Some(read) = self.read.get(name) {
            return read.clone().map_err(IoError::Invalid);
        }
        let read = self.parse(text);
        self.read.insert(name.to_owned(), read.as_ref().cloned().map_err(ToString::to_string));
        read
    }

    /// The records of a part not read before, counted with the parts kept.
    fn parse(&mut self, text: &[u8]) -> Result<Arc<solidcraft_kernel::ImportRecords>> {
        // Records of more bodies than an import makes are refused as they are read, as other
        // damaged records are.
        let records: solidcraft_kernel::ImportRecords = serde_json::from_slice(text).map_err(invalid)?;
        let bodies = self.bodies.saturating_add(records.bodies.len());
        if bodies > self.limit {
            return Err(invalid(format!("imports of more than {} bodies in all", self.limit)));
        }
        if self.newer {
            records_whole(text, &records)?;
        }
        self.bodies = bodies;
        Ok(Arc::new(records))
    }
}

/// A newer build's container: a feature, picture or point cloud whose payload doesn't read here
/// is kept as the file has it, and so is every part this build has no use for. `clouds` are the
/// records of the design's point clouds, each with its place in the file; those of the clouds left
/// out here leave it too.
fn hydrate_newer<R: Read + Seek>(
    doc: &mut Document,
    metadata: &Value,
    clouds: &mut Vec<(usize, &Value)>,
    container: Value,
    reader: &mut PackageReader<R>,
    records: &mut RecordsParts,
    mode: BlobReadMode,
) -> Result<()> {
    let file = Arc::make_mut(doc.newer_file.as_mut().ok_or_else(|| invalid("not a newer design"))?);
    for (index, feature) in doc.features.iter_mut().enumerate() {
        let Some(value) = metadata.get("features").and_then(|v| v.get(index)) else { continue };
        let readable = match &mut feature.kind {
            // The records must read as this build's records, all of them, within what the design's
            // records may hold, or the import is kept as the file has it rather than failing the
            // whole design when it is hydrated, or losing on save what this build does not read of
            // them. The records read here are the ones the import is given below.
            FeatureKind::Import { .. } => {
                let step_name = value.get("step_blob").and_then(Value::as_str).ok_or_else(|| invalid("missing `step_blob` reference"));
                step_name
                    .and_then(|name| match mode {
                        BlobReadMode::Full => read_inflated_blob(reader, name, "step").map(|_| ()),
                        BlobReadMode::WrittenStructureOnly => reader.check_blob_named(name, "step").map(|_| ()).map_err(IoError::from),
                    })
                    .and_then(|()| {
                        if let Some(rec_val) = value.get("records_blob") {
                            let rec_name = rec_val.as_str().ok_or_else(|| invalid("missing `records_blob` reference"))?;
                            return match mode {
                                BlobReadMode::Full => records.get_named(reader, rec_name).map(|_| ()),
                                BlobReadMode::WrittenStructureOnly => reader.check_blob_named(rec_name, "records").map(|_| ()).map_err(IoError::from),
                            };
                        }
                        // Records a newer build wrote inline are held to the same reading: saving would
                        // move them to a part of their own, without what this build does not read.
                        match value.get("records").filter(|r| !r.is_null()) {
                            Some(inline) => records_read_whole(&serde_json::to_vec(inline).map_err(invalid)?),
                            None => Ok(()),
                        }
                    })
            }
            FeatureKind::MeshImport { meshes, .. } => {
                let mut check = meshes.clone();
                check.iter_mut().enumerate().try_for_each(|(i, mesh)| {
                    let mesh_entry = value.get("meshes").and_then(|v| v.get(i)).ok_or_else(|| invalid("missing mesh metadata"))?;
                    let mesh_name = mesh_entry.get("mesh_blob").and_then(Value::as_str);
                    resolve_mesh_blob(reader, mesh, mesh_name, mode)
                })
            }
            _ => Ok(()),
        };
        if let Err(why) = readable {
            file.not_understood.push(format!("feature `{}` ({why})", feature.name));
            feature.kind = FeatureKind::NewerFileFeature { raw: solidcraft_doc::newer_file::RawFeature(Box::new(value.clone())) };
        }
    }
    let canvases_read = doc.canvases.iter().enumerate().all(|(i, canvas)| {
        canvas.data.is_empty()
            && matches!(canvas.format.as_str(), "png" | "jpeg")
            && metadata.get("canvases").and_then(|v| v.get(i)).is_some_and(|v| reader.blob(v, "image_blob", &canvas.format).is_ok())
    });
    if !canvases_read {
        doc.canvases.clear();
        file.keep_section("canvases", metadata.get("canvases").cloned().unwrap_or_default(), Some(json!([])), "pictures this version can't read");
    }
    // A cloud that doesn't read is left out by itself: the others open.
    let mut read = Vec::with_capacity(doc.point_clouds.len());
    let mut read_from = Vec::with_capacity(doc.point_clouds.len());
    for (index, cloud) in std::mem::take(&mut doc.point_clouds).into_iter().enumerate() {
        let &(at, record) = clouds.get(index).ok_or_else(|| invalid("missing point cloud metadata"))?;
        match hydrate_cloud(reader, Some(&PointCloudBlobRefs::of(record)), &mut cloud.clone()) {
            Ok(()) => {
                read.push(cloud);
                read_from.push((at, record));
            }
            Err(why) => {
                let note = solidcraft_doc::newer_file::cloud_note(record, &why.to_string());
                file.keep_record("point_clouds", at, record.clone(), note);
            }
        }
    }
    doc.point_clouds = read;
    *clouds = read_from;
    // The container's own note, when it says something this build doesn't know.
    if !is_known_container(&container) {
        file.container = Some(container);
    }
    // A blob a typed record uses comes back from that record. Others are kept only when a string in
    // what is kept or in a feature this build couldn't read is their name. One walk finds them all,
    // where a walk for each part took minutes on a file of thousands of parts and a large feature.
    let names = reader.part_names();
    let mut unused_blobs: HashSet<&str> = names.iter().map(String::as_str).filter(|name| name.starts_with("blobs/")).collect();
    let mut used = |text: &str| {
        unused_blobs.remove(text);
    };
    file.strings(&mut used);
    for feature in &doc.features {
        if let FeatureKind::NewerFileFeature { raw } = &feature.kind {
            solidcraft_format::newer::strings_in(&raw.0, &mut used);
        }
    }
    for name in &names {
        let ours = matches!(name.as_str(), "document.json" | "container.json" | FORM_DRAFT_ENTRY)
            || name.starts_with("cache/")
            || name.starts_with("drawings/")
            || plugin_part(name).is_some();
        if !ours && !unused_blobs.contains(name.as_str()) {
            file.parts.push((name.clone(), reader.limited_part(name, part_limit(name))?.into()));
        }
    }
    // Looking counts against what a design may expand to only once: the reads below are the real ones.
    reader.hydrated = 0;
    Ok(())
}

/// The plugin data key of a container part under `plugins/`, when it is one this build keeps.
fn plugin_part(name: &str) -> Option<&str> {
    name.strip_prefix(solidcraft_doc::plugin_data::PREFIX).filter(|key| solidcraft_doc::plugin_data::valid_key(key))
}

/// Open every supported part that fits and can be read. Missing data is named in the document's
/// plugin warnings; the writers refuse a save that would discard it.
fn hydrate_plugin_data<R: Read + Seek>(doc: &mut Document, reader: &mut PackageReader<R>) {
    for name in reader.part_names() {
        let Some(key) = plugin_part(&name) else { continue };
        doc.plugin_data.read_file(key, || reader.limited_part(&name, part_limit(&name)).map(|bytes| bytes.into()).map_err(|why| why.to_string()));
    }
}

/// Review markup pictures: each `markups/<guid>.png` or `.jpg` part, as its bytes. One that does
/// not read, or is not a picture, is left out; the design opens all the same.
fn hydrate_markup_images<R: Read + Seek>(doc: &mut Document, reader: &mut PackageReader<R>) {
    use solidcraft_doc::markup_image::{MAX_BYTES, MAX_FILES, MAX_TOTAL_BYTES, PREFIX, kind, valid_name};
    let mut total = 0u64;
    for name in reader.part_names() {
        let Some(file) = name.strip_prefix(PREFIX).filter(|f| valid_name(f)) else { continue };
        if doc.markup_images.len() >= MAX_FILES {
            break;
        }
        let Ok(bytes) = reader.limited_part(&name, MAX_BYTES) else { continue };
        if kind(&bytes).is_none() || total.saturating_add(bytes.len() as u64) > MAX_TOTAL_BYTES {
            continue;
        }
        total = total.saturating_add(bytes.len() as u64);
        doc.markup_images.insert(file.to_string(), bytes.into());
    }
}

/// An optional, self-declared generator label or record.
fn is_generator_metadata(value: &Value) -> bool {
    value.is_string() || value.is_object()
}

/// A `container.json` whose format and fields this build understands.
fn is_known_container(container: &Value) -> bool {
    container.get("content").is_some_and(|c| c == "drawing")
        || container.as_object().is_some_and(|fields| {
            matches!(fields.get("format").and_then(Value::as_str), Some(VERSION | LEGACY_VERSION))
                && fields.keys().all(|key| matches!(key.as_str(), "format" | "generator"))
                && fields.get("generator").is_none_or(is_generator_metadata)
        })
}

/// A container format of ours, this build's or a later one's: `solidcraft-container/N`.
pub(crate) fn is_container_version(format: &str) -> bool {
    format == LEGACY_VERSION || format.strip_prefix("solidcraft-container/").is_some_and(|n| n.parse::<u32>().is_ok())
}

/// The first five of `names`, and how many more there are.
fn first_few(names: &[String]) -> String {
    let shown = names.iter().take(5).cloned().collect::<Vec<_>>().join(", ");
    if names.len() > 5 { format!("{shown} and {} more", names.len() - 5) } else { shown }
}

/// Whether the design in `document` was written in an earlier format than this build writes.
fn older_format(document: &[u8]) -> bool {
    #[derive(serde::Deserialize)]
    struct Head<'a> {
        #[serde(borrow, default)]
        format: std::borrow::Cow<'a, str>,
    }
    let head = serde_json::from_slice::<Head>(document).ok();
    head.and_then(|head| solidcraft_doc::format::version_of(&head.format)).is_some_and(|v| v < solidcraft_doc::format::FORMAT)
}

fn read_document<R: Read + Seek>(reader: &mut PackageReader<R>) -> Result<Document> {
    read_document_within(reader, MAX_RECORD_BODIES, BlobReadMode::Full)
}

/// [`read_document`] with at most `record_bodies` bodies in the import records parts it keeps
/// (tests read with fewer than [`MAX_RECORD_BODIES`]).
fn read_document_within<R: Read + Seek>(reader: &mut PackageReader<R>, record_bodies: usize, mode: BlobReadMode) -> Result<Document> {
    if drawing::container_kind(reader)? == FileKind::Drawing {
        return Err(IoError::Invalid(crate::design::DRAWING_NOT_A_DESIGN.into()));
    }
    let bytes = reader.document(max_design())?;
    let container: Value = serde_json::from_slice(&reader.limited_part("container.json", 4096)?).map_err(invalid)?;
    let newer_container = !is_known_container(&container);
    // Recognizing generator must not lose extension parts that previously went through
    // the newer-file preservation path. A generator by itself needs no such path.
    let unknown_parts = !newer_container
        && container.get("generator").is_some()
        && reader.part_names().iter().any(|name| {
            !matches!(name.as_str(), "document.json" | "container.json" | provenance::ENTRY)
                && !name.starts_with("blobs/")
                && !name.starts_with("cache/")
                && !name.starts_with("drawings/")
                && plugin_part(name).is_none()
        });
    let generator = container.get("generator").filter(|value| is_generator_metadata(value)).cloned();
    let text = std::str::from_utf8(&bytes).map_err(invalid)?;
    let newer = newer_container || unknown_parts || solidcraft_doc::format::says_newer(text);

    let check_empty_mesh = |mesh: &MeshData| {
        if !mesh.positions.is_empty() || !mesh.triangles.is_empty() {
            return Err(invalid("ambiguous embedded mesh and blob"));
        }
        Ok(())
    };
    let mut doc = if newer {
        read_newer_document(reader, &bytes, container, newer_container, unknown_parts, record_bodies, &check_empty_mesh, mode)?
    } else {
        read_known_document(reader, &bytes, text, record_bodies, &check_empty_mesh, mode)?
    };
    doc.container_generator = generator;
    let (drawings, kept) = drawing::read(reader)?;
    doc.drawings = drawings;
    // A drawing a newer build saved that this build can't read is kept as it came: the rest of the
    // design opens, the notice names it, and saving writes it and its parts back.
    if !kept.is_empty() {
        let file = doc.newer_file.get_or_insert_with(|| {
            let current = solidcraft_doc::format::FORMAT;
            Arc::new(solidcraft_doc::newer_file::newer_file(&solidcraft_doc::format::Newer {
                format: current,
                reads_up_to: current,
                unknown_changes: vec!["a newer drawing format".into()],
            }))
        });
        let file = Arc::make_mut(file);
        for drawing in kept {
            file.not_understood.push(drawing.note);
            for (name, bytes) in drawing.parts {
                if !file.parts.iter().any(|(known, _)| *known == name) {
                    file.parts.push((name, bytes));
                }
            }
        }
    }
    Ok(doc)
}

/// Fast, zero-DOM container document reader for designs this build knows: extracts only the tiny
/// blob-reference fields from `document.json` without allocating a whole-document `Value` tree.
fn read_known_document<R: Read + Seek>(
    reader: &mut PackageReader<R>,
    bytes: &[u8],
    text: &str,
    record_bodies: usize,
    check_empty_mesh: &impl Fn(&MeshData) -> Result<()>,
    mode: BlobReadMode,
) -> Result<Document> {
    check_hdr_manifest(bytes)?;
    check_texture_manifest(bytes)?;
    let refs = extract_container_refs(bytes)?;
    let mut parts = solidcraft_doc::render_resources::ContainerParts { defer_point_cloud_complex: true, ..Default::default() };
    hydrate_hdr_from_refs(&refs.hdr_blobs, reader, &mut parts)?;
    hydrate_texture_from_refs(&refs.texture_blobs, reader, &mut parts)?;
    // Migrations and all document validation run directly on the JSON text without an extra Value
    // round-trip; binary arrays have their own equivalent numeric/index validation below.
    let mut doc = solidcraft_doc::render_resources::with_container_parts(parts, || Document::from_json(text))?;
    if !doc.drawings.is_empty() {
        return Err(invalid("ambiguous drawings in document.json and in their own entries"));
    }
    let mut records_parts = RecordsParts::new(false, record_bodies);
    hydrate_plugin_data(&mut doc, reader);
    hydrate_markup_images(&mut doc, reader);
    for (index, feature) in doc.features.iter_mut().enumerate() {
        let fref = refs.features.get(&index);
        match &mut feature.kind {
            FeatureKind::Import { step, records, .. } => {
                let step_name = fref.and_then(|r| r.step_blob.as_deref());
                let records_name = match fref.map(|r| &r.records_blob) {
                    Some(BlobField::Present(opt)) => Some(opt.as_deref()),
                    Some(BlobField::Absent) | None => None,
                };
                resolve_import_blobs(reader, &mut records_parts, step, records, step_name, records_name, mode)?;
            }
            FeatureKind::MeshImport { meshes, .. } => {
                for (mi, mesh) in meshes.iter_mut().enumerate() {
                    check_empty_mesh(mesh)?;
                    let mesh_name = fref.and_then(|r| r.meshes.get(&mi)).map(String::as_str);
                    resolve_mesh_blob(reader, mesh, mesh_name, mode)?;
                }
            }
            _ => {}
        }
    }
    for (index, canvas) in doc.canvases.iter_mut().enumerate() {
        if !canvas.data.is_empty() || !matches!(canvas.format.as_str(), "png" | "jpeg") {
            return Err(invalid("invalid canvas metadata"));
        }
        let img_name = refs.canvases.get(&index).map(String::as_str).ok_or_else(|| invalid("missing `image_blob` reference"))?;
        let bytes = reader.blob_named(img_name, &canvas.format)?;
        if bytes.len() > solidcraft_doc::canvas::MAX_CANVAS_BYTES {
            return Err(invalid("canvas too large"));
        }
        canvas.data = bytes.into();
    }
    for (index, cloud) in doc.point_clouds.iter_mut().enumerate() {
        hydrate_cloud(reader, refs.point_clouds.get(&index), cloud)?;
    }
    Ok(doc)
}

/// Newer-format container reader: preserves unknown fields, features and parts through `newer_file`,
/// bounding `Value` heap expansion so a crafted newer-tagged file cannot exhaust memory.
fn read_newer_document<R: Read + Seek>(
    reader: &mut PackageReader<R>,
    bytes: &[u8],
    container: Value,
    newer_container: bool,
    unknown_parts: bool,
    record_bodies: usize,
    check_empty_mesh: &impl Fn(&MeshData) -> Result<()>,
    mode: BlobReadMode,
) -> Result<Document> {
    let mut metadata: Value =
        solidcraft_doc::json_budget::from_slice_bounded(bytes, solidcraft_doc::json_budget::MAX_VALUE_MEMORY_BYTES).map_err(invalid)?;
    // What the drawings' images are, for a release that can't read the drawings: this build reads
    // them from the drawings and writes the list again on every save.
    let named_drawing_parts = metadata.as_object_mut().and_then(|object| object.remove("drawing_parts")).is_some();
    // HDR's typed JSON representation is deliberately strict: no empty placeholders or
    // container-only blob fields may reach the document deserializer. A newer build's section that
    // doesn't pass stays as it is, which the document reader then leaves out.
    let mut parts = solidcraft_doc::render_resources::ContainerParts::default();
    let mut found = solidcraft_doc::render_resources::ContainerParts::default();
    let done = check_hdr_manifest(bytes).and_then(|()| check_texture_manifest(bytes)).and_then(|()| {
        let hdr = hydrate_hdr_resources(&metadata, reader, &mut found)?;
        Ok(hydrate_texture_resources(&metadata, reader, &mut found)? || hdr)
    });
    if done.is_ok() {
        parts = found;
    }
    parts.defer_point_cloud_complex = true;
    let hydrated_text;
    let text = if named_drawing_parts {
        hydrated_text = serde_json::to_string(&metadata).map_err(invalid)?;
        &hydrated_text
    } else {
        std::str::from_utf8(bytes).map_err(invalid)?
    };
    let mut doc = solidcraft_doc::render_resources::with_container_parts(parts, || Document::from_json(text))?;
    if !doc.drawings.is_empty() {
        return Err(invalid("ambiguous drawings in document.json and in their own entries"));
    }
    if (newer_container || unknown_parts) && doc.newer_file.is_none() {
        let current = solidcraft_doc::format::FORMAT;
        let says =
            if newer_container { container.get("format").and_then(Value::as_str).unwrap_or("a later container") } else { "unknown container parts" }
                .to_string();
        let file = solidcraft_doc::newer_file::newer_file(&solidcraft_doc::format::Newer {
            format: current,
            reads_up_to: current,
            unknown_changes: vec![says],
        });
        doc.newer_file = Some(Arc::new(file));
    }
    // The record of each point cloud the design has: the file's, but for those already left out.
    let left_out = doc.newer_file.as_ref().map(|file| file.left_out("point_clouds")).unwrap_or_default();
    let records = metadata.get("point_clouds").and_then(Value::as_array).into_iter().flatten().enumerate();
    let mut clouds: Vec<(usize, &Value)> = records.filter(|(at, _)| !left_out.contains(at)).collect();
    let mut records_parts = RecordsParts::new(doc.newer_file.is_some(), record_bodies);
    if doc.newer_file.is_some() {
        hydrate_newer(&mut doc, &metadata, &mut clouds, container, reader, &mut records_parts, mode)?;
    }
    hydrate_plugin_data(&mut doc, reader);
    hydrate_markup_images(&mut doc, reader);
    for (index, feature) in doc.features.iter_mut().enumerate() {
        let value = metadata.get("features").and_then(|v| v.get(index)).ok_or_else(|| invalid("missing feature metadata"))?;
        match &mut feature.kind {
            FeatureKind::Import { step, records, .. } => {
                let step_name = value.get("step_blob").and_then(Value::as_str);
                let records_name = value.get("records_blob").map(Value::as_str);
                resolve_import_blobs(reader, &mut records_parts, step, records, step_name, records_name, mode)?;
            }
            FeatureKind::MeshImport { meshes, .. } => {
                for (index, mesh) in meshes.iter_mut().enumerate() {
                    check_empty_mesh(mesh)?;
                    let mesh_entry = value.get("meshes").and_then(|v| v.get(index)).ok_or_else(|| invalid("missing mesh metadata"))?;
                    let mesh_name = mesh_entry.get("mesh_blob").and_then(Value::as_str);
                    resolve_mesh_blob(reader, mesh, mesh_name, mode)?;
                }
            }
            _ => {}
        }
    }
    for (index, canvas) in doc.canvases.iter_mut().enumerate() {
        if !canvas.data.is_empty() || !matches!(canvas.format.as_str(), "png" | "jpeg") {
            return Err(invalid("invalid canvas metadata"));
        }
        let value = metadata.get("canvases").and_then(|v| v.get(index)).ok_or_else(|| invalid("missing canvas metadata"))?;
        let bytes = reader.blob(value, "image_blob", &canvas.format)?;
        if bytes.len() > solidcraft_doc::canvas::MAX_CANVAS_BYTES {
            return Err(invalid("canvas too large"));
        }
        canvas.data = bytes.into();
    }
    for (index, cloud) in doc.point_clouds.iter_mut().enumerate() {
        let (_, record) = clouds.get(index).ok_or_else(|| invalid("missing point cloud metadata"))?;
        hydrate_cloud(reader, Some(&PointCloudBlobRefs::of(record)), cloud)?;
    }
    Ok(doc)
}

#[derive(Default)]
enum BlobField {
    #[default]
    Absent,
    Present(Option<String>),
}

#[derive(Default)]
struct FeatureBlobRefs {
    step_blob: Option<String>,
    records_blob: BlobField,
    meshes: BTreeMap<usize, String>,
}

impl FeatureBlobRefs {
    fn is_empty(&self) -> bool {
        self.step_blob.is_none() && matches!(self.records_blob, BlobField::Absent) && self.meshes.is_empty()
    }
}

#[derive(Default)]
struct PointCloudBlobRefs {
    points_blob: Option<String>,
    complex_blob: BlobField,
}

impl PointCloudBlobRefs {
    /// The parts the record `value` of a point cloud names.
    fn of(value: &Value) -> Self {
        let name = |value: &Value| value.as_str().map(str::to_owned);
        Self {
            points_blob: value.get("points_blob").and_then(name),
            complex_blob: value.get("complex_blob").map_or(BlobField::Absent, |value| BlobField::Present(name(value))),
        }
    }

    fn is_empty(&self) -> bool {
        self.points_blob.is_none() && matches!(self.complex_blob, BlobField::Absent)
    }
}

#[derive(Default)]
struct ContainerRefs {
    hdr_blobs: BTreeMap<solidcraft_doc::render_resources::HdrId, String>,
    texture_blobs: BTreeMap<solidcraft_doc::render_resources::HdrId, String>,
    features: BTreeMap<usize, FeatureBlobRefs>,
    canvases: BTreeMap<usize, String>,
    point_clouds: BTreeMap<usize, PointCloudBlobRefs>,
}

/// Stream-extract only container blob reference fields from `document.json`, ignoring all other
/// sections without allocating a `serde_json::Value` DOM.
fn extract_container_refs(bytes: &[u8]) -> Result<ContainerRefs> {
    use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
    use solidcraft_doc::render_resources::HdrId;

    struct OptStringSeed;
    impl<'de> DeserializeSeed<'de> for OptStringSeed {
        type Value = Option<String>;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<Option<String>, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = Option<String>;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("optional string")
                }
                fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<Option<String>, E> {
                    Ok(Some(v.to_owned()))
                }
                fn visit_string<E: de::Error>(self, v: String) -> std::result::Result<Option<String>, E> {
                    Ok(Some(v))
                }
                fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<Option<String>, E> {
                    Ok(None)
                }
                fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<Option<String>, E> {
                    Ok(None)
                }
                fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<Option<String>, E> {
                    Ok(None)
                }
                fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<Option<String>, E> {
                    Ok(None)
                }
                fn visit_unit<E: de::Error>(self) -> std::result::Result<Option<String>, E> {
                    Ok(None)
                }
                fn visit_none<E: de::Error>(self) -> std::result::Result<Option<String>, E> {
                    Ok(None)
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Option<String>, A::Error> {
                    while seq.next_element::<IgnoredAny>()?.is_some() {}
                    Ok(None)
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Option<String>, A::Error> {
                    while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                    Ok(None)
                }
            }
            d.deserialize_any(V)
        }
    }

    struct MeshItemSeed;
    impl<'de> DeserializeSeed<'de> for MeshItemSeed {
        type Value = Option<String>;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<Option<String>, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = Option<String>;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("mesh metadata")
                }
                fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<Option<String>, E> {
                    Ok(None)
                }
                fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<Option<String>, E> {
                    Ok(None)
                }
                fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<Option<String>, E> {
                    Ok(None)
                }
                fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<Option<String>, E> {
                    Ok(None)
                }
                fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<Option<String>, E> {
                    Ok(None)
                }
                fn visit_unit<E: de::Error>(self) -> std::result::Result<Option<String>, E> {
                    Ok(None)
                }
                fn visit_none<E: de::Error>(self) -> std::result::Result<Option<String>, E> {
                    Ok(None)
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Option<String>, A::Error> {
                    while seq.next_element::<IgnoredAny>()?.is_some() {}
                    Ok(None)
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Option<String>, A::Error> {
                    let mut blob = None;
                    while let Some(key) = map.next_key::<String>()? {
                        if key == "mesh_blob" {
                            blob = map.next_value_seed(OptStringSeed)?;
                        } else {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                    Ok(blob)
                }
            }
            d.deserialize_any(V)
        }
    }

    struct MeshesSeed;
    impl<'de> DeserializeSeed<'de> for MeshesSeed {
        type Value = BTreeMap<usize, String>;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<BTreeMap<usize, String>, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = BTreeMap<usize, String>;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("meshes array")
                }
                fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_unit<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_none<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Self::Value, A::Error> {
                    while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                    Ok(BTreeMap::new())
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error> {
                    let mut out = BTreeMap::new();
                    let mut idx = 0usize;
                    while let Some(item) = seq.next_element_seed(MeshItemSeed)? {
                        if let Some(blob) = item {
                            out.insert(idx, blob);
                        }
                        idx += 1;
                    }
                    Ok(out)
                }
            }
            d.deserialize_any(V)
        }
    }

    struct FeatureItemSeed;
    impl<'de> DeserializeSeed<'de> for FeatureItemSeed {
        type Value = FeatureBlobRefs;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<FeatureBlobRefs, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = FeatureBlobRefs;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("feature metadata")
                }
                fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<Self::Value, E> {
                    Ok(FeatureBlobRefs::default())
                }
                fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<Self::Value, E> {
                    Ok(FeatureBlobRefs::default())
                }
                fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<Self::Value, E> {
                    Ok(FeatureBlobRefs::default())
                }
                fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<Self::Value, E> {
                    Ok(FeatureBlobRefs::default())
                }
                fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<Self::Value, E> {
                    Ok(FeatureBlobRefs::default())
                }
                fn visit_unit<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
                    Ok(FeatureBlobRefs::default())
                }
                fn visit_none<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
                    Ok(FeatureBlobRefs::default())
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error> {
                    while seq.next_element::<IgnoredAny>()?.is_some() {}
                    Ok(FeatureBlobRefs::default())
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Self::Value, A::Error> {
                    let mut refs = FeatureBlobRefs::default();
                    while let Some(key) = map.next_key::<String>()? {
                        match key.as_str() {
                            "step_blob" => refs.step_blob = map.next_value_seed(OptStringSeed)?,
                            "records_blob" => refs.records_blob = BlobField::Present(map.next_value_seed(OptStringSeed)?),
                            "meshes" => refs.meshes = map.next_value_seed(MeshesSeed)?,
                            _ => {
                                map.next_value::<IgnoredAny>()?;
                            }
                        }
                    }
                    Ok(refs)
                }
            }
            d.deserialize_any(V)
        }
    }

    struct FeaturesSeed;
    impl<'de> DeserializeSeed<'de> for FeaturesSeed {
        type Value = BTreeMap<usize, FeatureBlobRefs>;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<BTreeMap<usize, FeatureBlobRefs>, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = BTreeMap<usize, FeatureBlobRefs>;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("features array")
                }
                fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_unit<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_none<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Self::Value, A::Error> {
                    while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                    Ok(BTreeMap::new())
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error> {
                    let mut out = BTreeMap::new();
                    let mut idx = 0usize;
                    while idx <= solidcraft_doc::MAX_FEATURES {
                        let Some(item) = seq.next_element_seed(FeatureItemSeed)? else { break };
                        if !item.is_empty() {
                            out.insert(idx, item);
                        }
                        idx += 1;
                    }
                    while seq.next_element::<IgnoredAny>()?.is_some() {}
                    Ok(out)
                }
            }
            d.deserialize_any(V)
        }
    }

    struct CanvasItemSeed;
    impl<'de> DeserializeSeed<'de> for CanvasItemSeed {
        type Value = Option<String>;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<Option<String>, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = Option<String>;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("canvas metadata")
                }
                fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<Option<String>, E> {
                    Ok(None)
                }
                fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<Option<String>, E> {
                    Ok(None)
                }
                fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<Option<String>, E> {
                    Ok(None)
                }
                fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<Option<String>, E> {
                    Ok(None)
                }
                fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<Option<String>, E> {
                    Ok(None)
                }
                fn visit_unit<E: de::Error>(self) -> std::result::Result<Option<String>, E> {
                    Ok(None)
                }
                fn visit_none<E: de::Error>(self) -> std::result::Result<Option<String>, E> {
                    Ok(None)
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Option<String>, A::Error> {
                    while seq.next_element::<IgnoredAny>()?.is_some() {}
                    Ok(None)
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Option<String>, A::Error> {
                    let mut blob = None;
                    while let Some(key) = map.next_key::<String>()? {
                        if key == "image_blob" {
                            blob = map.next_value_seed(OptStringSeed)?;
                        } else {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                    Ok(blob)
                }
            }
            d.deserialize_any(V)
        }
    }

    struct CanvasesSeed;
    impl<'de> DeserializeSeed<'de> for CanvasesSeed {
        type Value = BTreeMap<usize, String>;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<BTreeMap<usize, String>, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = BTreeMap<usize, String>;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("canvases array")
                }
                fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_unit<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_none<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Self::Value, A::Error> {
                    while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                    Ok(BTreeMap::new())
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error> {
                    let mut out = BTreeMap::new();
                    let mut idx = 0usize;
                    while let Some(item) = seq.next_element_seed(CanvasItemSeed)? {
                        if let Some(blob) = item {
                            out.insert(idx, blob);
                        }
                        idx += 1;
                    }
                    Ok(out)
                }
            }
            d.deserialize_any(V)
        }
    }

    struct CloudItemSeed;
    impl<'de> DeserializeSeed<'de> for CloudItemSeed {
        type Value = PointCloudBlobRefs;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<PointCloudBlobRefs, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = PointCloudBlobRefs;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("point cloud metadata")
                }
                fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<Self::Value, E> {
                    Ok(PointCloudBlobRefs::default())
                }
                fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<Self::Value, E> {
                    Ok(PointCloudBlobRefs::default())
                }
                fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<Self::Value, E> {
                    Ok(PointCloudBlobRefs::default())
                }
                fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<Self::Value, E> {
                    Ok(PointCloudBlobRefs::default())
                }
                fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<Self::Value, E> {
                    Ok(PointCloudBlobRefs::default())
                }
                fn visit_unit<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
                    Ok(PointCloudBlobRefs::default())
                }
                fn visit_none<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
                    Ok(PointCloudBlobRefs::default())
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error> {
                    while seq.next_element::<IgnoredAny>()?.is_some() {}
                    Ok(PointCloudBlobRefs::default())
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Self::Value, A::Error> {
                    let mut refs = PointCloudBlobRefs::default();
                    while let Some(key) = map.next_key::<String>()? {
                        match key.as_str() {
                            "points_blob" => refs.points_blob = map.next_value_seed(OptStringSeed)?,
                            "complex_blob" => refs.complex_blob = BlobField::Present(map.next_value_seed(OptStringSeed)?),
                            _ => {
                                map.next_value::<IgnoredAny>()?;
                            }
                        }
                    }
                    Ok(refs)
                }
            }
            d.deserialize_any(V)
        }
    }

    struct CloudsSeed;
    impl<'de> DeserializeSeed<'de> for CloudsSeed {
        type Value = BTreeMap<usize, PointCloudBlobRefs>;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<BTreeMap<usize, PointCloudBlobRefs>, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = BTreeMap<usize, PointCloudBlobRefs>;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("point_clouds array")
                }
                fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_unit<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_none<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
                    Ok(BTreeMap::new())
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Self::Value, A::Error> {
                    while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                    Ok(BTreeMap::new())
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error> {
                    let mut out = BTreeMap::new();
                    let mut idx = 0usize;
                    while let Some(item) = seq.next_element_seed(CloudItemSeed)? {
                        if !item.is_empty() {
                            out.insert(idx, item);
                        }
                        idx += 1;
                    }
                    Ok(out)
                }
            }
            d.deserialize_any(V)
        }
    }

    #[derive(serde::Deserialize)]
    struct HdrBlobEntry {
        hdr_blob: String,
    }
    #[derive(serde::Deserialize)]
    struct TextureBlobEntry {
        texture_blob: String,
    }
    #[derive(Default, serde::Deserialize)]
    struct RenderBlobs {
        #[serde(default)]
        resources: BTreeMap<HdrId, HdrBlobEntry>,
        #[serde(default)]
        texture_resources: BTreeMap<HdrId, TextureBlobEntry>,
    }

    struct RootVisitor;
    impl<'de> Visitor<'de> for RootVisitor {
        type Value = ContainerRefs;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("document JSON")
        }
        fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<ContainerRefs, E> {
            Ok(ContainerRefs::default())
        }
        fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<ContainerRefs, E> {
            Ok(ContainerRefs::default())
        }
        fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<ContainerRefs, E> {
            Ok(ContainerRefs::default())
        }
        fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<ContainerRefs, E> {
            Ok(ContainerRefs::default())
        }
        fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<ContainerRefs, E> {
            Ok(ContainerRefs::default())
        }
        fn visit_unit<E: de::Error>(self) -> std::result::Result<ContainerRefs, E> {
            Ok(ContainerRefs::default())
        }
        fn visit_none<E: de::Error>(self) -> std::result::Result<ContainerRefs, E> {
            Ok(ContainerRefs::default())
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<ContainerRefs, A::Error> {
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            Ok(ContainerRefs::default())
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<ContainerRefs, A::Error> {
            let mut refs = ContainerRefs::default();
            while let Some(key) = map.next_key::<String>()? {
                match key.as_str() {
                    "render" => {
                        let render: RenderBlobs = map.next_value()?;
                        refs.hdr_blobs = render.resources.into_iter().map(|(id, e)| (id, e.hdr_blob)).collect();
                        refs.texture_blobs = render.texture_resources.into_iter().map(|(id, e)| (id, e.texture_blob)).collect();
                    }
                    "features" => refs.features = map.next_value_seed(FeaturesSeed)?,
                    "canvases" => refs.canvases = map.next_value_seed(CanvasesSeed)?,
                    "point_clouds" => refs.point_clouds = map.next_value_seed(CloudsSeed)?,
                    _ => {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
            }
            Ok(refs)
        }
    }

    let mut de = serde_json::Deserializer::from_slice(bytes);
    let refs = de.deserialize_any(RootVisitor).and_then(|r| de.end().map(|()| r)).map_err(invalid)?;
    Ok(refs)
}

fn hydrate_hdr_from_refs<R: Read + Seek>(
    blobs: &BTreeMap<solidcraft_doc::render_resources::HdrId, String>,
    reader: &mut PackageReader<R>,
    parts: &mut solidcraft_doc::render_resources::ContainerParts,
) -> Result<()> {
    use solidcraft_doc::render_resources::{HdrId, MAX_HDR_BYTES, MAX_HDR_RESOURCE_BYTES, MAX_HDR_RESOURCES};
    if blobs.len() > MAX_HDR_RESOURCES {
        return Err(invalid("at most 64 embedded HDR resources"));
    }
    let mut total = 0usize;
    for (id, blob_name) in blobs {
        let remaining = MAX_HDR_RESOURCE_BYTES.saturating_sub(total).min(MAX_HDR_BYTES);
        let bytes = reader.limited_blob_named(blob_name, "hdr", remaining)?;
        if HdrId::of(bytes) != *id {
            return Err(invalid("HDR resource key does not match its blob hash"));
        }
        total = total.checked_add(bytes.len()).ok_or_else(|| invalid("HDR resource size overflow"))?;
        parts.hdr.insert(*id, bytes.to_vec());
    }
    Ok(())
}

fn hydrate_texture_from_refs<R: Read + Seek>(
    blobs: &BTreeMap<solidcraft_doc::render_resources::HdrId, String>,
    reader: &mut PackageReader<R>,
    parts: &mut solidcraft_doc::render_resources::ContainerParts,
) -> Result<()> {
    use solidcraft_doc::{
        render_resources::HdrId,
        render_texture_resources::{MAX_TEXTURE_BYTES, MAX_TEXTURE_RESOURCE_BYTES, MAX_TEXTURE_RESOURCES},
    };
    if blobs.len() > MAX_TEXTURE_RESOURCES {
        return Err(invalid("at most 32 embedded texture resources"));
    }
    let mut total = 0usize;
    for (id, blob_name) in blobs {
        let remaining = MAX_TEXTURE_RESOURCE_BYTES.saturating_sub(total).min(MAX_TEXTURE_BYTES);
        let bytes = reader.limited_blob_named(blob_name, "texture", remaining)?;
        if HdrId::of(bytes) != *id {
            return Err(invalid("texture resource key does not match its blob hash"));
        }
        total = total.checked_add(bytes.len()).ok_or_else(|| invalid("texture resource size overflow"))?;
        parts.textures.insert(*id, bytes.to_vec());
    }
    Ok(())
}

/// Admit the resource map before Value allocation or duplicate-key coalescing. Encoded
/// sources in a container are mandatory blobs, never arbitrary inline base64 strings.
fn check_hdr_manifest(bytes: &[u8]) -> Result<()> {
    use serde::{
        Deserialize,
        de::{MapAccess, Visitor},
    };
    use solidcraft_doc::render_resources::{HdrId, MAX_HDR_RESOURCES};
    #[derive(Default, Deserialize)]
    struct Render {
        #[serde(default, deserialize_with = "resources")]
        resources: (),
    }
    #[derive(Deserialize)]
    struct Metadata {
        #[serde(default)]
        render: Render,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Entry {
        #[serde(deserialize_with = "kind")]
        kind: (),
        #[serde(deserialize_with = "data")]
        data: (),
        #[serde(deserialize_with = "blob")]
        hdr_blob: (),
    }
    fn marker<'de, D: serde::Deserializer<'de>>(d: D, expected: &'static str) -> std::result::Result<(), D::Error> {
        let raw = <&serde_json::value::RawValue>::deserialize(d)?;
        let maximum = match expected {
            "radiance_hdr" => 12,
            "empty data" => 0,
            _ => 74,
        };
        if raw.get().len() > maximum * 6 + 2 {
            return Err(serde::de::Error::custom("HDR metadata marker exceeds its budget"));
        }
        let value: String = serde_json::from_str(raw.get()).map_err(serde::de::Error::custom)?;
        let valid = match expected {
            "radiance_hdr" => value == "radiance_hdr",
            "empty data" => value.is_empty(),
            _ => value
                .strip_prefix("blobs/")
                .and_then(|v| v.strip_suffix(".hdr"))
                .is_some_and(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))),
        };
        if valid { Ok(()) } else { Err(serde::de::Error::custom(format!("HDR metadata requires {expected}"))) }
    }
    fn kind<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<(), D::Error> {
        marker(d, "radiance_hdr")
    }
    fn data<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<(), D::Error> {
        marker(d, "empty data")
    }
    fn blob<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<(), D::Error> {
        marker(d, "an HDR blob reference")
    }
    fn resources<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<(), D::Error> {
        struct Resources;
        impl<'de> Visitor<'de> for Resources {
            type Value = ();
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("unique bounded HDR blob references")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
                let mut keys = BTreeSet::new();
                while let Some(id) = map.next_key::<HdrId>()? {
                    if keys.len() == MAX_HDR_RESOURCES || !keys.insert(id) {
                        return Err(serde::de::Error::custom("too many or duplicate embedded HDR resources"));
                    }
                    let Entry { kind: (), data: (), hdr_blob: () } = map.next_value()?;
                }
                Ok(())
            }
        }
        d.deserialize_map(Resources)
    }
    let Metadata { render: Render { resources: () } } = serde_json::from_slice(bytes).map_err(invalid)?;
    Ok(())
}

/// Takes each HDR's part out for the reader (`parts`), leaving its record `{kind, data: ""}`.
fn hydrate_hdr_resources<R: Read + Seek>(
    metadata: &Value,
    reader: &mut PackageReader<R>,
    parts: &mut solidcraft_doc::render_resources::ContainerParts,
) -> Result<bool> {
    use solidcraft_doc::render_resources::{HdrId, MAX_HDR_RESOURCE_BYTES, MAX_HDR_RESOURCES};

    let Some(resources) = metadata.get("render").and_then(|render| render.get("resources")) else {
        return Ok(false);
    };
    let resources = resources.as_object().ok_or_else(|| invalid("HDR resources must be an object"))?;
    if resources.len() > MAX_HDR_RESOURCES {
        return Err(invalid("at most 64 embedded HDR resources"));
    }
    let mut total = 0usize;
    for (key, value) in resources {
        let id: HdrId = serde_json::from_value(Value::String(key.clone())).map_err(invalid)?;
        if !value.as_object().is_some_and(|fields| fields.len() == 3)
            || value.get("kind").and_then(Value::as_str) != Some("radiance_hdr")
            || value.get("data").and_then(Value::as_str) != Some("")
        {
            return Err(invalid("HDR metadata requires radiance_hdr, empty data and one blob; inline data plus blob is ambiguous"));
        }
        let remaining = MAX_HDR_RESOURCE_BYTES.saturating_sub(total).min(solidcraft_doc::render_resources::MAX_HDR_BYTES);
        let bytes = reader.limited_blob(value, "hdr_blob", "hdr", remaining)?;
        if HdrId::of(bytes) != id {
            return Err(invalid("HDR resource key does not match its blob hash"));
        }
        total = total.checked_add(bytes.len()).ok_or_else(|| invalid("HDR resource size overflow"))?;
        // The record keeps naming its part: a newer build's section this build keeps as it came
        // still says which part it needs, so saving keeps the part too.
        parts.hdr.insert(id, bytes.to_vec());
    }
    Ok(!resources.is_empty())
}

/// Texture manifests are checked before Value allocation, including duplicate keys,
/// bounded provenance and strict empty-payload/blob markers.
fn check_texture_manifest(bytes: &[u8]) -> Result<()> {
    use serde::{
        Deserialize,
        de::{MapAccess, Visitor},
    };
    use solidcraft_doc::{
        render_resources::HdrId,
        render_texture_resources::{MAX_TEXTURE_RESOURCES, TextureProvenance},
    };
    #[derive(Default, Deserialize)]
    struct Render {
        #[serde(default, deserialize_with = "resources")]
        texture_resources: (),
    }
    #[derive(Deserialize)]
    struct Metadata {
        #[serde(default)]
        render: Render,
    }
    fn marker<'de, D: serde::Deserializer<'de>>(d: D, field: &'static str) -> std::result::Result<(), D::Error> {
        let raw = <&serde_json::value::RawValue>::deserialize(d)?;
        let maximum = match field {
            "kind" => 14,
            "data" => 0,
            _ => 78,
        };
        if raw.get().len() > maximum * 6 + 2 {
            return Err(serde::de::Error::custom("texture metadata marker exceeds its budget"));
        }
        let value: String = serde_json::from_str(raw.get()).map_err(serde::de::Error::custom)?;
        let valid = match field {
            "kind" => value == "opaque_texture",
            "data" => value.is_empty(),
            _ => value
                .strip_prefix("blobs/")
                .and_then(|v| v.strip_suffix(".texture"))
                .is_some_and(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))),
        };
        if valid { Ok(()) } else { Err(serde::de::Error::custom("invalid texture metadata marker")) }
    }
    fn kind<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<(), D::Error> {
        marker(d, "kind")
    }
    fn data<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<(), D::Error> {
        marker(d, "data")
    }
    fn blob<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<(), D::Error> {
        marker(d, "blob")
    }
    fn provenance<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<(), D::Error> {
        let raw = <&serde_json::value::RawValue>::deserialize(d)?;
        if raw.get().len() > 48 * 1024 {
            return Err(serde::de::Error::custom("texture provenance exceeds its budget"));
        }
        let value: TextureProvenance = serde_json::from_str(raw.get()).map_err(serde::de::Error::custom)?;
        value.validate().map_err(serde::de::Error::custom)
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Entry {
        #[serde(deserialize_with = "kind")]
        kind: (),
        #[serde(deserialize_with = "data")]
        data: (),
        #[serde(deserialize_with = "blob")]
        texture_blob: (),
        #[serde(deserialize_with = "provenance")]
        provenance: (),
    }
    fn resources<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<(), D::Error> {
        struct Resources;
        impl<'de> Visitor<'de> for Resources {
            type Value = ();
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("unique bounded texture blob references")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
                let mut keys = BTreeSet::new();
                while let Some(id) = map.next_key::<HdrId>()? {
                    if keys.len() >= MAX_TEXTURE_RESOURCES || !keys.insert(id) {
                        return Err(serde::de::Error::custom("too many or duplicate embedded texture resources"));
                    }
                    let Entry { kind: (), data: (), texture_blob: (), provenance: () } = map.next_value()?;
                }
                Ok(())
            }
        }
        d.deserialize_map(Resources)
    }
    let Metadata { render: Render { texture_resources: () } } = serde_json::from_slice(bytes).map_err(invalid)?;
    Ok(())
}
/// Takes each texture's part out for the reader (`parts`), as [`hydrate_hdr_resources`].
fn hydrate_texture_resources<R: Read + Seek>(
    metadata: &Value,
    reader: &mut PackageReader<R>,
    parts: &mut solidcraft_doc::render_resources::ContainerParts,
) -> Result<bool> {
    use solidcraft_doc::{
        render_resources::HdrId,
        render_texture_resources::{MAX_TEXTURE_BYTES, MAX_TEXTURE_RESOURCE_BYTES, MAX_TEXTURE_RESOURCES},
    };
    let Some(resources) = metadata.get("render").and_then(|render| render.get("texture_resources")) else {
        return Ok(false);
    };
    let resources = resources.as_object().ok_or_else(|| invalid("texture resources must be an object"))?;
    if resources.len() > MAX_TEXTURE_RESOURCES {
        return Err(invalid("at most 32 embedded texture resources"));
    }
    let mut total = 0usize;
    for (key, value) in resources {
        let id: HdrId = serde_json::from_value(Value::String(key.clone())).map_err(invalid)?;
        if !value.as_object().is_some_and(|fields| fields.len() == 4)
            || value.get("kind").and_then(Value::as_str) != Some("opaque_texture")
            || value.get("data").and_then(Value::as_str) != Some("")
        {
            return Err(invalid("texture metadata requires opaque_texture, empty data, provenance and one blob"));
        }
        let remaining = MAX_TEXTURE_RESOURCE_BYTES.saturating_sub(total).min(MAX_TEXTURE_BYTES);
        let bytes = reader.limited_blob(value, "texture_blob", "texture", remaining)?;
        if HdrId::of(bytes) != id {
            return Err(invalid("texture resource key does not match its blob hash"));
        }
        total = total.checked_add(bytes.len()).ok_or_else(|| invalid("texture resource size overflow"))?;
        parts.textures.insert(id, bytes.to_vec());
    }
    Ok(!resources.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::Vec2;

    /// A save copies an import's source blob from the container the design came from when the
    /// content has not changed: the file it writes is the one encoding the content writes, and an
    /// edited import is a new blob, so a copied one can never carry old geometry into a design.
    #[test]
    fn a_save_reuses_an_unchanged_import_blob_and_an_edit_writes_a_new_one() {
        let step = "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n".repeat(64);
        let mut doc = Document::new("Reuse");
        doc.add_feature(
            FeatureKind::Import {
                file: "reuse.step".into(),
                step: step.clone().into(),
                components: Vec::new(),
                skip: Vec::new(),
                records: None,
                body_index: None,
            },
            None,
        )
        .unwrap();
        let first = write_design_container(&doc).unwrap();
        let reused = write_design_container_reusing(&doc, DesignCompression::Fast, None, None, None, &first).unwrap();
        assert_eq!(first, reused, "a save that copies the blob writes the same container");
        let back = DesignContainerReader::new(Cursor::new(reused)).unwrap().read_document().unwrap();
        assert_eq!(back.to_json(), doc.to_json());

        let mut edited = Document::new("Reuse");
        edited
            .add_feature(
                FeatureKind::Import {
                    file: "reuse.step".into(),
                    step: format!("{step}/* edited */\n").into(),
                    components: Vec::new(),
                    skip: Vec::new(),
                    records: None,
                    body_index: None,
                },
                None,
            )
            .unwrap();
        let fresh = write_design_container_reusing(&edited, DesignCompression::Fast, None, None, None, &first).unwrap();
        assert_ne!(fresh, first, "an edited import is a new blob");
        let back = DesignContainerReader::new(Cursor::new(fresh)).unwrap().read_document().unwrap();
        assert_eq!(back.to_json(), edited.to_json(), "the edit is what the file holds");

        // A source damaged or cut short on disk is not copied from, and never fails the save.
        let broken = [&first[..first.len() / 2], b"not a container".as_slice(), &[]];
        for source in broken {
            let saved = write_design_container_reusing(&doc, DesignCompression::Fast, None, None, None, source).unwrap();
            assert_eq!(saved, first, "a source that cannot be read is a save that encodes");
        }
    }

    #[test]
    fn a_missing_design_file_is_a_check_error_not_an_unsigned_design() {
        let path = std::env::temp_dir().join(format!("solidcraft-check-missing-{}.sc", std::process::id()));
        let _ = std::fs::remove_file(&path);
        assert!(read_design_provenance_file_checked(&path.to_string_lossy()).is_err());
    }

    #[test]
    fn a_readable_unsigned_design_has_no_report_and_no_error() {
        let doc = Document::new("Unsigned");
        let path = std::env::temp_dir().join(format!("solidcraft-check-unsigned-{}.sc", std::process::id()));
        std::fs::write(&path, write_design_container(&doc).unwrap()).unwrap();
        assert!(read_design_provenance_file_checked(&path.to_string_lossy()).unwrap().is_none());
        let _ = std::fs::remove_file(&path);
    }

    /// Building a design file under a watch that asks to stop (a cancelled save) stops with
    /// "save cancelled", before the next part; unwatched, it is built as ever.
    #[test]
    fn a_watched_container_stops_when_its_save_is_cancelled() {
        struct Stop;
        impl solidcraft_kernel::watch::Watch for Stop {
            fn cancelled(&self) -> bool {
                true
            }
            fn progress(&self, _: &'static str, _: usize, _: usize) {}
        }
        let doc = Document::new("Cancelled");
        let e = solidcraft_kernel::watch::watching(std::sync::Arc::new(Stop), || {
            write_design_container_with_thumbnail(&doc, DesignCompression::Fast, None, None, None)
        })
        .unwrap_err();
        assert_eq!(e.to_string(), "save cancelled");
        assert!(write_design_container_with_thumbnail(&doc, DesignCompression::Fast, None, None, None).is_ok());
    }

    struct CountingReader {
        source: Cursor<Vec<u8>>,
        count: std::rc::Rc<std::cell::Cell<usize>>,
    }

    impl Read for CountingReader {
        fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
            let count = self.source.read(bytes)?;
            self.count.set(self.count.get() + count);
            Ok(count)
        }
    }

    impl Seek for CountingReader {
        fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
            self.source.seek(position)
        }
    }

    #[test]
    fn seekable_reader_rejects_oversized_source_before_reading() {
        struct Oversized;
        impl Read for Oversized {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                panic!("oversized input must be rejected before any allocation or read");
            }
        }
        impl Seek for Oversized {
            fn seek(&mut self, _: SeekFrom) -> std::io::Result<u64> {
                Ok(crate::MAX_DESIGN_BYTES as u64 + 1)
            }
        }
        assert!(DesignContainerReader::new(Oversized).is_err());
    }

    /// #18686 (was #3221's refusal): the file limit guards opening, not keeping. A design past it is
    /// still written in full, where it used to be refused and left Save, Save As and autosave failing.
    /// A 1 MB limit for this thread stands in for the real one.
    #[test]
    fn a_design_over_the_open_limit_is_still_written_not_refused() {
        let mut doc = Document::new("Past the limit");
        // A 1 MB limit for this thread; the design is a couple of MB of noise, which barely deflates.
        crate::limits::test_cap::set(Some(1 << 20));
        let step = noise(2_600_000);
        doc.add_feature(
            FeatureKind::Import {
                file: "huge.step".into(),
                step: step.into(),
                components: Vec::new(),
                skip: Vec::new(),
                records: None,
                body_index: None,
            },
            None,
        )
        .unwrap();
        let bytes = write_design_container(&doc).unwrap();
        assert!(bytes.len() > max_design(), "{} bytes is not past the limit", bytes.len());
        assert!(is_design_container(&bytes));
        // Opening it is refused under this limit, so the save's check that it opens again
        // (`reopens`) reads it without the limits for opening a file.
        assert!(crate::read_design(&bytes).unwrap_err().to_string().contains("too large"));
        crate::limits::test_cap::set(None);
        assert!(crate::read_design(&bytes).is_ok());
    }

    /// A coloured cloud is 15 bytes a point, so one a cloud may hold can be over the open limit; the
    /// save encodes it instead of refusing it (#18686). A 1 MB limit for this thread stands in for
    /// the real one.
    #[test]
    fn a_coloured_cloud_over_the_open_limit_is_still_encoded() {
        use solidcraft_doc::point_cloud::{ColorBy, Colors, Complex, PointCloud, Points};
        crate::limits::test_cap::set(Some(1 << 20));
        let n = max_design() / 15 + 1;
        let cloud = PointCloud {
            id: solidcraft_doc::ids::ObjectId::numbered(1),
            name: "Scan".into(),
            file: "scan.ply".into(),
            origin: cad_values::Vec3::new(0.0, 0.0, 0.0),
            points: Points::new(vec![0.0; n * 3].into()),
            colors: Colors(vec![128; n * 3].into()),
            source_points: n as u64,
            units: "mm".into(),
            up: Default::default(),
            transform: solidcraft_doc::IDENTITY,
            point_size: 2.0,
            color_by: ColorBy::File,
            color: None,
            height_range: None,
            visible: true,
            complex: Complex::default(),
            color_property: None,
            filters: Vec::new(),
            source: String::new(),
            max_points: None,
        };
        let encoded = encode_cloud(&cloud);
        let limit = max_design();
        crate::limits::test_cap::set(None);
        let bytes = encoded.expect("a valid cloud is written whatever the open limit");
        assert_eq!(bytes.len(), n * 15 + 24);
        assert!(bytes.len() > limit);
    }

    #[test]
    fn seekable_preview_defers_large_source_blob_until_document_read() {
        let mut doc = Document::new("Deferred source");
        let step = noise(2_600_000);
        doc.add_feature(
            FeatureKind::Import {
                file: "large.step".into(),
                step: step.clone().into(),
                components: Vec::new(),
                skip: Vec::new(),
                records: None,
                body_index: None,
            },
            None,
        )
        .unwrap();
        let preview = DesignPreview { meshes: vec![mesh()], ..Default::default() };
        let bytes = write_design_container_with_preview(&doc, DesignCompression::Fast, Some(&preview)).unwrap();
        let count = std::rc::Rc::new(std::cell::Cell::new(0));
        let source = CountingReader { source: Cursor::new(bytes), count: count.clone() };
        let mut reader = DesignContainerReader::new(source).unwrap();
        assert_eq!(reader.preview().unwrap().meshes[0].positions, preview.meshes[0].positions);
        // ZIP directory scans may touch a bounded suffix of a source blob. They
        // must not load its multi-megabyte payload to obtain the saved picture.
        assert!(count.get() < 256 * 1024, "read {} bytes before display", count.get());
        let restored = reader.read_document().unwrap();
        assert_eq!(restored.to_json(), doc.to_json());
        assert!(count.get() >= step.len() / 4);
    }

    #[test]
    fn seekable_reader_validates_required_blobs_after_preview() {
        let doc = document();
        let preview = DesignPreview { meshes: vec![mesh()], ..Default::default() };
        let mut bytes = write_design_container_with_preview(&doc, DesignCompression::Fast, Some(&preview)).unwrap();
        // The first part written is the (compressed) STEP source: damage its data.
        let name = u16::from_le_bytes([bytes[26], bytes[27]]) as usize;
        let extra = u16::from_le_bytes([bytes[28], bytes[29]]) as usize;
        assert!(bytes[30..30 + name].ends_with(b".step"));
        bytes[30 + name + extra + 2] ^= 0x55;
        let mut reader = DesignContainerReader::new(Cursor::new(bytes)).unwrap();
        assert!(reader.preview().is_some());
        assert!(reader.read_document().is_err());
    }

    #[test]
    fn seekable_reader_without_preview_preserves_authoritative_document() {
        let doc = document();
        let bytes = write_design_container(&doc).unwrap();
        let mut source = Cursor::new(bytes);
        source.set_position(17); // Constructor starts from the whole source, not its cursor.
        let mut reader = DesignContainerReader::new(source).unwrap();
        assert!(reader.preview().is_none());
        assert_eq!(reader.read_document().unwrap().to_json(), doc.to_json());
        assert!(DesignContainerReader::new(Cursor::new(vec![0u8; 1])).is_err());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn file_reader_refuses_nonfiles_before_notifying_preview() {
        let directory = std::env::temp_dir();
        let result = read_design_file(directory.to_str().unwrap(), Some(|_| panic!("non-file supplied a preview"))).map(|(doc, _)| doc);
        assert!(result.is_err_and(|e| e.to_string().contains("not a regular file")));
    }

    /// A saved model of one state holding `bodies`, none made by rounds (no document evaluated
    /// it: enough for the container, which stores whatever model it is given).
    fn saved_model(bodies: Vec<solidcraft_kernel::Body>) -> solidcraft_doc::SavedModel {
        let records: Vec<Value> = (0..bodies.len())
            .map(|i| json!({"name": format!("Body{i}"), "feature": 1, "component": 0, "key": "0000000000000001", "names": 0, "body": i}))
            .collect();
        let state = json!({
            "bodies": [[0, bodies.len()]], "sketches": [], "body_counter": 7, "sheets": [], "construct": [], "threads": [],
            "sketch_key_set": 0, "blend_edges": {}, "fitted": {}, "tapered": {}, "named_faces": [],
        });
        solidcraft_doc::SavedModel {
            records: json!({
                "features": [{"id": 1, "fingerprint": "0000000000000000", "ms": 0.0, "skipped": false, "state": 0}],
                "states": [state], "model_bodies": records, "names": [{"faces": [], "info": []}], "sketches": [], "sheets": [],
                "threads": [], "rounds": [], "sketch_key_sets": [{"set": [], "drop": []}], "named_faces": [],
            }),
            bodies,
        }
    }

    fn native_geometry() -> solidcraft_doc::SavedModel {
        saved_model(vec![solidcraft_kernel::box_solid(cad_values::Vec3::ZERO, cad_values::Vec3::new(10., 20., 30.)).unwrap()])
    }

    #[test]
    fn a_build_of_unknown_source_never_trusts_a_cache_outside_tests() {
        assert!(!native_cache::source_trusted("unknown", false));
        assert!(native_cache::source_trusted("unknown", true));
        assert!(native_cache::source_trusted("0123abc", false));
    }

    #[cfg(not(target_arch = "wasm32"))]
    mod evaluation_scope {
        use std::fs;

        /// doc stores display values, and these are the modules that carry them. A model is computed
        /// by doc's own code, which must not name the display crates: the cache is keyed by doc and
        /// its geometry crates, not by the display ones, so a body or a plan derived from viewport or
        /// render code would change something the cache cannot see.
        ///
        /// What this guard does not catch: a call through a re-export in a document-value module
        /// (allowed, and the module is where the reference lives), a macro-generated path, and a
        /// semantic change that arrives through a keyed crate's constant. A document-value module that
        /// starts computing a model moves off this list, and one that stops using the display crates
        /// fails here until it is removed from it.
        #[test]
        fn a_model_is_computed_without_the_display_crates() {
            const DOCUMENT_VALUES: [&str; 13] = [
                "appearance.rs",
                "document.rs",
                "drawing_view.rs",
                "drawing/view.rs",
                "pbr_appearance.rs",
                "render_aging.rs",
                "render_coat.rs",
                "render_job.rs",
                "render_optics.rs",
                "render_resources.rs",
                "render_settings.rs",
                "render_surface.rs",
                "render_texture_resources.rs",
            ];
            let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/doc/src");
            let mut pending = vec![src.clone()];
            let mut allowed: Vec<String> = Vec::new();
            while let Some(dir) = pending.pop() {
                for entry in fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
                    let path = entry.unwrap().path();
                    if path.is_dir() {
                        pending.push(path);
                        continue;
                    }
                    let Some(name) = path.to_str() else { continue };
                    if !name.ends_with(".rs") || name.ends_with("_tests.rs") {
                        continue;
                    }
                    let text = fs::read_to_string(&path).unwrap();
                    let Some((line, text)) = text
                        .lines()
                        .enumerate()
                        .find_map(|(i, l)| (l.contains("solidcraft_viewport") || l.contains("solidcraft_render")).then_some((i + 1, l.trim())))
                    else {
                        continue;
                    };
                    let relative = path.strip_prefix(&src).unwrap().to_string_lossy().replace('\\', "/");
                    if !DOCUMENT_VALUES.contains(&relative.as_str()) {
                        panic!("{relative}:{line}: doc computes models without the display crates, but this file names one: {text}");
                    }
                    allowed.push(relative);
                }
            }
            for name in DOCUMENT_VALUES {
                assert!(
                    allowed.iter().any(|a| a.as_str() == name),
                    "crates/doc/src/{name} no longer names a display crate: remove it from DOCUMENT_VALUES"
                );
            }
        }
    }

    #[test]
    fn form_draft_detection_reads_only_the_recovery_directory() {
        let doc = Document::new("Recovery");
        let draft = br#"{"test":"draft"}"#;
        let recovery = write_recovery_container(&doc, Some(draft)).unwrap();
        assert!(has_form_recovery_draft(&recovery).unwrap());
        assert_eq!(read_recovery_container(&recovery).unwrap().1.as_deref(), Some(draft.as_slice()));
        assert!(!has_form_recovery_draft(&write_design_container(&doc).unwrap()).unwrap());
        assert!(!has_form_recovery_draft(doc.to_json().as_bytes()).unwrap());
    }

    #[test]
    fn native_cache_round_trip_and_preview_defer_original_sources() {
        let mut doc = Document::new("Native cache");
        let step = noise(2_600_000);
        doc.add_feature(
            FeatureKind::Import {
                file: "large.step".into(),
                step: step.clone().into(),
                components: Vec::new(),
                skip: Vec::new(),
                records: None,
                body_index: None,
            },
            None,
        )
        .unwrap();
        let bodies = native_geometry();
        let bytes = write_design_container_with_cache(&doc, DesignCompression::Fast, None, Some(&bodies)).unwrap();
        let entries = parts(&bytes);
        assert!(entries.contains_key("cache/bodies.bin"));
        assert!(!entries.contains_key("cache/preview.bin"));
        assert_eq!(read_design_geometry(&bytes).unwrap().bodies[0].body.face_count(), bodies.bodies[0].face_count());
        assert_eq!(bytes, write_design_container_with_cache(&doc, DesignCompression::Fast, None, Some(&bodies)).unwrap());
        let count = std::rc::Rc::new(std::cell::Cell::new(0));
        let mut reader = DesignContainerReader::new(CountingReader { source: Cursor::new(bytes), count: count.clone() }).unwrap();
        assert!(!reader.preview().unwrap().meshes.is_empty());
        assert!(count.get() < 256 * 1024, "read {} bytes before native display", count.get());
        assert_eq!(reader.read_document().unwrap().to_json(), doc.to_json());
        assert!(count.get() >= step.len() / 4);
    }

    #[test]
    fn model_cache_stores_repeated_parts_once_and_keeps_placed_copies() {
        use cad_values::Vec3;
        let part = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 20., 30.)).unwrap();
        let share = solidcraft_kernel::DisplayShare::new(part.clone());
        let mut bodies = vec![part.clone(), part.clone()];
        for x in [50., 90.] {
            let moved = solidcraft_kernel::transform(&part, Vec3::new(x, 0., 0.), Vec3::ZERO, Vec3::Z, 0.).unwrap();
            let t = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [x, 0., 0., 1.]];
            bodies.push(moved.with_display_share(&share, t));
        }
        let model = saved_model(bodies);
        let doc = document();
        let bytes = write_design_container_with_cache(&doc, DesignCompression::Fast, None, Some(&model)).unwrap();
        let manifest: Value = serde_json::from_slice(&parts(&bytes)["cache/model.json"]).unwrap();
        assert_eq!(manifest["slices"].as_array().unwrap().len(), 3, "the part and each placed copy, once each");
        let read = DesignContainerReader::new(Cursor::new(&bytes)).unwrap().geometry().unwrap();
        assert_eq!(read.records, model.records);
        assert_eq!(read_design_geometry(&bytes).unwrap().body_counter, 7);
        let copies: Vec<_> = read.bodies[2..].iter().map(|b| b.display_share().unwrap()).collect();
        assert_eq!(copies[0].0.id(), copies[1].0.id(), "copies show one display again");
        assert_eq!(copies[1].1[3][0], 90.);
        assert!(read.bodies[0].display_share().is_none());
        for (a, b) in model.bodies.iter().zip(&read.bodies) {
            assert_eq!(solidcraft_kernel::encode_native_body(a).unwrap(), solidcraft_kernel::encode_native_body(b).unwrap());
        }
    }

    #[test]
    fn the_native_cache_carries_a_mesh_bodys_fan_diagonals() {
        use cad_values::Vec3;
        // A quad as two triangles with its fan diagonal marked, as an OBJ's reader marks it
        // (#26924): a design reopened from its cache shows the same edges as before saving.
        let body = solidcraft_kernel::mesh_body_with_fan_diagonals(
            &[Vec3::ZERO, Vec3::new(1., 0., 0.), Vec3::new(1., 1., 0.), Vec3::new(0., 1., 0.)],
            &[[0, 1, 2], [0, 2, 3]],
            &[],
            &[[0, 2]],
        )
        .unwrap();
        let model = saved_model(vec![body]);
        let doc = document();
        let bytes = write_design_container_with_cache(&doc, DesignCompression::Fast, None, Some(&model)).unwrap();
        let read = DesignContainerReader::new(Cursor::new(&bytes)).unwrap().geometry().unwrap();
        assert_eq!(read.bodies[0].fan_diagonals().unwrap(), &[[0, 2]]);
    }

    /// Two evaluations of the same feature can take different times. Only the time changes
    /// here, not the document name, the geometry, or the choice of states to keep (#33202).
    #[test]
    fn feature_timings_do_not_change_saved_design_bytes() {
        let doc = document();
        let mut model = native_geometry();
        let save = |model: &solidcraft_doc::SavedModel| write_design_container_with_cache(&doc, DesignCompression::Fast, None, Some(model)).unwrap();
        model.records["features"][0]["ms"] = json!(4.19);
        let first = save(&model);
        model.records["features"][0]["ms"] = json!(0.36);
        let second = save(&model);
        assert!(first == second, "feature timing changed the saved design");
        assert_eq!(model.records["features"][0]["ms"], 0.36, "the running model keeps its timing");
        let reopened = DesignContainerReader::new(Cursor::new(&first)).unwrap().geometry().unwrap();
        assert_eq!(reopened.records["features"][0]["ms"], 0.0);
        assert_eq!(reopened.final_state().unwrap().bodies.len(), 1);
        assert!(first == save(&reopened), "resaving the cache changed the design");
    }

    /// The model cache's manifest, written straight from the model's records (not copied into a
    /// JSON tree first), is byte for byte what writing it as a tree wrote: the same keys in the
    /// same (sorted) order, the same numbers.
    #[test]
    fn the_model_cache_manifest_is_what_a_json_tree_writes() {
        use cad_values::Vec3;
        let part = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 20., 30.)).unwrap();
        let share = solidcraft_kernel::DisplayShare::new(part.clone());
        let t = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [50.5, -0.25, 1e-7, 1.]];
        let moved = solidcraft_kernel::transform(&part, Vec3::new(50.5, -0.25, 1e-7), Vec3::ZERO, Vec3::Z, 0.).unwrap();
        let model = saved_model(vec![part.clone(), moved.with_display_share(&share, t)]);
        let bytes = write_design_container_with_cache(&document(), DesignCompression::Fast, None, Some(&model)).unwrap();
        let manifest = &parts(&bytes)["cache/model.json"];
        let tree: Value = serde_json::from_slice(manifest).unwrap();
        assert_eq!(serde_json::to_vec(&tree).unwrap(), *manifest);
        assert_eq!(tree["model"], model.records);
        assert_eq!(tree.as_object().unwrap().len(), 13, "{:?}", tree.as_object().unwrap().keys().collect::<Vec<_>>());
    }

    /// An import kept as B-rep records (a FreeCAD or Rhino file read through cadmpeg) is saved in
    /// a part of its own and opens with the same records, which build the same body.
    #[test]
    fn an_import_kept_as_records_survives_saving_and_opening() {
        use cad_values::Vec3;
        let part = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 20., 30.)).unwrap();
        let brep = solidcraft_kernel::brep_record(&part).unwrap();
        let body = solidcraft_kernel::RecordBody {
            name: "Block".into(),
            path: vec!["block".into()],
            instance: None,
            color: Some([0.2, 0.4, 0.6]),
            paint: None,
            hidden: false,
            placement: None,
            face_origin: (0..brep.faces.len() as u64).collect(),
            brep: Some(brep),
            sheet: false,
            copy_of: None,
            mesh: None,
            unchecked_faces: Vec::new(),
            own_form: None,
        };
        let tree = vec![solidcraft_kernel::StepNode {
            name: "block".into(),
            occurrence: None,
            transform: [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]],
            metadata: Default::default(),
            bodies: vec![0],
            items: Vec::new(),
            left_out: Vec::new(),
            children: Vec::new(),
        }];
        let records = Arc::new(solidcraft_kernel::ImportRecords::new(vec![body], tree, Vec::new(), "FreeCAD".into()));
        let mut doc = Document::new("Records");
        let kind = FeatureKind::Import {
            file: "block.FCStd".into(),
            step: "".into(),
            components: Vec::new(),
            skip: Vec::new(),
            records: Some(records.clone().into()),
            body_index: None,
        };
        doc.add_feature(kind, None).unwrap();
        let volume = |doc: &Document| {
            let mut model = solidcraft_doc::Model::new();
            model.evaluate(doc);
            assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
            let body = &model.state().bodies[0].body;
            // The evaluated body has the record's colour.
            assert_eq!(body.color(), Some([0.2, 0.4, 0.6]));
            solidcraft_kernel::measure(body).unwrap().volume
        };
        assert!((volume(&doc) - 6000.0).abs() < 1e-6);
        let bytes = write_design_container(&doc).unwrap();
        assert!(parts(&bytes).keys().any(|k| k.ends_with(".records")), "{:?}", parts(&bytes).keys().collect::<Vec<_>>());
        let opened = crate::read_design(&bytes).unwrap();
        let Some(FeatureKind::Import { step, records: Some(read), .. }) = opened.features.first().map(|f| &f.kind) else { panic!("no records") };
        assert!(step.is_empty());
        assert_eq!(**read, *records);
        assert!((volume(&opened) - 6000.0).abs() < 1e-6);
    }

    /// #9170: a mesh body (an imported STL) is kept in the model cache with the rest of the
    /// model, as its own triangles, colour and paint. One mesh body left the whole cache out, so
    /// opening the design evaluated every feature again.
    /// The names a STEP file gives its colours survive saving a design with its model and opening
    /// it from that cache: the kernel bodies' own encoding keeps no names, the records do.
    #[test]
    fn model_cache_keeps_the_names_of_imported_colours() {
        use cad_values::Vec3;
        let part = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 20., 30.)).unwrap();
        let faces = vec![solidcraft_kernel::FacePaint { face: 0, color: [0., 0., 1.], opacity: 1., name: Some("Accent".into()) }];
        let named = part.with_color(Some([0.5, 0.5, 0.5])).with_paint(Some(solidcraft_kernel::Paint {
            opacity: 1.,
            faces,
            name: Some("Body grey".into()),
            layer: None,
        }));
        let step = solidcraft_kernel::step_export(&[&named], "named").unwrap();
        let mut doc = Document::new("Named colours");
        doc.add_feature(
            FeatureKind::Import {
                file: "named.step".into(),
                step: step.into(),
                components: Vec::new(),
                skip: Vec::new(),
                records: None,
                body_index: None,
            },
            None,
        )
        .unwrap();
        let mut model = solidcraft_doc::Model::new();
        model.evaluate(&doc);
        let names = |model: &solidcraft_doc::Model| {
            let state = model.state();
            let paint = state.bodies[0].body.paint().cloned().unwrap();
            (paint.name, paint.faces.iter().map(|f| f.name.clone()).collect::<Vec<_>>())
        };
        let evaluated = names(&model);
        assert_eq!(evaluated, (Some("Body grey".into()), vec![Some("Accent".into())]));
        let saved = model.saved(&doc).unwrap();
        let bytes = write_design_container_with_cache(&doc, DesignCompression::Fast, None, Some(&saved)).unwrap();
        let read = DesignContainerReader::new(Cursor::new(&bytes)).unwrap().geometry().expect("the cache reads back");
        assert!(read.bodies.iter().all(|b| b.paint().is_none_or(|p| p.name.is_none())), "the body encoding has no names");
        let reopened = solidcraft_doc::Model::adopt(&doc, &read).unwrap();
        assert_eq!(names(&reopened), evaluated);
    }

    #[test]
    fn model_cache_keeps_mesh_bodies_with_the_rest_of_the_model() {
        use cad_values::Vec3;
        let corners = [Vec3::ZERO, Vec3::new(10., 0., 0.), Vec3::new(0., 10., 0.), Vec3::new(0., 0., 10.)];
        let tetra = solidcraft_kernel::mesh_body(&corners, &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]])
            .unwrap()
            .with_color(Some([0.25, 0.5, 0.75]))
            .with_paint(Some(solidcraft_kernel::Paint { opacity: 0.5, faces: Vec::new(), name: None, layer: None }));
        let block = solidcraft_kernel::box_solid(Vec3::new(40., 0., 0.), Vec3::new(60., 20., 20.)).unwrap();
        let model = saved_model(vec![block, tetra.clone()]);
        let doc = document();
        let bytes = write_design_container_with_cache(&doc, DesignCompression::Fast, None, Some(&model)).unwrap();
        let entries = parts(&bytes);
        let manifest: Value = serde_json::from_slice(&entries["cache/model.json"]).expect("the cache is written");
        assert_eq!(manifest["slices"].as_array().unwrap().len(), 2);
        let read = DesignContainerReader::new(Cursor::new(&bytes)).unwrap().geometry().unwrap();
        assert_eq!(read.records, model.records);
        assert_eq!(solidcraft_kernel::encode_native_body(&read.bodies[0]).unwrap(), solidcraft_kernel::encode_native_body(&model.bodies[0]).unwrap());
        let mesh = &read.bodies[1];
        assert_eq!(mesh.triangle_mesh(), tetra.triangle_mesh());
        assert_eq!((mesh.color(), mesh.paint()), (tetra.color(), tetra.paint()));
        // The picture shown while opening draws the mesh body with its own triangles.
        let preview = read_design_preview(&bytes).unwrap();
        assert_eq!(preview.meshes.len(), 2);
        let (positions, triangles) = tetra.triangle_mesh().unwrap();
        assert_eq!(&*preview.meshes[1].positions, &positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect::<Vec<_>>()[..]);
        assert_eq!(&*preview.meshes[1].triangles, &triangles.iter().flatten().copied().collect::<Vec<_>>()[..]);
        assert_eq!(preview.meshes[1].color, tetra.color());

        // A changed or cut-short mesh slice (signed again, so it reaches the slice's reader) is a
        // cache miss or another mesh, never a crash.
        let range = |i: usize| manifest["slices"][1][i].as_u64().unwrap() as usize;
        let (start, length) = (range(0), range(1));
        let unpacked = manifest["unpacked"].as_u64().unwrap() as usize;
        let payload = repeats::unpack(&entries["cache/bodies.bin"], unpacked).unwrap();
        assert_eq!(payload.len(), start + length, "the mesh slice is the last");
        let with = |payload: &[u8], length: usize| {
            let mut entries = entries.clone();
            let mut manifest = manifest.clone();
            let packed = repeats::pack(payload);
            manifest["payload"] = json!(digest(&packed));
            manifest["unpacked"] = json!(payload.len());
            manifest["slices"][1][1] = json!(length);
            entries.insert("cache/model.json".into(), serde_json::to_vec(&manifest).unwrap());
            entries.insert("cache/bodies.bin".into(), packed);
            package(&entries)
        };
        assert!(read_design_geometry(&with(&payload, length)).is_some(), "signed again as it was, it reads");
        for n in (start..start + length).step_by(5) {
            let mut changed = payload.clone();
            changed[n] ^= 0xff;
            let changed = with(&changed, length);
            assert!(std::panic::catch_unwind(|| (read_design_geometry(&changed), read_design_preview(&changed))).is_ok(), "byte {n}");
            assert!(read_design_geometry(&with(&payload[..n], n - start)).is_none(), "cut short at {n}");
        }
    }

    /// A model cache that does not fit the design file is left out: the save succeeds, and the
    /// design reads back as saved.
    /// The features' text is put into the design's record as it is made: `document.json` is what
    /// writing the whole record as one JSON value gives, its fields in the same order.
    #[test]
    fn a_design_is_written_a_feature_at_a_time_as_it_is_whole() {
        let mut one = Document::new("One");
        one.add_feature(
            serde_json::from_value(json!({"type": "box", "corner": [0.0, 0.0, 0.0], "length": "1", "width": "2", "height": "3"})).unwrap(),
            Some("B"),
        )
        .unwrap();
        for doc in [Document::new("Empty"), one, document()] {
            let bytes = write_design_container(&doc).unwrap();
            let text = parts(&bytes).remove("document.json").unwrap();
            let whole: Value = serde_json::from_slice(&text).unwrap();
            assert_eq!(whole["features"].as_array().map(Vec::len), Some(doc.features.len()), "{}", doc.name);
            assert!(serde_json::to_vec(&whole).unwrap() == text, "{}", doc.name);
            assert_eq!(crate::read_design(&bytes).unwrap().to_json(), doc.to_json(), "{}", doc.name);
        }
    }

    #[test]
    fn a_model_cache_too_big_for_the_file_is_left_out_not_a_failed_save() {
        let doc = document();
        let bytes =
            write_container(&doc, DesignCompression::Fast, None, Some(&native_geometry()), None, 70_000, ContainerContents::Design, None).unwrap();
        assert!(!parts(&bytes).contains_key("cache/model.json") && !parts(&bytes).contains_key("cache/bodies.bin"));
        assert!(!DesignContainerReader::new(Cursor::new(&bytes)).unwrap().has_model_cache(), "the omitted cache is observable without decoding");
        assert!(read_design_geometry(&bytes).is_none());
        assert_eq!(crate::read_design(&bytes).unwrap().to_json(), doc.to_json());
        // With room for it, the same model is kept.
        let bytes = write_container(
            &doc,
            DesignCompression::Fast,
            None,
            Some(&native_geometry()),
            None,
            crate::MAX_DESIGN_BYTES,
            ContainerContents::Design,
            None,
        )
        .unwrap();
        assert!(read_design_geometry(&bytes).is_some());
        assert!(DesignContainerReader::new(Cursor::new(&bytes)).unwrap().has_model_cache());
    }

    #[test]
    fn optional_caches_keep_a_compressible_design_within_the_expanded_open_limit() {
        let mut doc = Document::new("Compressible imports");
        for pad in ["a", "b"] {
            doc.add_feature(
                FeatureKind::Import {
                    file: format!("{pad}.step"),
                    step: pad.repeat(2 << 20).into(),
                    components: Vec::new(),
                    skip: Vec::new(),
                    records: None,
                    body_index: None,
                },
                None,
            )
            .unwrap();
        }
        let required = write_design_container_with_cache(&doc, DesignCompression::Fast, None, None).unwrap();
        let expanded: usize = parts(&required).values().map(Vec::len).sum();
        // Both imports fit individually. Together the required entries leave at most one
        // byte for optional parts, despite plenty of space in the compressed file.
        crate::limits::test_cap::set(Some(expanded.div_ceil(2)));
        let preview = DesignPreview { meshes: vec![mesh()], ..Default::default() };
        let bytes = write_design_container_with_cache(&doc, DesignCompression::Fast, Some(&preview), Some(&native_geometry())).unwrap();
        let reopened = crate::read_design(&bytes);
        assert!(!DesignContainerReader::from_written_bytes(&bytes).unwrap().exceeds_expanded_open_limit());

        // Lower the cap just enough that only the sum of the required entries exceeds it.
        crate::limits::test_cap::set(Some((expanded - 1) / 2));
        assert!(bytes.len() < max_design());
        assert!(DesignContainerReader::new(Cursor::new(&bytes)).is_err());
        assert!(DesignContainerReader::from_written_bytes(&bytes).unwrap().exceeds_expanded_open_limit());
        crate::limits::test_cap::set(None);
        assert_eq!(reopened.unwrap().to_json(), doc.to_json());
        assert_eq!(bytes, required);
    }

    /// When an imported body fails round-trip encoding or decoding, the refusal specifically identifies
    /// the failing body and feature rather than misdiagnosing the refusal as file size budget (#21610).
    #[test]
    fn unencodable_body_refusal_identifies_body_and_feature_name() -> Result<()> {
        use cad_values::Vec3;
        let broken = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 10., 10.))?.with_paint(Some(solidcraft_kernel::Paint {
            opacity: 1.0,
            faces: vec![solidcraft_kernel::FacePaint { face: usize::MAX, color: [1.0, 0.0, 0.0], opacity: 1.0, name: None }],
            name: None,
            layer: None,
        }));
        let mut model = saved_model(vec![broken]);
        model.records["model_bodies"][0]["name"] = json!("CoolingFin");
        let doc_json = json!({
            "features": [{"id": 1, "name": "GPU Cooler Import"}]
        });
        let doc_bytes = serde_json::to_vec(&doc_json).map_err(invalid)?;
        let err = native_cache::encode_model(&model, &doc_bytes, usize::MAX).err().ok_or_else(|| invalid("expected encode error"))?;
        assert!(
            err.to_string().contains("body 'CoolingFin' in feature 'GPU Cooler Import' could not be stored exactly"),
            "unexpected error message: {err}"
        );
        let refusal = take_last_cache_refusal().ok_or_else(|| invalid("refusal reason was captured"))?;
        assert!(refusal.contains("body 'CoolingFin' in feature 'GPU Cooler Import' could not be stored exactly"), "unexpected refusal: {refusal}");
        assert!(!refusal.contains("design file budget"), "must not blame budget: {refusal}");

        let mut doc = document();
        doc.features[0].id = 1;
        doc.features[0].name = "GPU Cooler Import".into();
        let bytes = write_design_container_with_cache(&doc, DesignCompression::Fast, None, Some(&model))?;
        assert!(!DesignContainerReader::new(Cursor::new(&bytes))?.has_model_cache());
        let refusal = take_last_cache_refusal().ok_or_else(|| invalid("refusal captured after write_design_container"))?;
        assert!(refusal.contains("CoolingFin") && refusal.contains("GPU Cooler Import"), "write_design_container captured refusal: {refusal}");
        Ok(())
    }

    /// A box the cache cannot store exactly (a paint on a face it does not have).
    fn unencodable_box() -> solidcraft_kernel::Body {
        solidcraft_kernel::box_solid(cad_values::Vec3::ZERO, cad_values::Vec3::new(10., 10., 10.)).unwrap().with_paint(Some(
            solidcraft_kernel::Paint {
                opacity: 1.0,
                faces: vec![solidcraft_kernel::FacePaint { face: usize::MAX, color: [1.0, 0.0, 0.0], opacity: 1.0, name: None }],
                name: None,
                layer: None,
            },
        ))
    }

    /// A model of one feature per entry of `held`, whose state holds the first `held[i]` bodies:
    /// body `k` is made by feature `k + 1` (named `Body{k}`).
    fn held_timeline_model(bodies: Vec<solidcraft_kernel::Body>, held: &[usize]) -> solidcraft_doc::SavedModel {
        let mut model = saved_model(bodies);
        for k in 0..held.iter().copied().max().unwrap_or(0) {
            model.records["model_bodies"][k]["feature"] = json!(k + 1);
        }
        let state = |n: usize| {
            json!({
                "bodies": [[0, n]], "sketches": [], "body_counter": 7, "sheets": [], "construct": [], "threads": [],
                "sketch_key_set": 0, "blend_edges": {}, "fitted": {}, "tapered": {}, "named_faces": [],
            })
        };
        model.records["states"] = json!(held.iter().map(|n| state(*n)).collect::<Vec<_>>());
        model.records["features"] = json!(
            (0..held.len())
                .map(|i| json!({"id": i + 1, "fingerprint": "0000000000000000", "ms": 0.0, "skipped": false, "state": i}))
                .collect::<Vec<_>>()
        );
        model
    }

    /// #21610: one body that fails the round-trip does not cost the whole cache. The states that
    /// hold it are left out (a state lists all of its bodies), the others are kept and read back,
    /// and the note names the body, its feature and why, never the design file budget.
    #[test]
    fn a_body_that_fails_the_round_trip_leaves_out_only_the_states_holding_it() -> Result<()> {
        let healthy = || solidcraft_kernel::box_solid(cad_values::Vec3::ZERO, cad_values::Vec3::new(10., 20., 30.));
        // Feature 1 makes a healthy body, feature 2 a body that cannot be stored, feature 3 merges
        // it away: the final state is healthy, the state of feature 2 is not.
        let mut model = held_timeline_model(vec![healthy()?, unencodable_box()], &[1, 2, 1]);
        model.records["model_bodies"][1]["name"] = json!("CoolingFin");
        let metadata =
            serde_json::to_vec(&json!({"features": [{"id": 1, "name": "Base"}, {"id": 2, "name": "Fin Import"}, {"id": 3, "name": "Merge"}]}))
                .map_err(invalid)?;
        take_last_cache_refusal();
        take_last_cache_partial();
        let (manifest, _) = native_cache::encode_model(&model, &metadata, usize::MAX)?;
        let manifest: Value = serde_json::from_slice(&manifest).map_err(invalid)?;
        let features = manifest["model"]["features"].as_array().ok_or_else(|| invalid("features"))?;
        let kept: Vec<bool> = features.iter().map(|f| f.get("state").is_some()).collect();
        assert_eq!(kept, [true, false, true], "only the feature whose state holds the failing body is left out");
        assert_eq!(manifest["bodies"].as_array().map(Vec::len), Some(1), "the failing body is not stored");
        let note = take_last_cache_partial().ok_or_else(|| invalid("a note of what was left out"))?;
        assert!(note.contains("body 'CoolingFin' in feature 'Fin Import' could not be stored exactly"), "{note}");
        assert!(note.contains("1 feature left without a cached state"), "{note}");
        assert!(!note.contains("design file budget"), "{note}");
        assert!(take_last_cache_refusal().is_none(), "a partial cache is not a refusal");

        // Written to a file and read back: the cache is there and sound, the final state is the
        // healthy one, and the body that failed is not in it.
        let mut doc = document();
        assert_eq!(doc.features.len(), 3);
        for ((feature, id), name) in doc.features.iter_mut().zip(1..).zip(["Base", "Fin Import", "Merge"]) {
            feature.id = id;
            feature.name = name.into();
        }
        let bytes = write_design_container_with_cache(&doc, DesignCompression::Fast, None, Some(&model))?;
        assert!(DesignContainerReader::new(Cursor::new(&bytes))?.has_model_cache());
        let back = DesignContainerReader::new(Cursor::new(&bytes))?.geometry().ok_or_else(|| invalid("the partial cache reads back"))?;
        assert_eq!(back.bodies.len(), 1);
        assert_eq!(back.final_state()?.bodies.len(), 1);
        assert!(take_last_cache_partial().is_some());
        Ok(())
    }

    /// When the final state holds the body that fails, nothing sound is left to keep: no cache,
    /// and the refusal names the body and the reason, not the design file budget (#21610).
    #[test]
    fn a_failing_body_in_the_final_state_still_refuses_the_cache_naming_it() -> Result<()> {
        let healthy = solidcraft_kernel::box_solid(cad_values::Vec3::ZERO, cad_values::Vec3::new(10., 20., 30.))?;
        let mut model = held_timeline_model(vec![healthy, unencodable_box()], &[1, 2]);
        model.records["model_bodies"][1]["name"] = json!("CoolingFin");
        let metadata = serde_json::to_vec(&json!({"features": [{"id": 1, "name": "Base"}, {"id": 2, "name": "Fin Import"}]})).map_err(invalid)?;
        take_last_cache_partial();
        let err = native_cache::encode_model(&model, &metadata, usize::MAX).err().ok_or_else(|| invalid("expected a refusal"))?;
        assert!(err.to_string().contains("body 'CoolingFin' in feature 'Fin Import' could not be stored exactly"), "{err}");
        let refusal = take_last_cache_refusal().ok_or_else(|| invalid("a refusal reason"))?;
        assert!(refusal.contains("CoolingFin") && refusal.contains("Fin Import") && !refusal.contains("design file budget"), "{refusal}");
        assert!(take_last_cache_partial().is_none());
        Ok(())
    }

    /// A model that is too big for the file is still refused for its size, and says so, not as a
    /// body that could not be stored.
    #[test]
    fn a_real_size_overflow_is_still_reported_as_one() -> Result<()> {
        let model = native_geometry();
        take_last_cache_refusal();
        assert!(native_cache::encode_model(&model, b"{}", 16).is_err());
        let refusal = take_last_cache_refusal().ok_or_else(|| invalid("a size refusal"))?;
        assert!(refusal.contains("room in the file") && !refusal.contains("could not be stored exactly"), "{refusal}");
        Ok(())
    }

    /// #20724: the cap on the cache's manifest follows the design file limit (an eighth of it, the
    /// 32 MiB it always was at the default), saving and reading. A manifest just over 32 MiB is
    /// left out at the default limit, kept when the limit allows it, and refused on a read under
    /// the default limit, where it is never read unbounded.
    #[test]
    fn the_model_cache_manifest_cap_follows_the_design_file_limit() {
        let mut model = native_geometry();
        // A body with a 40 MiB name makes a manifest over 32 MiB without a model that big. The name
        // is a field the manifest keeps as it is, also when the cache is thinned to the final state
        // (an extra key on the records is dropped there, and left a small manifest).
        model.records["model_bodies"][0]["name"] = json!("x".repeat(40 << 20));
        let doc = document();
        // At the default limit: left out, as before.
        assert!(native_cache::encode_model(&model, b"{}", usize::MAX).is_err());
        let bytes = write_container(&doc, DesignCompression::Fast, None, Some(&model), None, 2 << 30, ContainerContents::Design, None).unwrap();
        assert!(!DesignContainerReader::new(Cursor::new(&bytes)).unwrap().has_model_cache());
        // With a limit that allows it: kept, and read back from the cache.
        crate::limits::test_cap::set(Some(1 << 30));
        let (manifest, _) = native_cache::encode_model(&model, b"{}", usize::MAX).unwrap();
        assert!(manifest.len() > 32 << 20, "{} bytes is not past the default cap", manifest.len());
        let bytes = write_container(&doc, DesignCompression::Fast, None, Some(&model), None, 2 << 30, ContainerContents::Design, None).unwrap();
        assert!(DesignContainerReader::new(Cursor::new(&bytes)).unwrap().has_model_cache());
        // Read back under the larger cap. The 40 MiB body name is only padding for the manifest, so
        // the check is that the cache reads, not a model built from that name.
        assert!(DesignContainerReader::new(Cursor::new(&bytes)).unwrap().geometry().is_some());
        // Back at the default limit the same file's oversized manifest is refused, not read.
        crate::limits::test_cap::set(None);
        assert!(DesignContainerReader::new(Cursor::new(&bytes)).unwrap().geometry().is_none());
    }

    /// Opening a design with its model validates its document once, where the document is read
    /// (`read_document`); reading the model first validated it a second time, a whole parse and
    /// validation of a large design. A broken document still fails the open, as it did.
    #[test]
    fn opening_with_a_model_cache_validates_the_document_once() {
        let validated = || native_cache::VALIDATED.with(std::cell::Cell::get);
        let doc = document();
        let bytes = write_design_container_with_cache(&doc, DesignCompression::Fast, None, Some(&native_geometry())).unwrap();
        let before = validated();
        let alone = DesignContainerReader::new(Cursor::new(&bytes)).unwrap().geometry().unwrap();
        assert_eq!(validated(), before + 1, "the model alone checks its document");
        let mut reader = DesignContainerReader::new(Cursor::new(&bytes)).unwrap();
        let model = reader.geometry_before_document().unwrap();
        assert_eq!(validated(), before + 1, "opening leaves it to read_document");
        assert_eq!(reader.read_document().unwrap().to_json(), doc.to_json());
        assert_eq!(model.records, alone.records);
        assert_eq!(model.bodies.len(), alone.bodies.len());

        // A broken document whose cache is signed for it: the open fails with read_document's
        // error, as when the model was read with the document validated (and so missed).
        let entries = parts(&bytes);
        let mut manifest: Value = serde_json::from_slice(&entries["cache/model.json"]).unwrap();
        let mut metadata: Value = serde_json::from_slice(&entries["document.json"]).unwrap();
        metadata["features"] = json!(5);
        let truncated = entries["document.json"][..entries["document.json"].len() / 2].to_vec();
        for broken in [serde_json::to_vec(&metadata).unwrap(), truncated] {
            let mut entries = entries.clone();
            manifest["document"] = json!(digest(&broken));
            entries.insert("cache/model.json".into(), serde_json::to_vec(&manifest).unwrap());
            entries.insert("document.json".into(), broken);
            let bytes = package(&entries);
            assert!(DesignContainerReader::new(Cursor::new(&bytes)).unwrap().geometry().is_none());
            let expected = read(&bytes).unwrap_err().to_string();
            let mut reader = DesignContainerReader::new(Cursor::new(&bytes)).unwrap();
            let _ = reader.geometry_before_document();
            assert_eq!(reader.read_document().unwrap_err().to_string(), expected);
        }
    }

    #[test]
    fn a_saved_body_past_the_file_item_budget_reopens_from_the_saved_model() -> Result<()> {
        // A body the kernel built with more items than the fixed cap on a record from outside it,
        // as Convert Mesh makes of 200 000 triangles: the box with five of its edges polylines
        // that together hold more points than that cap, each within the file's list budget (as
        // the converted part's many faces and edges are). The saved model keeps it (its file pays
        // for its items), so the design opens with it instead of evaluating its history again.
        use cad_values::Vec3;
        use solidcraft_kernel::api::record::brep::{Curve, MAX_ITEMS};

        let per_edge = MAX_ITEMS / 5 + 1;
        let mut record = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0))?.try_record().unwrap().clone();
        for edge in &mut record.edges[..5] {
            edge.curve = Curve::Polyline { points: (0..per_edge).map(|i| [i as f64 * 1e-6, 0., 0.]).collect() };
        }
        assert!(record.validate().is_err(), "the record must be past the fixed item cap");
        let body = solidcraft_kernel::Body::from_record(record)?;

        let model = saved_model(vec![body]);
        let bytes = write_design_container_with_cache(&document(), DesignCompression::Fast, None, Some(&model))?;
        assert_eq!(native_cache::take_last_cache_refusal(), None);
        let reopened = DesignContainerReader::new(Cursor::new(&bytes))?.geometry().ok_or_else(|| invalid("the saved model was dropped"))?;
        assert_eq!(reopened.bodies.len(), 1);
        let back = reopened.bodies[0].try_record().unwrap();
        assert_eq!(back.faces.len(), 6);
        for edge in &back.edges[..5] {
            assert!(matches!(&edge.curve, Curve::Polyline { points } if points.len() == per_edge));
        }
        Ok(())
    }

    /// W206: a weld's bead that cannot be stored is left out, and nothing is encoded again for it: a part, the
    /// bead that fails and a sound one are three encodings. The part and the sound bead are kept, and the
    /// model's own states lack nothing to tell of.
    #[test]
    fn a_bead_that_cannot_be_stored_encodes_nothing_twice_w558() -> Result<()> {
        use solidcraft_doc::weld_beads::SavedBeads;
        let cube = |size: f64| solidcraft_kernel::box_solid(cad_values::Vec3::ZERO, cad_values::Vec3::new(size, 20., 30.));
        let bead = |weld, body| SavedBeads {
            weld,
            bodies: vec![body],
            notices: Vec::new(),
            region: Vec::new(),
            touches: Default::default(),
            as_saved: false,
        };
        let model = saved_model(vec![cube(10.)?]).with_weld_beads(vec![bead(1, unencodable_box()), bead(2, cube(5.)?)]);
        take_last_cache_partial();
        let before = native_cache::ENCODED_UNIQUE.with(std::cell::Cell::get);
        let (manifest, _) = native_cache::encode_model(&model, b"{}", usize::MAX)?;
        assert_eq!(native_cache::ENCODED_UNIQUE.with(std::cell::Cell::get) - before, 3);
        assert!(take_last_cache_partial().is_none(), "no state of the model is left out");
        let manifest: Value = serde_json::from_slice(&manifest).map_err(invalid)?;
        assert_eq!(manifest["model"]["features"][0]["state"], json!(0));
        assert_eq!([&manifest["bodies"], &manifest["slices"]].map(|l| l.as_array().map(Vec::len)), [Some(2); 2]);
        let beads = manifest["model"]["weld_beads"].as_array().ok_or_else(|| invalid("beads"))?;
        assert_eq!(beads.iter().map(|b| (&b["weld"], &b["bodies"])).collect::<Vec<_>>(), [(&json!(2), &json!([1]))]);
        Ok(())
    }

    /// A weld of two beads, one that cannot be stored: the sound one is left out with it, and its bytes, kept
    /// for the next save, stay whole. The second save, of the same model, writes the same; a third one,
    /// with that bead a body of its own, takes the kept bytes and they open as the solid they were.
    #[test]
    fn a_bead_left_out_of_one_save_is_whole_in_the_next() -> Result<()> {
        use solidcraft_doc::weld_beads::SavedBeads;
        let cube = |size: f64| solidcraft_kernel::box_solid(cad_values::Vec3::ZERO, cad_values::Vec3::new(size, 20., 30.));
        let saved = |model: &solidcraft_doc::SavedModel| -> Result<(usize, (Vec<u8>, Vec<u8>))> {
            let before = native_cache::ENCODED_UNIQUE.with(std::cell::Cell::get);
            let written = native_cache::encode_model(model, b"{}", usize::MAX)?;
            Ok((native_cache::ENCODED_UNIQUE.with(std::cell::Cell::get) - before, written))
        };
        let (part, sound) = (cube(10.)?, cube(5.)?);
        let beads = SavedBeads {
            weld: 1,
            bodies: vec![unencodable_box(), sound.clone()],
            notices: Vec::new(),
            region: Vec::new(),
            touches: Default::default(),
            as_saved: false,
        };
        let model = saved_model(vec![part.clone()]).with_weld_beads(vec![beads]);
        let (first, written) = saved(&model)?;
        let manifest: Value = serde_json::from_slice(&written.0).map_err(invalid)?;
        assert_eq!((first, manifest["bodies"].as_array().map(Vec::len)), (3, Some(1)), "the part alone is stored");
        let (second, again) = saved(&model)?;
        assert_eq!(second, 1, "only the bead that cannot be stored is tried again");
        assert!(again == written, "and the same bytes are written");

        let alone = saved_model(vec![part, sound]);
        assert_eq!(saved(&alone)?.0, 0, "both are kept from the save before");
        let bytes = write_design_container_with_cache(&document(), DesignCompression::Fast, None, Some(&alone))?;
        let opened = DesignContainerReader::new(Cursor::new(&bytes))?.geometry().ok_or_else(|| invalid("missing cache"))?;
        let volumes: Vec<_> = opened.bodies.iter().map(|b| b.volume_at(1e-9).unwrap_or(0.).round()).collect();
        assert_eq!(volumes, [6000., 3000.]);
        Ok(())
    }

    #[test]
    fn a_second_save_encodes_only_the_bodies_changed_since_the_first() -> Result<()> {
        use cad_values::Vec3;

        let encoded = |model: &solidcraft_doc::SavedModel| -> Result<(usize, Vec<u8>, Vec<u8>)> {
            let before = native_cache::ENCODED_UNIQUE.with(std::cell::Cell::get);
            let (manifest, payload) = native_cache::encode_model(model, b"{}", usize::MAX)?;
            Ok((native_cache::ENCODED_UNIQUE.with(std::cell::Cell::get) - before, manifest, payload))
        };
        let a = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0))?;
        let b = solidcraft_kernel::box_solid(Vec3::new(20.0, 0.0, 0.0), Vec3::new(30.0, 5.0, 5.0))?;
        let model = saved_model(vec![a.clone(), b.clone()]);
        let (first, manifest, payload) = encoded(&model)?;
        assert_eq!(first, 2);
        let (second, manifest_again, payload_again) = encoded(&model)?;
        assert_eq!(second, 0, "a save of unchanged bodies encodes none of them again");
        assert_eq!((manifest_again, payload_again), (manifest.clone(), payload.clone()), "and writes the same bytes");

        // One body recoloured: only it is encoded again.
        let recoloured = saved_model(vec![a.clone(), b.clone().with_color(Some([0.2, 0.4, 0.6]))]);
        let (third, _, payload_recoloured) = encoded(&recoloured)?;
        assert_eq!(third, 1);
        assert_ne!(payload_recoloured, payload);

        // The cache keeps the last save only: `b` as it was is encoded again, and the bytes are
        // those of a save that kept nothing.
        let (fourth, manifest_back, payload_back) = encoded(&model)?;
        assert_eq!(fourth, 1);
        assert_eq!((manifest_back, payload_back), (manifest, payload));
        Ok(())
    }

    #[test]
    fn native_cache_prededup_encodes_unique_bodies_once_and_preserves_metadata() -> Result<()> {
        use cad_values::Vec3;
        use solidcraft_kernel::{DisplayShare, FacePaint, Paint};

        let base = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0))?;
        let share = DisplayShare::new(base.clone());
        let shared_placed = base.clone().with_display_share(&share, solidcraft_doc::IDENTITY);
        let colored = base.clone().with_color(Some([0.2, 0.4, 0.6]));
        let painted = base.clone().with_paint(Some(Paint {
            opacity: 0.5,
            faces: vec![FacePaint { face: 0, color: [1.0, 0.0, 0.0], opacity: 0.8, name: None }],
            name: None,
            layer: None,
        }));
        // Clearing face paint keeps inherited `regularization_protected = true`, so this body
        // shares `base`'s record and has `color == None, paint == None` yet encodes differently.
        let protected = painted.clone().with_paint(None);

        let model =
            saved_model(vec![base.clone(), base.clone(), base.clone(), base.clone(), base.clone(), shared_placed, colored, painted, protected]);

        let before = native_cache::ENCODED_UNIQUE.with(std::cell::Cell::get);
        let (manifest_bytes, payload_bytes) = native_cache::encode_model(&model, b"{}", usize::MAX)?;
        let encoded_unique = native_cache::ENCODED_UNIQUE.with(std::cell::Cell::get) - before;
        assert_eq!(encoded_unique, 4, "9 bodies + 1 share with 4 distinct encodings must encode only 4 times");

        let manifest: Value = serde_json::from_slice(&manifest_bytes).map_err(invalid)?;
        assert_eq!(manifest["slices"].as_array().map(Vec::len), Some(4));
        let body_entries = manifest["bodies"].as_array().ok_or_else(|| invalid("bodies"))?;
        assert_eq!(body_entries.len(), 9);
        for entry in &body_entries[..6] {
            assert_eq!(entry[0], json!(0), "identical body copies must map to slice 0");
        }
        assert_eq!(manifest["shares"], json!([0]), "display share of base must reuse slice 0");
        assert_ne!(body_entries[6][0], json!(0), "colored body must keep its own slice");
        assert_ne!(body_entries[7][0], json!(0), "painted body must keep its own slice");
        assert_ne!(body_entries[8][0], json!(0), "boundary-protected body must not collapse into base's slice");
        assert!(!payload_bytes.is_empty());

        let doc = document();
        let bytes = write_design_container_with_cache(&doc, DesignCompression::Fast, None, Some(&model))?;
        let round_tripped = DesignContainerReader::new(Cursor::new(&bytes))?.geometry().ok_or_else(|| invalid("missing cache"))?;
        assert_eq!(round_tripped.bodies.len(), 9);
        assert_eq!(round_tripped.bodies[0].color(), None);
        assert!(round_tripped.bodies[5].display_share().is_some());
        assert_eq!(round_tripped.bodies[6].color(), Some([0.2, 0.4, 0.6]));
        assert_eq!(round_tripped.bodies[7].paint().map(|p| p.faces.len()), Some(1));
        assert_eq!(round_tripped.bodies[8].paint(), None);
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn opening_adopts_the_model_with_a_large_point_clouds_properties() {
        use cad_values::Vec3;
        use solidcraft_doc::point_cloud::{ColorBy, Colors, Column, Complex, Floats, On, PointCloud, Points};

        let mut doc = Document::new("With a scan");
        doc.add_feature(FeatureKind::MeshImport { file: "reference.obj".into(), meshes: vec![mesh()] }, None).unwrap();
        // Three f32 columns of 1.1 million points were over 16 MiB of base64 in the metadata; their
        // numbers are a binary part of their own now, beside the points, and the metadata small.
        let count = 1_100_000;
        let values = Floats(vec![1.0; count].into());
        let id = doc.new_object_id().unwrap();
        doc.point_clouds.push(PointCloud {
            id,
            name: "Scan".into(),
            file: "scan.ply".into(),
            origin: Vec3::ZERO,
            points: Points::new(vec![0.0; 3 * count].into()),
            colors: Colors::default(),
            source_points: count as u64,
            units: "mm".into(),
            up: Default::default(),
            transform: solidcraft_doc::IDENTITY,
            point_size: 2.0,
            color_by: ColorBy::File,
            color: None,
            height_range: None,
            visible: true,
            complex: Complex {
                columns: ["nx", "ny", "nz"]
                    .into_iter()
                    .map(|name| Column { name: name.into(), on: On::Point, integer: false, values: values.clone() })
                    .collect(),
                ..Complex::default()
            },
            color_property: None,
            filters: Vec::new(),
            source: String::new(),
            max_points: None,
        });
        let mut evaluated = solidcraft_doc::Model::new();
        evaluated.evaluate(&doc);
        let saved = evaluated.saved(&doc).expect("the evaluated model can be kept");
        let bytes = write_design_container_with_cache(&doc, DesignCompression::Fast, None, Some(&saved)).unwrap();
        {
            let mut reader = DesignContainerReader::new(Cursor::new(&bytes)).unwrap();
            assert!(reader.has_model_cache(), "the cache was written");
            assert!(reader.reader.document(max_design()).unwrap().len() < 64 << 10, "no numbers in the metadata");
        }

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scan.sc");
        std::fs::write(&path, bytes).unwrap();
        let (opened, cached) = read_design_file(path.to_str().unwrap(), None::<fn(DesignPreview)>).unwrap();
        assert!(opened.point_clouds == doc.point_clouds, "the cloud and its properties round trip");
        let adopted = solidcraft_doc::Model::adopt(&opened, &cached.expect("normal Open reads the saved model")).unwrap();
        assert_eq!(adopted.last_recomputed, 0);
        assert_eq!(adopted.state().bodies[0].body.triangle_mesh(), evaluated.state().bodies[0].body.triangle_mesh());
    }

    /// A saved model of four features (5, 50, 20 and 1 ms) whose states each hold the eight
    /// bodies all of them share and eight of their own (a body each feature replaces). No
    /// document evaluated it.
    fn timeline_model() -> solidcraft_doc::SavedModel {
        let bodies: Vec<_> = (0..40)
            .map(|i| solidcraft_kernel::box_solid(cad_values::Vec3::ZERO, cad_values::Vec3::new(10. + f64::from(i), 20., 30.)).unwrap())
            .collect();
        let records: Vec<Value> = (0..40)
            .map(|i| json!({"name": format!("Body{i}"), "feature": 1 + i / 8, "component": 0, "key": "0000000000000001", "names": 0, "body": i}))
            .collect();
        // As runs of consecutive bodies, which the first state's two groups make one of.
        let states: Vec<Value> = (0..4)
            .map(|i| {
                let bodies = if i == 0 { json!([[0, 16]]) } else { json!([[0, 8], [8 * (i + 1), 8]]) };
                json!({
                    "bodies": bodies, "sketches": [], "body_counter": 7, "construct": [], "threads": [],
                    "sketch_key_set": 0, "blend_edges": {}, "fitted": {}, "tapered": {}, "named_faces": [],
                })
            })
            .collect();
        let features: Vec<Value> = [5., 50., 20., 1.]
            .iter()
            .enumerate()
            .map(|(i, ms)| json!({"id": i + 1, "fingerprint": "0000000000000000", "ms": ms, "skipped": false, "state": i}))
            .collect();
        solidcraft_doc::SavedModel {
            records: json!({
                "features": features, "states": states, "model_bodies": records, "names": [{"faces": [], "info": []}], "sketches": [],
                "threads": [], "validation": "each_feature", "rounds": [], "sketch_key_sets": [{"set": [], "drop": []}],
                "named_faces": [],
            }),
            bodies,
        }
    }

    /// Which features keep their state in `model`.
    fn kept_states(model: &Value) -> Vec<bool> {
        model["features"].as_array().unwrap().iter().map(|f| f.get("state").is_some()).collect()
    }

    /// Every body a megabyte, so the records (a few kilobytes) fit in the room left over.
    const BODY: usize = 1 << 20;

    /// A thinned model keeps the final state, then the slowest features' states while the bodies
    /// they add fit, each body counted once however many states hold it (#3220).
    #[test]
    fn a_thinned_model_keeps_the_final_state_then_the_slowest_that_fit() {
        let model = timeline_model();
        let pieces: Vec<Vec<(usize, usize)>> = (0..40).map(|i| vec![(i, BODY)]).collect();
        let thinned = |bodies: usize| {
            let budget = bodies * BODY + BODY / 2;
            model.thinned(&pieces, budget).map(|(m, kept, counted)| (kept_states(&m.records), kept, m, counted <= budget)).unwrap()
        };
        let (states, kept, all, within) = thinned(40);
        assert_eq!((states, kept.len(), within), (vec![true; 4], 40, true));
        assert_eq!(all.records, model.records);
        assert_eq!(thinned(16).2.records["validation"], "each_feature", "the check mode it was evaluated under");
        // The final state and the slowest other (50 ms): the shared bodies count once, else
        // these two states would need 32 bodies' room.
        for bodies in [24, 31] {
            let (states, kept, two, _) = thinned(bodies);
            assert_eq!(states, vec![false, true, false, true], "room for {bodies} bodies");
            assert_eq!(kept, (0..8).chain(16..24).chain(32..40).collect::<Vec<_>>());
            assert_eq!(two.records["model_bodies"].as_array().unwrap().len(), 24);
            let last = two.final_state().unwrap();
            assert_eq!(
                last.bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(),
                (0..8).chain(32..40).map(|i| format!("Body{i}")).collect::<Vec<_>>()
            );
            assert_eq!(last.body_counter, 7);
        }
        assert_eq!(thinned(32).0, vec![false, true, true, true]);
        // The final state only: within the budget, then kept over it (nothing smaller is left).
        for (bodies, within) in [(16, true), (23, true), (15, false)] {
            let (states, kept, one, fits) = thinned(bodies);
            assert_eq!((states, fits), (vec![false, false, false, true], within), "room for {bodies} bodies");
            assert_eq!(kept, (0..8).chain(32..40).collect::<Vec<_>>());
            assert_eq!(
                one.records["states"],
                json!([{
                    "bodies": [[0, 16]], "sketches": [], "body_counter": 7, "construct": [], "threads": [],
                    "sketch_key_set": 0, "blend_edges": {}, "fitted": {}, "tapered": {}, "named_faces": [],
                }])
            );
        }
    }

    /// How long the bodies of a cache are unpacked, or its payload where that is longer: what the
    /// budgets count, as opening the design takes that much.
    fn bodies_len(manifest: &[u8], payload: &[u8]) -> usize {
        let unpacked = serde_json::from_slice::<Value>(manifest).unwrap()["unpacked"].as_u64().unwrap() as usize;
        unpacked.max(payload.len())
    }

    /// A model cache too big for the file keeps fewer states rather than none (#3220): the final
    /// state and as many of the slowest others as fit, then the final state only, and nothing
    /// only when not even that fits.
    #[test]
    fn a_model_cache_too_big_for_the_file_keeps_fewer_states() {
        let model = timeline_model();
        let document = b"{}";
        let states = |space| {
            let (manifest, payload) = native_cache::encode_model(&model, document, space).ok()?;
            assert!(manifest.len() + bodies_len(&manifest, &payload) <= space);
            Some(kept_states(&serde_json::from_slice::<Value>(&manifest).unwrap()["model"]))
        };
        // The cache of the states room for so many bodies picks, at its own size.
        let pieces: Vec<Vec<(usize, usize)>> = (0..40).map(|i| vec![(i, BODY)]).collect();
        let cache = |bodies: usize| {
            let (thin, _, _) = model.thinned(&pieces, bodies * BODY + BODY / 2).unwrap();
            let (manifest, payload) = native_cache::encode_model(&thin, document, usize::MAX).unwrap();
            (manifest.len(), bodies_len(&manifest, &payload))
        };
        let encoded = |i: usize| solidcraft_kernel::encode_native_body(&model.bodies[i]).unwrap().len();
        // What a state's own bodies add: more than the records of the caches below, so the sizes
        // below pick one set of states each.
        let own = (8..40).step_by(8).map(|s| (s..s + 8).map(encoded).sum::<usize>()).min().unwrap();
        let (all, two, one) = (cache(40), cache(24), cache(16));
        assert!(own > two.0, "a state's bodies ({own} bytes) outweigh the records ({} bytes)", two.0);
        assert_eq!(states(all.0 + all.1), Some(vec![true; 4]));
        assert_eq!(states(all.0 + all.1 - 1), Some(vec![false, true, true, true]), "the fastest left out first");
        assert_eq!(states(two.0 + two.1), Some(vec![false, true, false, true]));
        assert_eq!(states(one.0 + one.1), Some(vec![false, false, false, true]));
        assert_eq!(states(one.0 + one.1 - 1), None);
    }

    /// A model whose bodies alone are over the design file limit keeps as many states as fit it, found at
    /// the first try and with nothing packed only to learn its size (#41291). It counted the room for
    /// the records too, was refused, and went on with half: 144 MB of the 256 allowed.
    #[test]
    fn a_model_whose_bodies_pass_the_design_limit_fills_it() {
        let model = timeline_model();
        let document = b"{}";
        let pieces: Vec<Vec<(usize, usize)>> = (0..40).map(|i| vec![(i, BODY)]).collect();
        // What the bodies take of the states room for so many picks.
        let bodies = |count: usize| {
            let (thin, _, _) = model.thinned(&pieces, count * BODY + BODY / 2).unwrap();
            let (manifest, payload) = native_cache::encode_model(&thin, document, usize::MAX).unwrap();
            bodies_len(&manifest, &payload)
        };
        let (all, three, two) = (bodies(40), bodies(32), bodies(24));
        // The last: a file with about as much room as the limit, as one without other large parts has.
        for (limit, file_space, states) in [
            (all, usize::MAX, [true; 4]),
            (all - 1, usize::MAX, [false, true, true, true]),
            (three, usize::MAX, [false, true, true, true]),
            (three - 1, usize::MAX, [false, true, false, true]),
            (two - 1, usize::MAX, [false, false, false, true]),
            (all - 1, all, [false, true, true, true]),
        ] {
            crate::limits::test_cap::set(Some(limit));
            native_cache::tries::take();
            let cache = native_cache::encode_model_with_budget(&model, document, file_space, usize::MAX);
            let tries = native_cache::tries::take();
            crate::limits::test_cap::set(None);
            let (manifest, payload) = cache.unwrap();
            let bodies = bodies_len(&manifest, &payload);
            assert!(bodies <= limit && manifest.len() + payload.len() <= file_space, "{bodies} bytes, limit {limit}");
            assert_eq!(kept_states(&serde_json::from_slice::<Value>(&manifest).unwrap()["model"]), states, "limit {limit} of {all}");
            assert_eq!(tries, (1, 0), "made once, nothing packed to measure it: limit {limit} of {all}");
        }
    }

    /// A cache that leaves states out keeps its features' times, so a design opened from it and
    /// saved again keeps the same states: the slowest features', which opening would take longest
    /// to evaluate again. With zeros there too, the features taken from the file had no time, the
    /// ones evaluated while opening outranked them, and every other save dropped the slowest
    /// feature's state. A cache of every state keeps no times (#33202).
    #[test]
    fn a_thinned_cache_keeps_the_same_states_when_saved_again_after_opening() {
        let document = b"{}";
        let costs = [5., 50., 20., 1.];
        // Room for the final state and one other, as in the test above.
        let pieces: Vec<Vec<(usize, usize)>> = (0..40).map(|i| vec![(i, BODY)]).collect();
        let (two, _, _) = timeline_model().thinned(&pieces, 24 * BODY + BODY / 2).unwrap();
        let (manifest, payload) = native_cache::encode_model(&two, document, usize::MAX).unwrap();
        let space = manifest.len() + bodies_len(&manifest, &payload);
        let mut model = timeline_model();
        for save in 0..4 {
            let (manifest, _) = native_cache::encode_model(&model, document, space).unwrap();
            let written = serde_json::from_slice::<Value>(&manifest).unwrap()["model"].clone();
            let kept = kept_states(&written);
            assert_eq!(kept, vec![false, true, false, true], "save {save}: the final state and the slowest other");
            assert_eq!((&written["features"][1]["ms"], &written["features"][3]["ms"]), (&json!(50.0), &json!(1.0)), "save {save}: with their times");
            // Opened from that file: a feature whose state it kept has the file's time, and the
            // others are evaluated while opening, which times them.
            model = timeline_model();
            for (i, feature) in model.records["features"].as_array_mut().unwrap().iter_mut().enumerate() {
                feature["ms"] = if kept[i] { written["features"][i]["ms"].clone() } else { json!(costs[i]) };
            }
        }
        let (manifest, _) = native_cache::encode_model(&timeline_model(), document, usize::MAX).unwrap();
        let whole = serde_json::from_slice::<Value>(&manifest).unwrap()["model"].clone();
        assert_eq!(kept_states(&whole), vec![true; 4]);
        assert!(whole["features"].as_array().unwrap().iter().all(|feature| feature["ms"] == 0.0), "a cache of every state keeps no times");
    }

    /// A design opened from a file that keeps no times and then grown past the budget: a state
    /// whose time is not known counts as slower than one timed at 20 ms and faster than one timed
    /// at 500 ms, and its feature is still written without a time (#33202). Counted as zero, the
    /// states taken from the file, the slow ones too, were the first left out.
    #[test]
    fn a_thinned_model_does_not_take_a_state_without_a_time_for_the_fastest() {
        let pieces: Vec<Vec<(usize, usize)>> = (0..40).map(|i| vec![(i, BODY)]).collect();
        // Room for the final state and one other.
        let kept = |times: [f64; 4]| {
            let mut model = timeline_model();
            for (feature, ms) in model.records["features"].as_array_mut().unwrap().iter_mut().zip(times) {
                feature["ms"] = json!(ms);
            }
            let (thin, _, _) = model.thinned(&pieces, 24 * BODY + BODY / 2).unwrap();
            assert_eq!(thin.records["features"][1]["ms"], 0.0, "no time is made up for it");
            kept_states(&thin.records)
        };
        assert_eq!(kept([5., 0., 20., 1.]), vec![false, true, false, true]);
        assert_eq!(kept([5., 0., 500., 1.]), vec![false, false, true, true]);
    }

    /// A model whose bodies are all one part stores it once: its records, not its bodies, fill the
    /// room. When those of every state do not fit, the final state is still kept if it fits.
    #[test]
    fn a_model_cache_of_records_too_big_for_the_file_keeps_the_final_state() {
        let mut model = timeline_model();
        let part = model.bodies[0].clone();
        model.bodies.iter_mut().for_each(|b| *b = part.clone());
        let document = b"{}";
        let size = |m: &solidcraft_doc::SavedModel| {
            let (manifest, payload) = native_cache::encode_model(m, document, usize::MAX).unwrap();
            (
                manifest.len() + bodies_len(&manifest, &payload),
                serde_json::from_slice::<Value>(&manifest).unwrap()["slices"].as_array().unwrap().len(),
            )
        };
        let pieces: Vec<Vec<(usize, usize)>> = (0..40).map(|i| vec![(i, BODY)]).collect();
        let (last, _, _) = model.thinned(&pieces, 16 * BODY + BODY / 2).unwrap();
        let ((all, slices), (one, _)) = (size(&model), size(&last));
        assert_eq!(slices, 1, "the part stored once");
        // Room for the final state's cache and a little more, not for the records of all.
        let space = one + 256;
        assert!(all > space);
        let (manifest, _) = native_cache::encode_model(&model, document, space).unwrap();
        assert_eq!(kept_states(&serde_json::from_slice::<Value>(&manifest).unwrap()["model"]), vec![false, false, false, true]);
    }

    /// #18815: the design file budget is checked against the Deflate-compressed cache size, while
    /// still enforcing the reader's unpacked expanded-package budget so opening never fails with
    /// `expanded package too large`.
    #[test]
    fn model_cache_budget_uses_compressed_size_while_enforcing_expanded_limit() {
        // Part 1: multi-state B-rep cache whose uncompressed size exceeds `file_space`, while its
        // Deflate-compressed size fits cleanly within `file_space` and unpacked fits `expanded_space`.
        let model = timeline_model();
        let doc_bytes = b"{}";
        let (full_manifest, full_payload) = native_cache::encode_model(&model, doc_bytes, usize::MAX).unwrap();
        let raw = full_manifest.len() + bodies_len(&full_manifest, &full_payload);
        let [manifest_entry, payload_entry] = native_cache::ENTRIES;
        let compressed =
            native_cache::deflated_len(&full_manifest, manifest_entry).unwrap() + native_cache::deflated_len(&full_payload, payload_entry).unwrap();
        assert!(compressed * 2 < raw, "B-rep cache compresses significantly: {compressed} vs {raw}");

        let file_space = compressed + (raw - compressed) / 2;
        assert!(compressed < file_space && file_space < raw);
        let (kept_manifest, kept_payload) = native_cache::encode_model_with_budget(&model, doc_bytes, file_space, raw).unwrap();
        assert_eq!(kept_manifest.len() + bodies_len(&kept_manifest, &kept_payload), raw, "all states fit once compressed");
        assert_eq!(kept_states(&serde_json::from_slice::<Value>(&kept_manifest).unwrap()["model"]), vec![true; 4]);

        // When even the compressed final state exceeds `file_space`, it is dropped with a clear refusal.
        take_last_cache_refusal();
        assert!(native_cache::encode_model_with_budget(&model, doc_bytes, 1, raw).is_err());
        let refusal = take_last_cache_refusal().expect("compressed-size refusal recorded");
        assert!(refusal.contains("compressed"), "{refusal}");

        // When the unpacked size exceeds `expanded_space`, the reader's unpacked limit still wins.
        let pieces: Vec<Vec<(usize, usize)>> = (0..40).map(|i| vec![(i, BODY)]).collect();
        let (last_only, _, _) = model.thinned(&pieces, 16 * BODY + BODY / 2).unwrap();
        let (one_manifest, one_payload) = native_cache::encode_model(&last_only, doc_bytes, usize::MAX).unwrap();
        let one_raw = one_manifest.len() + bodies_len(&one_manifest, &one_payload);
        take_last_cache_refusal();
        assert!(native_cache::encode_model_with_budget(&model, doc_bytes, raw, one_raw - 1).is_err());
        let refusal = take_last_cache_refusal().expect("unpacked-size refusal recorded");
        assert!(refusal.contains("unpacked"), "{refusal}");

        // Part 2: end-to-end `write_container` keeps a compressible cache whose raw bytes exceed
        // the remaining file budget (`file_space`), and `read_design_with_model` reads it back.
        let doc = document();
        let mut compressible = native_geometry();
        compressible.records["model_bodies"][0]["name"] = json!("x".repeat(2 << 20));
        // `file_space` deducts ~1 MiB + directory overhead (~66 KiB), leaving ~384 KiB of compressed
        // budget for a 1.5 MiB container budget — far below the ~2 MiB raw cache, well above its
        // ~10 KiB compressed size.
        let budget = 1_500_000;
        let bytes = write_container(&doc, DesignCompression::Fast, None, Some(&compressible), None, budget, ContainerContents::Design, None).unwrap();
        assert!(bytes.len() <= budget, "written container ({} bytes) fits within budget ({budget})", bytes.len());
        assert!(DesignContainerReader::new(Cursor::new(&bytes)).unwrap().has_model_cache());
        let (opened, cached) = read_design_with_model(&bytes).unwrap();
        assert_eq!(opened.to_json(), doc.to_json());
        assert!(cached.is_some(), "reader accepts the compressed cache cleanly");

        // Truly over budget even compressed: omitted with a clear refusal reason.
        take_last_cache_refusal();
        let dropped =
            write_container(&doc, DesignCompression::Fast, None, Some(&compressible), None, 70_000, ContainerContents::Design, None).unwrap();
        assert!(!DesignContainerReader::new(Cursor::new(&dropped)).unwrap().has_model_cache());
        assert!(take_last_cache_refusal().is_some());
    }

    /// The converted STEP imports a design's open keeps ([`ImportCache::step_store`]) are found
    /// only under their own key, read back as written, count against the cache's budget with the
    /// opened files, and go with the cache when it is cleared; a damaged entry is a miss.
    #[test]
    fn kept_step_imports_are_found_only_under_their_key_and_cleared_with_the_cache() {
        let dir = std::env::temp_dir().join(format!("solidcraft-step-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut cache = ImportCache::new(dir.clone());
        let store = cache.step_store().expect("a build that trusts its caches keeps imports");
        assert_eq!(Some(store.identity().to_owned()), native_cache::import_store_identity(), "keyed as the model cache is, but the document");
        let key = "a".repeat(64);
        let bytes: Vec<u8> = (0..100_000u32).flat_map(|n| (n % 251).to_le_bytes()).collect();
        assert!(store.read(&key).is_none());
        store.write(&key, &bytes);
        assert_eq!(store.read(&key), Some(bytes.clone()));
        assert!(store.read(&"b".repeat(64)).is_none(), "another key is another import");
        assert!(store.read("../escape").is_none(), "only this cache's own names");
        let path = dir.join(format!("{key}.step-import"));
        assert!(std::fs::metadata(&path).unwrap().len() < bytes.len() as u64, "kept compressed");
        // Damaged on disk: a miss, never an error.
        let mut damaged = std::fs::read(&path).unwrap();
        damaged.truncate(damaged.len() / 2);
        std::fs::write(&path, &damaged).unwrap();
        assert_ne!(store.read(&key), Some(bytes.clone()));
        // The budget is the cache's: a kept import that does not fit is not kept.
        cache.budget = 64;
        let small = cache.step_store().unwrap();
        small.write(&"c".repeat(64), &bytes);
        assert!(small.read(&"c".repeat(64)).is_none());
        store.write(&key, &bytes);
        let cache = ImportCache::new(dir.clone());
        assert_eq!(cache.clear().unwrap(), 1, "cleared with the opened files");
        assert!(store.read(&key).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_cache_preserves_body_mass_properties_and_bounds_and_rejects_corrupt_measures() {
        let dir = std::env::temp_dir().join(format!("solidcraft-import-measures-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = ImportCache::new(dir.clone());
        let body = native_geometry().bodies.remove(0);
        let text = solidcraft_kernel::step_export_bodies(
            &[solidcraft_kernel::ExportBody { body: &body, name: "Box".into(), color: None }],
            &solidcraft_kernel::StepHeader::default(),
        )
        .unwrap();
        let mut doc = Document::new("Box");
        doc.add_feature(crate::step_import_feature(text.as_bytes(), "box.step").unwrap().kind, None).unwrap();
        let mut model = solidcraft_doc::Model::new();
        model.evaluate(&doc);
        let mut saved = model.saved(&doc).unwrap();
        // Reset `saved.bodies[0]` to a fresh unmeasured decode so `write_after` must warm it itself.
        let raw_native = solidcraft_kernel::encode_native_body(&saved.bodies[0]).unwrap();
        saved.bodies[0] = solidcraft_kernel::decode_native_body(&raw_native).unwrap();
        let uncached_copy = solidcraft_kernel::decode_native_body(&raw_native).unwrap();
        let want_mass = solidcraft_kernel::measure_mass(&uncached_copy).unwrap();
        let want_bounds = uncached_copy.exact_bounds().unwrap();
        assert!(!saved.bodies[0].has_cached_mass(), "body starts unmeasured before write_after");
        assert!(!saved.bodies[0].has_cached_exact_bounds(), "body starts without exact bounds before write_after");
        let key = ImportCache::key(text.as_bytes(), "box.step", &json!({}));
        let reply = json!({"content_sha256": digest(text.as_bytes())});
        cache.write_after(key.clone(), doc, saved, reply.clone(), |_| true);
        let (_, loaded, loaded_reply) = cache.read(&key).expect("cached import must load");
        assert_eq!(loaded_reply, reply);
        assert!(!loaded.bodies.is_empty());
        for b in &loaded.bodies {
            assert!(b.has_cached_mass(), "cached import body must restore mass properties");
            assert!(b.has_cached_exact_bounds(), "cached import body must restore exact bounds");
        }
        let got_mass = solidcraft_kernel::measure_mass(&loaded.bodies[0]).unwrap();
        let got_bounds = loaded.bodies[0].exact_bounds().unwrap();
        assert_eq!(got_mass.volume.to_bits(), want_mass.volume.to_bits());
        assert_eq!(got_mass.area.to_bits(), want_mass.area.to_bits());
        assert_eq!(
            (got_mass.centroid.x.to_bits(), got_mass.centroid.y.to_bits(), got_mass.centroid.z.to_bits()),
            (want_mass.centroid.x.to_bits(), want_mass.centroid.y.to_bits(), want_mass.centroid.z.to_bits())
        );
        assert_eq!(
            (got_bounds.min.x.to_bits(), got_bounds.min.y.to_bits(), got_bounds.min.z.to_bits()),
            (want_bounds.min.x.to_bits(), want_bounds.min.y.to_bits(), want_bounds.min.z.to_bits())
        );
        assert_eq!(
            (got_bounds.max.x.to_bits(), got_bounds.max.y.to_bits(), got_bounds.max.z.to_bits()),
            (want_bounds.max.x.to_bits(), want_bounds.max.y.to_bits(), want_bounds.max.z.to_bits())
        );

        // Tampering with `measures` in cache/import.json causes a clean cache miss.
        let path = dir.join(format!("{key}.sc"));
        let raw = std::fs::read(&path).unwrap();
        let mut archive = zip::ZipArchive::new(Cursor::new(&raw)).unwrap();
        let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..archive.len() {
            let mut part = archive.by_index(i).unwrap();
            let name = part.name().unwrap().into_owned();
            let mut data = Vec::new();
            part.read_to_end(&mut data).unwrap();
            if name == "cache/import.json" {
                let mut binding: Value = serde_json::from_slice(&data).unwrap();
                binding["measures"][0]["mass_bits"] = json!([f64::INFINITY.to_bits(), 0u64, 0u64, 0u64, 0u64]);
                data = serde_json::to_vec(&binding).unwrap();
            }
            out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            out.write_all(&data).unwrap();
        }
        std::fs::write(&path, out.finish().unwrap().into_inner()).unwrap();
        assert!(cache.read(&key).is_none(), "corrupt measures in cache/import.json must be a miss");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_cache_uses_native_trust_checks_and_evicts_oldest_first() {
        let dir = std::env::temp_dir().join(format!("solidcraft-import-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut cache = ImportCache::new(dir.clone());
        let body = native_geometry().bodies.remove(0);
        let text = solidcraft_kernel::step_export_bodies(
            &[solidcraft_kernel::ExportBody { body: &body, name: "Box".into(), color: None }],
            &solidcraft_kernel::StepHeader::default(),
        )
        .unwrap();
        let mut doc = Document::new("Box");
        doc.add_feature(crate::step_import_feature(text.as_bytes(), "box.step").unwrap().kind, None).unwrap();
        let mut model = solidcraft_doc::Model::new();
        model.evaluate(&doc);
        let saved = model.saved(&doc).unwrap();
        let key = ImportCache::key(text.as_bytes(), "box.step", &json!({}));
        let reply = json!({"content_sha256": digest(text.as_bytes())});
        cache.write(&key, &doc, &saved, &reply).unwrap();
        let path = dir.join(format!("{key}.sc"));
        let original_bytes = std::fs::read(&path).unwrap();
        let (back, saved, out) = cache.read(&key).unwrap();
        assert_eq!(out, reply);
        assert_eq!(back.to_json(), doc.to_json());
        assert_eq!(solidcraft_doc::Model::adopt(&back, &saved).unwrap().last_recomputed, 0);
        let original = parts(&original_bytes);
        for field in ["format", "producer", "evaluation", "document", "payload"] {
            let mut entries = original.clone();
            let mut manifest: Value = serde_json::from_slice(&entries["cache/model.json"]).unwrap();
            manifest[field] = json!("different");
            entries.insert("cache/model.json".into(), serde_json::to_vec(&manifest).unwrap());
            std::fs::write(&path, package(&entries)).unwrap();
            assert!(cache.read(&key).is_none(), "{field} mismatch must miss");
        }
        for field in ["key", "reply"] {
            let mut entries = original.clone();
            let mut binding: Value = serde_json::from_slice(&entries["cache/import.json"]).unwrap();
            binding[field] = Value::Null;
            entries.insert("cache/import.json".into(), serde_json::to_vec(&binding).unwrap());
            std::fs::write(&path, package(&entries)).unwrap();
            assert!(cache.read(&key).is_none(), "damaged {field} must miss");
        }
        let mut entries = original;
        entries.get_mut("cache/bodies.bin").unwrap()[0] ^= 1;
        std::fs::write(&path, package(&entries)).unwrap();
        assert!(cache.read(&key).is_none());
        std::fs::write(&path, &original_bytes).unwrap();
        assert!(cache.read(&key).is_some());
        let unrelated = dir.join("my-design.sc");
        std::fs::write(&unrelated, b"leave me").unwrap();

        cache.budget = original_bytes.len() as u64 * 2 + 64;
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(std::time::UNIX_EPOCH))
            .unwrap();
        let second = "b".repeat(64);
        cache.write(&second, &doc, &saved, &reply).unwrap();
        assert!(path.exists());
        let third = "c".repeat(64);
        cache.write(&third, &doc, &saved, &reply).unwrap();
        assert!(cache.read(&key).is_none(), "oldest entry evicted without touching recent ones");
        assert!(cache.read(&second).is_some() && cache.read(&third).is_some());
        let size: u64 = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().metadata().unwrap().len()).sum();
        assert!(size <= cache.budget);
        assert_eq!(cache.clear().unwrap(), 2);
        assert_eq!(cache.clear().unwrap(), 0);
        assert_eq!(std::fs::read(unrelated).unwrap(), b"leave me", "clear only removes managed cache entries");
        #[cfg(unix)]
        {
            let outside = dir.join("outside");
            std::fs::create_dir(&outside).unwrap();
            let target = outside.join("valuable.sc");
            std::fs::write(&target, b"keep this design").unwrap();
            std::os::unix::fs::symlink(&target, &path).unwrap();
            assert!(cache.read(&key).is_none());
            assert!(cache.write(&key, &doc, &saved, &reply).is_err());
            assert_eq!(std::fs::read(&target).unwrap(), b"keep this design");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// #35637: entries written by earlier SolidCraft versions are dropped once they have gone
    /// unused for the other-build grace period (7 days), while fresh entries of another version
    /// used side by side stay intact and `read()` refreshes an entry's modified time.
    #[test]
    fn import_cache_drops_earlier_build_entries_before_budget_is_full() {
        let dir = std::env::temp_dir().join(format!("solidcraft-import-stale-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = ImportCache::new(dir.clone());
        let body = native_geometry().bodies.remove(0);
        let text = solidcraft_kernel::step_export_bodies(
            &[solidcraft_kernel::ExportBody { body: &body, name: "Box".into(), color: None }],
            &solidcraft_kernel::StepHeader::default(),
        )
        .unwrap();
        let mut doc = Document::new("Box");
        doc.add_feature(crate::step_import_feature(text.as_bytes(), "box.step").unwrap().kind, None).unwrap();
        let mut model = solidcraft_doc::Model::new();
        model.evaluate(&doc);
        let saved = model.saved(&doc).unwrap();
        let reply = json!({"content_sha256": digest(text.as_bytes())});
        let old_time = std::time::SystemTime::now() - std::time::Duration::from_secs(8 * 24 * 60 * 60);
        let age_entry = |p: &std::path::Path| {
            std::fs::File::options().write(true).open(p).unwrap().set_modified(old_time).unwrap();
        };

        // Write a real entry, then rewrite its manifest to look like an earlier SolidCraft version
        // (0.66.0, different commit & evaluation source, no `identity` in cache/import.json).
        let old_legacy_key = "1".repeat(64);
        cache.write(&old_legacy_key, &doc, &saved, &reply).unwrap();
        let old_legacy_path = dir.join(format!("{old_legacy_key}.sc"));
        let make_stale_entry = |src: &std::path::Path, dst: &std::path::Path, version: &str, keep_binding_id: bool| {
            let mut entries = parts(&std::fs::read(src).unwrap());
            let mut manifest: Value = serde_json::from_slice(&entries["cache/model.json"]).unwrap();
            manifest["app"] = json!(version);
            manifest["build"] = json!("0000000000000000000000000000000000000000/x86_64-linux");
            manifest["evaluation"] = json!(format!("{}/x86_64-linux", "0".repeat(64)));
            entries.insert("cache/model.json".into(), serde_json::to_vec(&manifest).unwrap());
            let mut binding: Value = serde_json::from_slice(&entries["cache/import.json"]).unwrap();
            if let Some(obj) = binding.as_object_mut() {
                if keep_binding_id {
                    obj.insert("identity".into(), json!(["solidcraft-model-cache/10", "solidcraft-truck-adapter/4", version, "old/x86_64-linux"]));
                    obj.insert("evaluation".into(), json!(format!("{}/x86_64-linux", "0".repeat(64))));
                } else {
                    obj.remove("identity");
                    obj.remove("evaluation");
                }
            }
            entries.insert("cache/import.json".into(), serde_json::to_vec(&binding).unwrap());
            std::fs::write(dst, package(&entries)).unwrap();
        };
        make_stale_entry(&old_legacy_path, &old_legacy_path, "0.66.0", false);
        age_entry(&old_legacy_path);

        // Also place an aged tagged earlier-version entry (with `"identity"` in `cache/import.json`).
        let old_tagged_key = "2".repeat(64);
        let old_tagged_path = dir.join(format!("{old_tagged_key}.sc"));
        make_stale_entry(&old_legacy_path, &old_tagged_path, "0.67.0", true);
        age_entry(&old_tagged_path);

        // Also place an aged legacy unframed `.step-import` (as 0.55–0.71 wrote) and an aged
        // framed `.step-import` from another build alongside a current one.
        let old_legacy_step_path = dir.join(format!("{}.step-import", "7".repeat(64)));
        std::fs::write(&old_legacy_step_path, b"raw-legacy-deflate-bytes").unwrap();
        age_entry(&old_legacy_step_path);
        let old_framed_step_path = dir.join(format!("{}.step-import", "8".repeat(64)));
        let write_other_framed_step = |dst: &std::path::Path| {
            let old_id = b"[\"solidcraft-model-cache/10\",\"solidcraft-truck-adapter/4\",\"solidcore\",\"0000/x86_64-linux\"]";
            let mut framed = Vec::new();
            framed.extend_from_slice(b"SCIMP01\0");
            framed.extend_from_slice(&(old_id.len() as u32).to_le_bytes());
            framed.extend_from_slice(old_id);
            framed.extend_from_slice(b"payload");
            std::fs::write(dst, framed).unwrap();
        };
        write_other_framed_step(&old_framed_step_path);
        age_entry(&old_framed_step_path);

        // Place fresh entries from another build used side by side (both `.sc` and `.step-import`):
        // these must NOT be dropped while still within the 7-day grace period.
        let fresh_other_sc_path = dir.join(format!("{}.sc", "a".repeat(64)));
        make_stale_entry(&old_legacy_path, &fresh_other_sc_path, "0.71.0", true);
        let fresh_other_step_path = dir.join(format!("{}.step-import", "b".repeat(64)));
        write_other_framed_step(&fresh_other_step_path);
        let fresh_unframed_step_path = dir.join(format!("{}.step-import", "c".repeat(64)));
        std::fs::write(&fresh_unframed_step_path, b"fresh-0.71-deflate-bytes").unwrap();

        // Keep an unrelated file and a current-build `.step-import` entry alongside the cache.
        let unrelated = dir.join("my-design.sc");
        std::fs::write(&unrelated, b"leave me").unwrap();
        let store = cache.step_store().expect("test build trusts step import store");
        let stored_key = "3".repeat(64);
        store.write(&stored_key, b"converted-step-bytes");

        // Write two current-build entries with plenty of budget left (default 512 MiB).
        let current_key = ImportCache::key(text.as_bytes(), "box.step", &json!({}));
        let second_current_key = "4".repeat(64);
        cache.write(&current_key, &doc, &saved, &reply).unwrap();
        cache.write(&second_current_key, &doc, &saved, &reply).unwrap();

        assert!(!old_legacy_path.exists(), "aged legacy earlier-version .sc entry must be dropped when a new entry is written");
        assert!(!old_tagged_path.exists(), "aged tagged earlier-version .sc entry must be dropped when a new entry is written");
        assert!(!old_legacy_step_path.exists(), "aged legacy unframed .step-import entry must be dropped when a new entry is written");
        assert!(!old_framed_step_path.exists(), "aged earlier-build framed .step-import entry must be dropped when a new entry is written");
        assert!(fresh_other_sc_path.exists(), "fresh other-build .sc entry must stay while within grace period");
        assert!(fresh_other_step_path.exists(), "fresh other-build framed .step-import entry must stay while within grace period");
        assert!(fresh_unframed_step_path.exists(), "fresh other-build unframed .step-import entry must stay while within grace period");
        assert!(cache.read(&current_key).is_some(), "first current-build entry must remain readable");
        assert!(cache.read(&second_current_key).is_some(), "second current-build entry must remain readable");
        assert_eq!(store.read(&stored_key).as_deref(), Some(b"converted-step-bytes".as_slice()), "current-build stored step import stays intact");
        assert_eq!(std::fs::read(&unrelated).unwrap(), b"leave me", "unrelated files must stay untouched");

        // An aged current-build `.sc` entry stays intact on `prune_stale()`, and `read()` refreshes
        // its modified time so another build sharing the folder sees it as recently used.
        let current_path = dir.join(format!("{current_key}.sc"));
        age_entry(&current_path);
        assert_eq!(cache.prune_stale().unwrap(), 0, "fresh other-build and aged current-build entries stay on prune_stale");
        assert!(current_path.exists(), "aged current-build .sc entry must stay");
        assert!(cache.read(&current_key).is_some(), "aged current-build .sc entry remains readable");
        let refreshed = std::fs::metadata(&current_path).unwrap().modified().unwrap();
        assert!(
            std::time::SystemTime::now().duration_since(refreshed).unwrap_or_default() < std::time::Duration::from_secs(60),
            "read() must refresh modified time on .sc cache hit"
        );

        // `prune_stale()` drops aged other-build `.sc` and `.step-import` entries at startup
        // without needing a new write, while keeping fresh other-build entries intact.
        let startup_stale_sc = dir.join(format!("{}.sc", "5".repeat(64)));
        make_stale_entry(&current_path, &startup_stale_sc, "0.55.0", false);
        age_entry(&startup_stale_sc);
        let startup_stale_step = dir.join(format!("{}.step-import", "9".repeat(64)));
        std::fs::write(&startup_stale_step, b"legacy-step-import").unwrap();
        age_entry(&startup_stale_step);
        assert!(startup_stale_sc.exists() && startup_stale_step.exists());
        assert_eq!(cache.prune_stale().unwrap(), 2, "prune_stale drops both aged dead entries");
        assert!(!startup_stale_sc.exists() && !startup_stale_step.exists());
        assert!(
            fresh_other_sc_path.exists() && fresh_other_step_path.exists() && fresh_unframed_step_path.exists(),
            "fresh other-build entries stay after prune_stale"
        );
        assert!(cache.read(&current_key).is_some());
        assert!(cache.read(&second_current_key).is_some());
        assert_eq!(store.read(&stored_key).as_deref(), Some(b"converted-step-bytes".as_slice()));
        assert_eq!(cache.prune_stale().unwrap(), 0, "second prune_stale is a no-op");

        // A `keep_other_builds()` sub-cache (like `opened-designs`) keeps older-build entries even
        // past the grace period so `read_design` can still adopt them across updates.
        let cross = cache.within("opened-designs").keep_other_builds();
        let cross_key = ImportCache::design_key(&doc.to_json(), "/designs/box.sc");
        cross.write(&cross_key, &doc, &saved, &json!({})).unwrap();
        let cross_path = dir.join("opened-designs").join(format!("{cross_key}.sc"));
        make_stale_entry(&cross_path, &cross_path, "0.66.0", false);
        age_entry(&cross_path);
        assert_eq!(cross.prune_stale().unwrap(), 0, "keep_other_builds must not prune older-build entries");
        let cross_other_key = "6".repeat(64);
        cross.write(&cross_other_key, &doc, &saved, &json!({})).unwrap();
        assert!(cross_path.exists(), "keep_other_builds must retain older-build entry across writes");
        let (_, is_current) = cross.read_design(&cross_key).expect("older-build opened-design entry remains readable");
        assert!(!is_current, "older-build opened-design entry is reported as stale");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #17697 review: a pending import-cache write stays visible to every reader until it is
    /// done, so a second reader that comes while the first waits waits too and reads the entry.
    #[test]
    fn every_reader_waits_for_a_pending_import_cache_write() {
        let dir = std::env::temp_dir().join(format!("solidcraft-import-pending-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = ImportCache::new(dir.clone());
        let body = native_geometry().bodies.remove(0);
        let text = solidcraft_kernel::step_export_bodies(
            &[solidcraft_kernel::ExportBody { body: &body, name: "Box".into(), color: None }],
            &solidcraft_kernel::StepHeader::default(),
        )
        .unwrap();
        let mut doc = Document::new("Box");
        doc.add_feature(crate::step_import_feature(text.as_bytes(), "box.step").unwrap().kind, None).unwrap();
        let mut model = solidcraft_doc::Model::new();
        model.evaluate(&doc);
        let saved = model.saved(&doc).unwrap();
        let key = ImportCache::key(text.as_bytes(), "box.step", &json!({}));
        let reply = json!({"content_sha256": digest(text.as_bytes())});
        let path = dir.join(format!("{key}.sc"));
        let (release, held) = std::sync::mpsc::channel::<()>();
        cache.write_after(key.clone(), doc, saved, reply.clone(), move |_| {
            let _ = held.recv();
            true
        });
        let waiting = |n: usize| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while ImportCache::waiting_for(&path) < n {
                assert!(std::time::Instant::now() < deadline, "{n} readers never waited for the pending write");
                std::thread::yield_now();
            }
        };
        let read = || {
            let (cache, key) = (cache.clone(), key.clone());
            std::thread::spawn(move || cache.read(&key).map(|(_, _, reply)| reply))
        };
        let first = read();
        waiting(1);
        let second = read();
        waiting(2);
        release.send(()).unwrap();
        assert_eq!(first.join().unwrap(), Some(reply.clone()));
        assert_eq!(second.join().unwrap(), Some(reply));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A 10 x 20 x 5 box and `sketches` sketches of a `2 * teeth`-sided comb outline that no
    /// feature uses: a design whose document is large beside the model it keeps.
    fn sketched_box(sketches: usize, teeth: usize) -> Document {
        let mut doc = Document::new("Sketched box");
        doc.add_feature(
            FeatureKind::Box {
                corner: solidcraft_doc::point_expr(cad_values::Vec3::ZERO),
                length: "10".into(),
                width: "20".into(),
                height: "5".into(),
                operation: solidcraft_doc::Operation::NewBody,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
        for _ in 0..sketches {
            let mut sketch = solidcraft_sketch::Sketch::new();
            let bottom = (0..teeth).map(|i| Vec2::new(i as f64, 0.0));
            let top = (0..teeth).map(|i| Vec2::new((teeth - 1 - i) as f64, if i % 2 == 0 { 10.0 } else { 11.0 }));
            let points: Vec<usize> = bottom.chain(top).map(|p| sketch.add_point(p, None).unwrap()).collect();
            for (i, &p) in points.iter().enumerate() {
                sketch.add_line_pts(p, points[(i + 1) % points.len()], None).unwrap();
            }
            doc.add_feature(FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
        }
        doc
    }

    /// `doc` evaluated, its model kept in `cache` as an open keeps it ([`ImportCache::design_key`]),
    /// and the key and file of the entry.
    fn keep_design(cache: &ImportCache, dir: &std::path::Path, doc: &Document) -> (String, std::path::PathBuf) {
        let mut model = solidcraft_doc::Model::new();
        model.evaluate(doc);
        let saved = model.saved(doc).unwrap();
        let key = ImportCache::design_key(&doc.to_json(), "/designs/sketched-box.sc");
        cache.write(&key, doc, &saved, &json!({})).unwrap();
        let path = dir.join(format!("{key}.sc"));
        (key, path)
    }

    /// The model an open kept for a design is read back with its document validated once, where
    /// the document is read: reading the model first parsed and validated it a second time. It is
    /// the model the entry holds, and an entry whose document is broken is still a miss.
    #[test]
    fn a_kept_design_model_validates_its_document_once() {
        let validated = || native_cache::VALIDATED.with(std::cell::Cell::get);
        let dir = std::env::temp_dir().join(format!("solidcraft-kept-design-once-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = ImportCache::new(dir.clone());
        let doc = sketched_box(2, 8);
        let (key, path) = keep_design(&cache, &dir, &doc);
        let entry = std::fs::read(&path).unwrap();
        let before = validated();
        let (model, current) = cache.read_design(&key).expect("the kept model reads back");
        assert_eq!(validated(), before, "read_document validates the document; the model leaves it to it");
        assert!(current);
        let (alone, standing) = DesignContainerReader::new(Cursor::new(&entry)).unwrap().geometry_any_build().unwrap();
        assert_eq!(standing, CacheStanding::Current);
        assert_eq!(model.records, alone.records);
        assert_eq!(model.bodies.len(), alone.bodies.len());
        assert_eq!(solidcraft_doc::Model::adopt(&doc, &model).unwrap().last_recomputed, 0);

        // A broken document whose cache is signed for it: a miss, as when the model checked it.
        let mut entries = parts(&entry);
        let mut manifest: Value = serde_json::from_slice(&entries["cache/model.json"]).unwrap();
        let mut metadata: Value = serde_json::from_slice(&entries["document.json"]).unwrap();
        metadata["features"] = json!(5);
        let broken = serde_json::to_vec(&metadata).unwrap();
        manifest["document"] = json!(digest(&broken));
        entries.insert("cache/model.json".into(), serde_json::to_vec(&manifest).unwrap());
        entries.insert("document.json".into(), broken);
        std::fs::write(&path, package(&entries)).unwrap();
        assert!(cache.read_design(&key).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The model kept for a design whose document is past 16 MiB (what a standalone preview reads
    /// of a document) is read back: its entry is written under the design file limit, and refusing
    /// it on every read had each open rebuild the design and write its model again.
    #[test]
    fn a_kept_design_model_reads_back_with_a_document_past_16_mib() {
        let dir = std::env::temp_dir().join(format!("solidcraft-kept-design-large-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = ImportCache::new(dir.clone());
        let mut doc = sketched_box(0, 0);
        // The names of deleted features are kept as they are: they make the document large
        // without a model to match.
        for _ in 0..18 {
            let id = doc.allocate_id().unwrap();
            doc.deleted_feature_names.insert(id, "x".repeat(1 << 20));
        }
        let (key, path) = keep_design(&cache, &dir, &doc);
        let document = parts(&std::fs::read(&path).unwrap())["document.json"].len();
        assert!(document > 16 << 20, "{document} bytes is not past 16 MiB");
        let (model, current) = cache.read_design(&key).expect("the kept model reads back");
        assert!(current);
        assert_eq!(solidcraft_doc::Model::adopt(&doc, &model).unwrap().last_recomputed, 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// What reading back the model kept for a sketched design costs: how often a read validates
    /// its document, and the fastest read.
    /// `cargo test -p solidcraft-io --lib -- design::tests::kept_design_read_cost --ignored --nocapture`
    #[test]
    #[ignore = "measurement"]
    fn kept_design_read_cost() {
        let validated = || native_cache::VALIDATED.with(std::cell::Cell::get);
        let root = std::env::var_os("CARGO_TARGET_DIR").map_or_else(std::env::temp_dir, |d| std::path::PathBuf::from(d).join("perf-tmp"));
        let dir = root.join(format!("solidcraft-kept-design-cost-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = ImportCache::new(dir.clone());
        let doc = sketched_box(100, 250);
        let (key, path) = keep_design(&cache, &dir, &doc);
        let document = parts(&std::fs::read(&path).unwrap())["document.json"].len();
        let reads = 5;
        let before = validated();
        let mut best = f64::MAX;
        for _ in 0..reads {
            let start = std::time::Instant::now();
            assert!(cache.read_design(&key).is_some(), "the kept model reads back");
            best = best.min(start.elapsed().as_secs_f64() * 1e3);
        }
        let per_read = (validated() - before) / reads;
        println!("KEPT_DESIGN_READ document_bytes={document} reads={reads} validated_per_read={per_read} best_ms={best:.1}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The bodies of a cache are packed since format /12 ([`repeats`]), /13 with an inclined wall: a
    /// file of /10 or /11, whose bodies are not, still opens from its cache. A number that says
    /// otherwise than the file, and a packed one whose length is wrong or past the limit, is a miss.
    #[test]
    fn a_model_cache_reads_with_its_bodies_packed_or_not() {
        let doc = document();
        let bytes = write_design_container_with_cache(&doc, DesignCompression::Fast, None, Some(&native_geometry())).unwrap();
        let original = parts(&bytes);
        let manifest: Value = serde_json::from_slice(&original["cache/model.json"]).unwrap();
        assert_eq!(manifest["format"], "solidcraft-model-cache/12");
        let faces = |bytes: &[u8]| read_design_geometry(bytes).map(|state| state.bodies[0].body.face_count());
        let expected = faces(&bytes);
        assert!(expected.is_some());
        let length = manifest["unpacked"].as_u64().unwrap() as usize;
        let bodies = repeats::unpack(&original["cache/bodies.bin"], length).unwrap();
        for (inclined, packed_name, plain_name) in [(false, 12, 10), (true, 13, 11)] {
            let mut packed = manifest.clone();
            if inclined {
                packed["model"]["rib_growth_records"] = json!(1);
            }
            let mut plain = packed.clone();
            plain["payload"] = json!(digest(&bodies));
            plain.as_object_mut().unwrap().remove("unpacked");
            for (manifest, payload, name) in [(packed, &original["cache/bodies.bin"], packed_name), (plain, &bodies, plain_name)] {
                for number in 10..=13 {
                    let mut manifest = manifest.clone();
                    manifest["format"] = json!(format!("solidcraft-model-cache/{number}"));
                    let mut entries = original.clone();
                    entries.insert("cache/model.json".into(), serde_json::to_vec(&manifest).unwrap());
                    entries.insert("cache/bodies.bin".into(), payload.clone());
                    assert_eq!(faces(&package(&entries)), expected.filter(|_| number == name), "/{number} for /{name}");
                }
            }
        }
        for wrong in [json!(length - 1), json!(length + 1), json!(max_design() + 1), json!(u64::MAX), json!(-1), json!("long")] {
            let mut damaged = manifest.clone();
            damaged["unpacked"] = wrong.clone();
            let mut entries = original.clone();
            entries.insert("cache/model.json".into(), serde_json::to_vec(&damaged).unwrap());
            let bytes = package(&entries);
            assert!(read_design_geometry(&bytes).is_none(), "{wrong}");
            assert_eq!(crate::read_design(&bytes).unwrap().to_json(), doc.to_json());
        }
    }

    /// The bodies of a cache count against the expanded budget of the whole file as large as they
    /// are unpacked, as the writer counts them: the ZIP directory only knows them packed.
    #[test]
    fn a_model_cache_counts_unpacked_against_the_whole_files_budget() {
        let doc = document();
        let bytes = write_design_container_with_cache(&doc, DesignCompression::Fast, None, Some(&native_geometry())).unwrap();
        let mut entries = parts(&bytes);
        let mut manifest: Value = serde_json::from_slice(&entries["cache/model.json"]).unwrap();
        let bodies = vec![7; 100_000];
        let packed = repeats::pack(&bodies);
        let more = (bodies.len() - packed.len()) as u64;
        assert!(more > 0);
        manifest["unpacked"] = json!(bodies.len());
        manifest["payload"] = json!(digest(&packed));
        entries.insert("cache/model.json".into(), serde_json::to_vec(&manifest).unwrap());
        entries.insert("cache/bodies.bin".into(), packed);
        let bytes = package(&entries);
        let mut reader = PackageReader::new(Cursor::new(&bytes)).unwrap();
        assert_eq!(reader.expanded, entries.values().map(|part| part.len() as u64).sum::<u64>());
        let (payload, unpacked) = (&manifest["payload"], &manifest["unpacked"]);
        reader.expanded = max_expanded() as u64 - more;
        assert_eq!(native_cache::read_bodies(&mut reader, payload, unpacked).unwrap(), bodies);
        reader.expanded += 1;
        assert!(native_cache::read_bodies(&mut reader, payload, unpacked).is_err());
        let mut writer = PackageWriter::new();
        let before = writer.expanded_space(1);
        writer.model_bodies("cache/bodies.bin", &entries["cache/bodies.bin"]).unwrap();
        assert_eq!(before - writer.expanded_space(1), bodies.len(), "a preview gets the room that is left");
    }

    #[test]
    fn native_cache_marks_inclined_walls_even_for_stale_recovery() {
        let doc = document();
        let mut model = native_geometry();
        for (inclined, expected) in [(false, "solidcraft-model-cache/12"), (true, "solidcraft-model-cache/13")] {
            if inclined {
                model.records["rib_growth_records"] = json!(1);
            }
            let bytes = write_design_container_with_cache(&doc, DesignCompression::Fast, None, Some(&model)).unwrap();
            let mut entries = parts(&bytes);
            let mut manifest: Value = serde_json::from_slice(&entries["cache/model.json"]).unwrap();
            assert_eq!(manifest["format"], expected);
            manifest["evaluation"] = json!("a-different-build");
            entries.insert("cache/model.json".into(), serde_json::to_vec(&manifest).unwrap());
            assert!(read_design_with_stale_model(&package(&entries)).is_some());
            if inclined {
                manifest["format"] = json!("solidcraft-model-cache/12");
                entries.insert("cache/model.json".into(), serde_json::to_vec(&manifest).unwrap());
                assert!(read_design_with_stale_model(&package(&entries)).is_none());
            }
        }
    }

    #[test]
    fn native_cache_mismatch_is_only_a_cache_miss() {
        let doc = document();
        let bytes = write_design_container_with_cache(&doc, DesignCompression::Fast, None, Some(&native_geometry())).unwrap();
        let original = parts(&bytes);
        for key in ["format", "producer", "evaluation", "kernel", "document", "payload"] {
            let mut entries = original.clone();
            let mut manifest: Value = serde_json::from_slice(&entries["cache/model.json"]).unwrap();
            manifest[key] = json!("unsupported-or-stale");
            entries.insert("cache/model.json".into(), serde_json::to_vec(&manifest).unwrap());
            let bytes = package(&entries);
            assert!(read_design_geometry(&bytes).is_none());
            assert!(read_design_preview(&bytes).is_none());
            assert_eq!(crate::read_design(&bytes).unwrap().to_json(), doc.to_json());
        }
        // A cache of the format before sketch-key sets (/4), before the tap markings were written
        // once (/8) or before the sheets made from surfaces were (/9) is a miss, and so are records
        // of those shapes (each state's keys or markings inline) under the current format: never
        // misread.
        let manifest: Value = serde_json::from_slice(&original["cache/model.json"]).unwrap();
        let mut older = manifest.clone();
        older["format"] = json!("solidcraft-model-cache/4");
        let mut before_markings = manifest.clone();
        before_markings["format"] = json!("solidcraft-model-cache/8");
        let mut before_surface_sheets = manifest.clone();
        before_surface_sheets["format"] = json!("solidcraft-model-cache/9");
        let mut markings_inline = manifest.clone();
        markings_inline["model"].as_object_mut().unwrap().remove("threads");
        let mut inline = manifest.clone();
        let model = inline["model"].as_object_mut().unwrap();
        model.remove("sketch_key_sets");
        let state = model["states"][0].as_object_mut().unwrap();
        state.remove("sketch_key_set");
        state.insert("sketch_keys".into(), json!([]));
        for manifest in [older, before_markings, before_surface_sheets, markings_inline, inline] {
            let mut entries = original.clone();
            entries.insert("cache/model.json".into(), serde_json::to_vec(&manifest).unwrap());
            let bytes = package(&entries);
            assert!(read_design_geometry(&bytes).is_none(), "{}", manifest["format"]);
            assert_eq!(crate::read_design(&bytes).unwrap().to_json(), doc.to_json());
        }
        let mut entries = original;
        entries.get_mut("cache/bodies.bin").unwrap()[0] ^= 1;
        let bytes = package(&entries);
        assert!(read_design_geometry(&bytes).is_none());
        assert_eq!(crate::read_design(&bytes).unwrap().to_json(), doc.to_json());
    }

    /// #7168: a design saved by another version of SolidCraft (another version number and commit)
    /// whose model was computed by the same evaluation source opens from its model cache, so an
    /// update that changed only the interface or the commands does not evaluate every design again.
    /// One computed by other evaluation source (a kernel or codec change) is evaluated again.
    #[test]
    fn a_cache_of_another_version_with_the_same_evaluation_source_is_read() {
        let doc = document();
        let geometry = native_geometry();
        let bytes = write_design_container_with_cache(&doc, DesignCompression::Fast, None, Some(&geometry)).unwrap();
        let written = |entries: &BTreeMap<String, Vec<u8>>| serde_json::from_slice::<Value>(&entries["cache/model.json"]).unwrap();
        let original = parts(&bytes);
        let evaluation = written(&original)["evaluation"].as_str().unwrap().to_string();
        assert!(evaluation.ends_with(&format!("/{}-{}", std::env::consts::ARCH, std::env::consts::OS)), "{evaluation}");
        let with = |changes: &[(&str, &str)]| {
            let mut entries = original.clone();
            let mut manifest = written(&entries);
            for (key, value) in changes {
                manifest[*key] = json!(value);
            }
            entries.insert("cache/model.json".into(), serde_json::to_vec(&manifest).unwrap());
            package(&entries)
        };
        let older = with(&[("app", "0.0.1"), ("build", "0123456789abcdef0123456789abcdef01234567/other-platform")]);
        let state = read_design_geometry(&older).expect("another version's cache of the same evaluation source");
        assert_eq!(state.bodies[0].body.face_count(), geometry.bodies[0].face_count());
        assert_eq!(crate::read_design(&older).unwrap().to_json(), doc.to_json());
        // The same version with other evaluation source, or on another platform, evaluates again.
        let other_source = format!("{}/{}", "0".repeat(64), evaluation.rsplit('/').next().unwrap());
        for changed in [other_source.as_str(), &format!("{}/other-platform", evaluation.rsplit_once('/').unwrap().0)] {
            let bytes = with(&[("evaluation", changed)]);
            assert!(read_design_geometry(&bytes).is_none(), "{changed}");
            assert_eq!(crate::read_design(&bytes).unwrap().to_json(), doc.to_json());
            // Opening reads it as stale: its bodies may be shown while the design is evaluated,
            // never taken as the model.
            let mut reader = DesignContainerReader::new(Cursor::new(&bytes)).unwrap();
            let (stale, standing) = reader.cache_before_document().expect("a stale cache is read for showing");
            assert_eq!(standing, CacheStanding::Stale, "{changed}");
            assert_eq!(stale.bodies[0].face_count(), geometry.bodies[0].face_count());
            // CLI --in accepts only current geometry. It should read just as much as the
            // manifest check, even though this file has a usable display model.
            let count = std::rc::Rc::new(std::cell::Cell::new(0));
            let open = || DesignContainerReader::new(CountingReader { source: Cursor::new(bytes.clone()), count: count.clone() }).unwrap();
            assert!(matches!(open().cache_or_stale_manifest(), Some(Err(_))));
            let manifest_reads = count.replace(0);
            let mut reader = open();
            assert!(reader.geometry_before_document().is_none());
            assert_eq!(count.get(), manifest_reads, "{changed}");
            assert_eq!(reader.read_document().unwrap().to_json(), doc.to_json());
        }
        assert_eq!(DesignContainerReader::new(Cursor::new(&bytes)).unwrap().cache_before_document().map(|(_, s)| s), Some(CacheStanding::Current));
        // Another format, producer, kernel or document is not shown either.
        for (key, value) in [("format", "solidcraft-model-cache/9"), ("producer", "other"), ("kernel", "smlib"), ("document", "0")] {
            let bytes = with(&[("evaluation", other_source.as_str()), (key, value)]);
            assert!(DesignContainerReader::new(Cursor::new(&bytes)).unwrap().cache_before_document().is_none(), "{key}");
        }
        // An older build's cache (no evaluation source recorded) is evaluated again.
        let mut entries = original.clone();
        let mut manifest = written(&entries);
        manifest.as_object_mut().unwrap().remove("evaluation");
        entries.insert("cache/model.json".into(), serde_json::to_vec(&manifest).unwrap());
        assert!(read_design_geometry(&package(&entries)).is_none());
        // The kernel that computed it is recorded, and a model the C++ kernel computed (an earlier
        // build's) is evaluated again (a cache without one is a miss too).
        assert_eq!(written(&original)["kernel"], json!(solidcraft_kernel::active_backend()));
        let bytes = with(&[("kernel", "smlib")]);
        assert!(read_design_geometry(&bytes).is_none(), "the C++ kernel's cache");
        assert_eq!(crate::read_design(&bytes).unwrap().to_json(), doc.to_json());
        let mut entries = original.clone();
        let mut manifest = written(&entries);
        manifest.as_object_mut().unwrap().remove("kernel");
        entries.insert("cache/model.json".into(), serde_json::to_vec(&manifest).unwrap());
        assert!(read_design_geometry(&package(&entries)).is_none());
    }

    #[test]
    fn model_and_import_caches_distinguish_geometry_kernels() {
        let doc = document();
        let bytes = write_design_container_with_cache(&doc, DesignCompression::Fast, None, Some(&native_geometry())).unwrap();
        let mut entries = parts(&bytes);
        let mut manifest: Value = serde_json::from_slice(&entries["cache/model.json"]).unwrap();
        let active = solidcraft_kernel::active_backend();
        assert_eq!(manifest["kernel"], json!(active));
        assert!(read_design_geometry(&bytes).is_some());

        let legacy_identity = json!([manifest["format"], manifest["producer"], manifest["app"], manifest["build"]]);
        assert_eq!(native_cache::identity_for_kernel("solidcore"), legacy_identity);
        let mut occt_identity = legacy_identity;
        occt_identity.as_array_mut().unwrap().push(json!("occt"));
        assert_eq!(native_cache::identity_for_kernel("occt"), occt_identity);
        assert_eq!(native_cache::identity(), native_cache::identity_for_kernel(active));
        // A route that asks a registered kernel for an operation keeps caches of its own; the
        // all-solidcore route keeps today's identity.
        // A design that runs on a kernel of its own names that one in its saved model, which a
        // design on solidcore then does not take.
        #[derive(Debug)]
        struct Own;
        impl solidcraft_kernel::api::HeldKernel for Own {
            fn backend(&self) -> solidcraft_kernel::api::BackendId {
                solidcraft_kernel::api::BackendId("own")
            }
        }
        let own = solidcraft_kernel::held_kernel::WorkKernel::only(std::sync::Arc::new(Own));
        let on_own = Document { runs_on: solidcraft_doc::kernel_stamp::RunsOn::only(own), ..doc.clone() };
        let bytes = write_design_container_with_cache(&on_own, DesignCompression::Fast, None, Some(&native_geometry())).unwrap();
        let own_manifest: Value = serde_json::from_slice(&parts(&bytes)["cache/model.json"]).unwrap();
        assert_eq!(own_manifest["kernel"], json!(format!("{active} route:*=own alone")));
        assert!(read_design_geometry(&bytes).is_none(), "not solidcore's");
        assert!(on_own.runs_on.run(|| read_design_geometry(&bytes)).is_some(), "its own");
        let routed = native_cache::identity_for_route("solidcore", Some("route:fillet=probe".to_owned()));
        assert_ne!(routed, native_cache::identity_for_kernel("solidcore"));
        assert_eq!(routed.as_array().and_then(|a| a.last()), Some(&json!("route:fillet=probe")));

        let other = if active == "solidcore" { "occt" } else { "solidcore" };
        manifest["kernel"] = json!(other);
        for evaluation in [manifest["evaluation"].clone(), json!("other-evaluation")] {
            manifest["evaluation"] = evaluation;
            entries.insert("cache/model.json".into(), serde_json::to_vec(&manifest).unwrap());
            let bytes = package(&entries);
            assert!(read_design_geometry(&bytes).is_none());
            assert!(
                DesignContainerReader::new(Cursor::new(&bytes)).unwrap().cache_before_document().is_none(),
                "another backend must not even appear as stale geometry"
            );
            assert_eq!(crate::read_design(&bytes).unwrap().to_json(), doc.to_json());
        }
    }

    #[test]
    fn metadata_snapshot_survives_in_place_changes_after_preview() {
        use std::{cell::RefCell, rc::Rc};
        struct Shared {
            bytes: Rc<RefCell<Vec<u8>>>,
            position: u64,
        }
        impl Read for Shared {
            fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                let bytes = self.bytes.borrow();
                let mut cursor = Cursor::new(bytes.as_slice());
                cursor.set_position(self.position);
                let n = cursor.read(out)?;
                self.position = cursor.position();
                Ok(n)
            }
        }
        impl Seek for Shared {
            fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
                let bytes = self.bytes.borrow();
                let mut cursor = Cursor::new(bytes.as_slice());
                cursor.set_position(self.position);
                self.position = cursor.seek(pos)?;
                Ok(self.position)
            }
        }
        let doc = document();
        let preview = DesignPreview { meshes: vec![mesh()], ..Default::default() };
        let bytes = write_design_container_with_preview(&doc, DesignCompression::Fast, Some(&preview)).unwrap();
        let offset = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap().by_name("document.json").unwrap().data_start().unwrap() as usize;
        let bytes = Rc::new(RefCell::new(bytes));
        let mut reader = DesignContainerReader::new(Shared { bytes: bytes.clone(), position: 0 }).unwrap();
        assert!(reader.preview().is_some());
        bytes.borrow_mut()[offset] ^= 0xff;
        assert_eq!(reader.read_document().unwrap().to_json(), doc.to_json());
        assert!(crate::read_design(&bytes.borrow()).is_err());
    }

    #[test]
    fn native_cache_prefixes_and_mutations_never_panic() {
        let bytes = write_design_container_with_cache(&document(), DesignCompression::Fast, None, Some(&native_geometry())).unwrap();
        for n in (0..bytes.len()).step_by((bytes.len() / 128).max(1)) {
            assert!(
                std::panic::catch_unwind(|| {
                    let _ = read_design_preview(&bytes[..n]);
                    let _ = read_design_geometry(&bytes[..n]);
                })
                .is_ok()
            );
            let mut changed = bytes.clone();
            changed[n] ^= 0xff;
            assert!(
                std::panic::catch_unwind(|| {
                    let _ = read_design_preview(&changed);
                    let _ = read_design_geometry(&changed);
                })
                .is_ok()
            );
        }
    }

    #[test]
    fn shaded_mesh_blob_and_json_roundtrip_keep_corner_seams() {
        let mut m = mesh();
        m.corner_normals = [1., 0., 1., 0., 1., 1., 0., 0., 1.].into();
        let bytes = encode_mesh(&m).unwrap();
        assert_eq!(bytes.get(..8), Some(SHADED_MESH_MAGIC.as_slice()));
        let mut restored = mesh();
        decode_mesh(&bytes, &mut restored).unwrap();
        assert_eq!(restored, m);
        let mut doc = Document::new("shaded source");
        doc.add_feature(FeatureKind::MeshImport { file: "smooth.obj".into(), meshes: vec![m.clone()] }, None).unwrap();
        for bytes in [crate::write_design(&doc).unwrap(), write_design_container(&doc).unwrap()] {
            let back = crate::read_design(&bytes).unwrap();
            assert_eq!(back, doc);
            let mut model = solidcraft_doc::Model::new();
            model.evaluate(&back);
            let mesh = model.state().bodies[0].mesh();
            assert!((mesh.normals[0].x - 2f64.sqrt().recip()).abs() < 1e-12);
            assert_ne!(mesh.normals[0], mesh.normals[1]);
        }
        restored.corner_normals = [0.; 9].into();
        assert!(encode_mesh(&restored).is_err());
        let legacy = encode_mesh(&mesh()).unwrap();
        decode_mesh(&legacy, &mut restored).unwrap();
        assert!(restored.corner_normals.is_empty());
        assert!(decode_mesh(&bytes[..bytes.len() - 1], &mut restored).is_err());
    }

    #[test]
    fn fan_diagonals_survive_a_design_save_and_open() {
        // The container keeps positions, triangles and shading normals in a blob of their own and
        // empties them in the mesh's metadata; the diagonals stay in the metadata, so a reopened
        // design marks the same sides the reader marked (#26924).
        let mut m = mesh();
        m.fan_diagonals = vec![0, 1, 1, 2].into();
        let mut doc = Document::new("marked mesh");
        doc.add_feature(FeatureKind::MeshImport { file: "marked.obj".into(), meshes: vec![m.clone()] }, None).unwrap();
        for bytes in [crate::write_design(&doc).unwrap(), write_design_container(&doc).unwrap()] {
            let back = crate::read_design(&bytes).unwrap();
            assert_eq!(back, doc);
        }
        // A diagonal past the mesh's vertices, or one corner short, is refused where the rest
        // of the mesh is checked.
        for bad in [vec![0, 99], vec![0], vec![0, 1, 2]] {
            let mut hostile = m.clone();
            hostile.fan_diagonals = bad.clone().into();
            let mut doc = Document::new("hostile diagonal");
            doc.add_feature(FeatureKind::MeshImport { file: "hostile.obj".into(), meshes: vec![hostile] }, None).unwrap();
            assert!(write_design_container(&doc).is_err(), "{bad:?}");
        }
    }

    fn mesh() -> MeshData {
        MeshData {
            name: "Precise mesh".into(),
            positions: vec![0.123456789012345, -0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0].into(),
            triangles: vec![0, 1, 2].into(),
            color: Some([0.25, 0.5, 0.75]),
            corner_normals: Default::default(),
            fan_diagonals: Default::default(),
        }
    }

    /// A design this build would not open again is refused by the writers a save uses, with the
    /// reason, instead of written to a file that cannot be reopened; a report still keeps it.
    #[test]
    fn a_design_that_would_not_reopen_is_not_written() {
        // The payloads (images among them) need a container; a plain design is also a .json one.
        let (mut payloads, mut plain) = (document(), Document::new("Plain"));
        assert!(write_design_container(&payloads).is_ok() && crate::write_design(&plain).is_ok());
        let far =
            solidcraft_doc::NamedView { name: "Far".into(), target: cad_values::Vec3::new(1e12, 0.0, 0.0), distance: 1.0, ..Default::default() };
        payloads.named_views.push(far.clone());
        plain.named_views.push(far);
        for error in [write_design_container(&payloads).unwrap_err(), crate::write_design(&plain).unwrap_err()] {
            assert!(error.to_string().contains("would not open again"), "{error}");
        }
        let kept = write_design_container_as_is(&payloads).unwrap();
        assert!(crate::read_design(&kept).is_err());
    }

    fn document() -> Document {
        let mut doc = Document::new("Payloads");
        for _ in 0..2 {
            doc.add_feature(
                FeatureKind::Import {
                    file: "example.step".into(),
                    step: "ISO-10303-21;\nEND-ISO-10303-21;".into(),
                    components: Vec::new(),
                    skip: Vec::new(),
                    records: None,
                    body_index: None,
                },
                None,
            )
            .unwrap();
        }
        let mut other = mesh();
        other.name = "Same triangles, separate appearance".into();
        other.color = None;
        doc.add_feature(FeatureKind::MeshImport { file: "example.obj".into(), meshes: vec![mesh(), other] }, None).unwrap();
        let id = doc.new_object_id().unwrap();
        doc.canvases.push(solidcraft_doc::canvas::Canvas {
            id,
            name: "Reference".into(),
            format: "png".into(),
            data: b"original image bytes".into(),
            pixels: [1, 1],
            orientation: 1,
            plane: solidcraft_doc::PlaneRef::Origin { name: "XY".into() },
            center: Vec2::new(0.0, 0.0),
            width: 10.0,
            height: None,
            angle: 0.0,
            opacity: 0.5,
            flip: false,
            visible: true,
            locked: false,
            component: 0,
            anchor: None,
        });
        doc
    }

    /// `doc` without its canvases, for the plain JSON design, which can't hold their images.
    fn without_images(doc: &Document) -> Document {
        let mut plain = doc.clone();
        plain.canvases.clear();
        plain
    }

    /// A Thicken whose thickness varies (#34045), 1 at x = 0 and 3 at x = 20, in a container: its
    /// file says what the varying thickness goes with, so one an older build then made 2 thick
    /// opens 2 everywhere with a warning, and one nothing changed opens as it was with nothing
    /// said. Compact or fast, and in a newer build's file, whose features are put together otherwise.
    #[test]
    fn a_containers_varying_thickness_is_dropped_once_an_older_build_changed_the_one() {
        use solidcraft_doc::FeatureKind;
        let mut doc = Document::new("Sheet");
        let sheet = doc.add_feature(serde_json::from_value(json!({"type": "patch"})).unwrap(), Some("Sheet")).unwrap();
        doc.feature_mut(sheet).unwrap().body_names = vec!["Sheet".into()];
        let slab = json!({
            "type": "thicken", "bodies": ["Sheet"], "thickness": "1", "operation": "new_body",
            "varying": {"at": [0, 0, 0], "then": [{"at": [20, 0, 0], "size": "3"}]}
        });
        doc.add_feature(serde_json::from_value(slab).unwrap(), Some("Slab")).unwrap();
        for (compression, newer) in [(DesignCompression::Compact, false), (DesignCompression::Fast, false), (DesignCompression::Fast, true)] {
            let changed = |bytes: &[u8], change: &dyn Fn(&mut Value)| {
                let mut entries = parts(bytes);
                let mut metadata: Value = serde_json::from_slice(&entries["document.json"]).unwrap();
                change(&mut metadata);
                entries.insert("document.json".into(), serde_json::to_vec(&metadata).unwrap());
                package(&entries)
            };
            let mut saved = write_design_container_with_compression(&doc, compression).unwrap();
            if newer {
                let format = solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT + 1);
                let opened = crate::read_design(&changed(&saved, &|file| file["format"] = json!(format))).unwrap();
                assert!(opened.newer_file.is_some());
                saved = write_design_container_with_compression(&opened, compression).unwrap();
            }
            let what = format!("{compression:?}, newer: {newer}");
            let file: Value = serde_json::from_slice(&parts(&saved)["document.json"]).unwrap();
            let inputs = json!({"units": "mm", "names": [doc.features[1].param_names[1]]});
            let note = json!({"distance": "1", "settings": {"bodies": [[sheet, 0]]}, "inputs": inputs});
            assert_eq!(file["features"][1]["distances_saved_with"], note, "{what}");
            for thickness in ["1", "2"] {
                let opened = crate::read_design(&changed(&saved, &|file| file["features"][1]["thickness"] = json!(thickness))).unwrap();
                let FeatureKind::Thicken { thickness: one, varying, .. } = &opened.features[1].kind else { panic!("{what}") };
                let said = opened.load_warnings.join(" ");
                let kept = thickness == "1";
                assert_eq!((one.to_string().as_str(), varying.is_some()), (thickness, kept), "{what}");
                assert_eq!(said.contains("Slab: changed in an older SolidCraft") && said.contains("(1 mm, 3 mm)"), !kept, "{what}: {said}");
            }
        }
    }

    /// A newer build's container: its feature this build can't read, that feature's blob, a part
    /// this build has never heard of and a payload in a newer encoding all open and save back.
    #[test]
    fn a_newer_builds_container_opens_and_saving_keeps_all_it_holds() {
        let doc = document();
        let mut entries = parts(&write_design_container(&doc).unwrap());
        let mut metadata: Value = serde_json::from_slice(&entries["document.json"]).unwrap();
        let newer = solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT + 1);
        metadata["format"] = json!(newer);
        let payload = b"a future payload".to_vec();
        let blob = format!("blobs/{}.lattice", digest(&payload));
        let future = json!({"id": 9000, "name": "Lattice1", "type": "gyroid_lattice", "lattice_blob": blob});
        metadata["features"].as_array_mut().unwrap().push(future.clone());
        metadata["future_section"] = json!({"keep": true});
        entries.insert("document.json".into(), serde_json::to_vec(&metadata).unwrap());
        entries.insert(blob.clone(), payload.clone());
        entries.insert("future/notes.bin".into(), b"more".to_vec());
        // This blob nothing names any more: it doesn't stay around.
        entries.insert(format!("blobs/{}.lattice", digest(b"orphan")), b"orphan".to_vec());

        let opened = crate::read_design(&package(&entries)).unwrap();
        assert_eq!(opened.features.len(), doc.features.len() + 1);
        assert!(opened.newer_file.as_ref().unwrap().not_understood.iter().any(|what| what.contains("Lattice1")));
        assert_eq!(opened.features[0], doc.features[0]);

        let resaved = parts(&write_design_container(&opened).unwrap());
        let again: Value = serde_json::from_slice(&resaved["document.json"]).unwrap();
        assert_eq!(again["format"], json!(newer));
        assert_eq!(again["features"].as_array().unwrap().last().unwrap(), &future);
        assert_eq!(again["future_section"], json!({"keep": true}));
        assert_eq!(resaved[&blob], payload);
        assert_eq!(resaved["future/notes.bin"], b"more");
        assert!(!resaved.contains_key(&format!("blobs/{}.lattice", digest(b"orphan"))));
        // And again: nothing is lost on the way round, the design's own blobs included.
        let twice = crate::read_design(&write_design_container(&opened).unwrap()).unwrap();
        assert_eq!(twice, opened);

        // A payload in an encoding this build doesn't have costs its feature, not the design.
        let mut entries = entries.clone();
        let mesh = metadata["features"].as_array().unwrap().iter().flat_map(|f| f["meshes"].as_array().into_iter().flatten()).next().unwrap();
        let mesh_blob = mesh["mesh_blob"].as_str().unwrap().to_string();
        let mut encoded = entries[&mesh_blob].clone();
        encoded[0] ^= 0xff;
        let renamed = format!("blobs/{}.mesh", digest(&encoded));
        entries.remove(&mesh_blob);
        entries.insert(renamed.clone(), encoded.clone());
        let text = String::from_utf8(entries["document.json"].clone()).unwrap().replace(&mesh_blob, &renamed);
        entries.insert("document.json".into(), text.into_bytes());
        let opened = crate::read_design(&package(&entries)).unwrap();
        let said = &opened.newer_file.as_ref().unwrap().not_understood;
        assert!(said.iter().any(|what| what.contains("unsupported mesh blob version")), "{said:?}");
        assert_eq!(parts(&write_design_container(&opened).unwrap())[&renamed], encoded);
    }

    /// A newer build's container keeps exactly the blobs that what this build can't read names,
    /// each as a whole string at any depth (not an object's key, not part of a longer text). What
    /// this build can't read here is a feature, fields it doesn't know, a section it leaves out
    /// whole and an element it leaves out of a list. Which blobs those name is found in one walk of
    /// what is kept, not one walk for each part. With these thousands of parts and an unread
    /// feature holding a long list, checking each part against all of it took seconds, and a
    /// crafted file of about 1 MB took minutes.
    #[test]
    fn a_newer_builds_container_keeps_exactly_the_blobs_its_unread_parts_name() {
        let mut entries = parts(&write_design_container(&document()).unwrap());
        let mut metadata: Value = serde_json::from_slice(&entries["document.json"]).unwrap();
        metadata["format"] = json!(solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT + 1));
        let blobs: Vec<String> = (0..9_000).map(|i| format!("blobs/{i}")).collect();
        let every = |step: usize| blobs.iter().step_by(step).cloned().collect::<Vec<_>>();
        // An unread feature names every third blob, deep in its record and after a long list.
        let future = json!({
            "id": 9000,
            "name": "Lattice1",
            "type": "gyroid_lattice",
            "cells": vec![0; 200_000],
            "layers": [{"parts": every(3)}],
            // Neither a key nor a longer text names a blob.
            "by_part": {"blobs/1": true},
            "note": "blobs/2 is not a name",
        });
        metadata["features"].as_array_mut().unwrap().push(future);
        // A field this build doesn't know names every fifth, and one it doesn't know at the top names
        // blobs/4. Typed reading drops both, so they are kept as fields.
        metadata["features"][0]["future_field"] = json!({"refs": every(5)});
        metadata["future_top_field"] = json!([[{"part": "blobs/4"}]]);
        // A point cloud this build can't read is left out of the list, and only it names blobs/7.
        metadata["point_clouds"] = json!([{"id": 9001, "name": "Scan", "points_blob": "blobs/7", "complex": {"columns": {"nz": "packed"}}}]);
        // A parameter this build can't read is left out of the list, and only it names blobs/8.
        metadata["params"].as_array_mut().unwrap().push(json!({"name": "Lookup", "expression": {"kind": "table", "rows": ["blobs/8"]}}));
        entries.insert("document.json".into(), serde_json::to_vec(&metadata).unwrap());
        for blob in &blobs {
            entries.insert(blob.clone(), Vec::new());
        }

        let opened = crate::read_design(&package(&entries)).unwrap();
        let file = opened.newer_file.as_ref().unwrap();
        let unread = &file.not_understood;
        assert!(unread.iter().any(|what| what.starts_with("point cloud `Scan`")), "{unread:?}");
        assert!(unread.iter().any(|what| what.starts_with("parameter `Lookup`")), "{unread:?}");
        let kept: BTreeSet<&str> = file.parts.iter().map(|(name, _)| name.as_str()).collect();
        let named: BTreeSet<&str> =
            blobs.iter().enumerate().filter(|(i, _)| i % 3 == 0 || i % 5 == 0 || [4, 7, 8].contains(i)).map(|(_, blob)| blob.as_str()).collect();
        assert_eq!(kept, named);
    }

    /// A newer build's import whose records this build cannot read costs that feature, which is
    /// kept as the file has it, not the whole design; so do records this build reads but with a
    /// field it does not have (at the top or within a body), which saving its reading would drop.
    /// Records this build wrote read whole.
    #[test]
    fn a_newer_builds_records_this_build_cannot_read_cost_only_their_import() {
        use cad_values::Vec3;
        let part = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 20., 30.)).unwrap();
        let brep = solidcraft_kernel::brep_record(&part).unwrap();
        let face_origin = (0..brep.faces.len() as u64).collect();
        let body = solidcraft_kernel::RecordBody {
            name: "Block".into(),
            path: Vec::new(),
            instance: None,
            color: None,
            paint: None,
            hidden: false,
            placement: None,
            brep: Some(brep),
            face_origin,
            sheet: false,
            copy_of: None,
            mesh: None,
            unchecked_faces: Vec::new(),
            own_form: None,
        };
        let records = Arc::new(solidcraft_kernel::ImportRecords::new(vec![body], Vec::new(), Vec::new(), String::new()));
        let mut doc = document();
        let kind = FeatureKind::Import {
            file: "block.FCStd".into(),
            step: "".into(),
            components: Vec::new(),
            skip: Vec::new(),
            records: Some(records.into()),
            body_index: None,
        };
        doc.add_feature(kind, Some("Imported block")).unwrap();
        let entries = parts(&write_design_container(&doc).unwrap());
        let mut metadata: Value = serde_json::from_slice(&entries["document.json"]).unwrap();
        metadata["format"] = json!(solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT + 1));
        let import = metadata["features"].as_array().unwrap().iter().find(|f| f.get("records_blob").is_some()).unwrap();
        let old = import["records_blob"].as_str().unwrap().to_string();
        let ours: Value = serde_json::from_slice(&entries[&old]).unwrap();
        assert!(records_read_whole(&entries[&old]).is_ok(), "this build's own records");
        // Read from their part, whose name in the feature is then nothing unknown.
        let mut unchanged = entries.clone();
        unchanged.insert("document.json".into(), serde_json::to_vec(&metadata).unwrap());
        let opened = crate::read_design(&package(&unchanged)).unwrap();
        assert!(opened.features.iter().any(|f| matches!(f.kind, FeatureKind::Import { records: Some(_), .. })));
        let said = &opened.newer_file.as_ref().unwrap().not_understood;
        assert!(!said.iter().any(|what| what.contains("records_blob")), "{said:?}");
        let mut top = ours.clone();
        top["future_metadata"] = json!({"keep": true});
        let mut within = ours.clone();
        within["bodies"][0]["future_field"] = json!(1);
        // The newer records: a shape this build's records do not have, and this build's with a
        // field more.
        for newer in [br#"{"bodies":{"a later shape":true}}"#.to_vec(), serde_json::to_vec(&top).unwrap(), serde_json::to_vec(&within).unwrap()] {
            let mut entries = entries.clone();
            let mut metadata = metadata.clone();
            let blob = format!("blobs/{}.records", digest(&newer));
            let import = metadata["features"].as_array_mut().unwrap().iter_mut().find(|f| f.get("records_blob").is_some()).unwrap();
            import["records_blob"] = json!(blob);
            entries.remove(&old);
            entries.insert(blob.clone(), newer.clone());
            entries.insert("document.json".into(), serde_json::to_vec(&metadata).unwrap());
            let opened = crate::read_design(&package(&entries)).unwrap();
            let said = &opened.newer_file.as_ref().unwrap().not_understood;
            assert!(said.iter().any(|what| what.contains("Imported block")), "{said:?}");
            assert_eq!(opened.features.len(), doc.features.len());
            assert_eq!(parts(&write_design_container(&opened).unwrap())[&blob], newer, "the records are kept as the file has them");
        }
        // The same records written inline, with no part of their own, are kept as the file has
        // them too.
        for newer in [top, within] {
            let mut entries = entries.clone();
            let mut metadata = metadata.clone();
            let import = metadata["features"].as_array_mut().unwrap().iter_mut().find(|f| f.get("records_blob").is_some()).unwrap();
            import.as_object_mut().unwrap().remove("records_blob");
            import["records"] = newer.clone();
            entries.remove(&old);
            entries.insert("document.json".into(), serde_json::to_vec(&metadata).unwrap());
            let opened = crate::read_design(&package(&entries)).unwrap();
            let said = &opened.newer_file.as_ref().unwrap().not_understood;
            assert!(said.iter().any(|what| what.contains("Imported block")), "{said:?}");
            let saved: Value = serde_json::from_slice(&parts(&write_design_container(&opened).unwrap())["document.json"]).unwrap();
            let import = saved["features"].as_array().unwrap().iter().find(|f| f.get("records").is_some_and(|r| !r.is_null())).unwrap();
            assert_eq!(import["records"], newer, "the inline records are kept as the file has them");
        }
    }

    /// Import records hold no more bodies than an import makes. A records part of millions of
    /// tiny bodies is small once compressed but took tens of gigabytes to read, before the
    /// import's own check of its bodies ran. One body past the bound is refused as the records
    /// are read, so the design is refused with the reason, as other damaged records are, and a
    /// newer build's design keeps that import as the file has it. Records at the bound read as
    /// they always did.
    #[test]
    fn import_records_of_more_bodies_than_an_import_makes_are_refused_as_they_are_read() {
        let max = solidcraft_kernel::IMPORT_MAX_BODIES;
        // The records of `count` tiny bodies and the parts of a design whose import keeps them,
        // with the name and text of its records part.
        let design = |count: usize, newer: bool| {
            let records = Arc::new(tiny_records(count, ""));
            let mut doc = Document::new("Records");
            doc.add_feature(records_import(&records), Some("Many bodies")).unwrap();
            // Written as it is: past the bound this design does not open again, so a save refuses it.
            let mut entries = parts(&write_design_container_as_is(&doc).unwrap());
            if newer {
                mark_newer(&mut entries);
            }
            let (name, text) = entries.iter().find(|(name, _)| name.ends_with(".records")).map(|(n, t)| (n.clone(), t.clone())).unwrap();
            assert!(text.starts_with(br#"{"bodies":[{"name":""},{"name":""},"#), "each body is a dozen bytes");
            (records, entries, name, text)
        };
        for newer in [false, true] {
            let (records, entries, _, text) = design(max, newer);
            assert!(records_read_whole(&text).is_ok());
            let opened = crate::read_design(&package(&entries)).unwrap();
            let Some(FeatureKind::Import { records: Some(read), .. }) = opened.features.first().map(|f| &f.kind) else { panic!("no records") };
            assert_eq!(**read, *records, "records at the bound read as written");

            let (_, entries, name, text) = design(max + 1, newer);
            let why = records_read_whole(&text).unwrap_err().to_string();
            assert!(why.contains(&format!("more than {max} bodies")), "{why}");
            if newer {
                let opened = crate::read_design(&package(&entries)).unwrap();
                assert!(matches!(opened.features[0].kind, FeatureKind::NewerFileFeature { .. }));
                let said = &opened.newer_file.as_ref().unwrap().not_understood;
                assert!(said.iter().any(|what| what.contains("Many bodies") && what.contains(&format!("more than {max} bodies"))), "{said:?}");
                assert_eq!(parts(&write_design_container(&opened).unwrap())[&name], text, "the records are kept as the file has them");
            } else {
                let why = crate::read_design(&package(&entries)).unwrap_err().to_string();
                assert!(why.contains(&format!("more than {max} bodies")), "{why}");
            }
        }
    }

    /// Import records of `count` bodies of a dozen bytes of text each, told apart by `system`.
    fn tiny_records(count: usize, system: &str) -> solidcraft_kernel::ImportRecords {
        let tiny = solidcraft_kernel::RecordBody {
            name: String::new(),
            path: Vec::new(),
            instance: None,
            color: None,
            paint: None,
            hidden: false,
            placement: None,
            brep: None,
            face_origin: Vec::new(),
            mesh: None,
            copy_of: None,
            sheet: false,
            unchecked_faces: Vec::new(),
            own_form: None,
        };
        solidcraft_kernel::ImportRecords::new(vec![tiny; count], Vec::new(), Vec::new(), system.into())
    }

    /// An import kept as these records.
    fn records_import(records: &Arc<solidcraft_kernel::ImportRecords>) -> FeatureKind {
        FeatureKind::Import {
            file: "many.FCStd".into(),
            step: "".into(),
            components: Vec::new(),
            skip: Vec::new(),
            records: Some(records.clone().into()),
            body_index: None,
        }
    }

    /// The parts of a design made a newer build's, by a container format this build does not know.
    fn mark_newer(entries: &mut BTreeMap<String, Vec<u8>>) {
        entries.insert("container.json".into(), br#"{"format":"solidcraft-container/2"}"#.to_vec());
    }

    /// The records of each import of a design, by feature.
    fn read_records(doc: &Document) -> Vec<Option<&Arc<solidcraft_kernel::ImportRecords>>> {
        doc.features
            .iter()
            .map(|f| if let FeatureKind::Import { records, .. } = &f.kind { records.as_ref().map(|r| r.as_arc()) } else { None })
            .collect()
    }

    #[test]
    fn imports_naming_one_step_part_share_its_text() {
        let mut doc = document();
        let mut other = doc.features[0].kind.clone();
        let FeatureKind::Import { step, .. } = &mut other else { panic!("expected an import") };
        *step = "ISO-10303-21;\n/* different */\nEND-ISO-10303-21;".into();
        doc.add_feature(other, None).unwrap();

        let bytes = write_design_container(&doc).unwrap();
        let mut entries = parts(&bytes);
        for newer in [false, true] {
            if newer {
                mark_newer(&mut entries);
            }
            let opened = crate::read_design(&package(&entries)).unwrap();
            assert_eq!(opened.newer_file.is_some(), newer);
            let steps: Vec<_> = opened
                .features
                .iter()
                .filter_map(|f| match &f.kind {
                    FeatureKind::Import { step, .. } => Some(step),
                    _ => None,
                })
                .collect();
            assert_eq!(steps.len(), 3);
            assert!(Arc::ptr_eq(steps[0], steps[1]));
            assert_ne!(steps[0], steps[2]);
            if !newer {
                assert_eq!(write_design_container(&opened).unwrap(), bytes);
            }
        }
    }

    #[test]
    fn imports_naming_one_step_part_still_count_each_reference() {
        let mut doc = Document::new("Repeated STEP");
        let mut import = document().features[0].kind.clone();
        let FeatureKind::Import { step, .. } = &mut import else { panic!("expected an import") };
        *step = padded_step(32 << 10, false).into();
        for _ in 0..4 {
            doc.add_feature(import.clone(), None).unwrap();
        }
        let fits = write_design_container(&doc).unwrap();
        doc.add_feature(import, None).unwrap();
        let over = write_design_container(&doc).unwrap();

        // The resolved budget is the sum of the STEP and design limits.
        crate::limits::test_cap::set(Some(64 << 10));
        let at_limit = crate::read_design(&fits);
        let above = crate::read_design(&over);
        crate::limits::test_cap::set(None);
        assert_eq!(at_limit.unwrap().features.len(), 4);
        assert!(above.unwrap_err().to_string().contains("resolved payloads too large"));
    }

    /// Imports with the same records name one records part, since parts are named by their
    /// content. Each import's records were read from it again and kept apart, so a small design
    /// of thousands of imports naming one part of 10,000 bodies filled tens of gigabytes. The part
    /// is now read once and every import that names it shares those records, counted once against
    /// what a design's records may hold. Here more imports than that allows in all name one part of
    /// the most bodies an import has, and the design reads, as this build's design and as a newer
    /// build's.
    #[test]
    fn imports_naming_one_records_part_share_one_reading_of_it() {
        let max = solidcraft_kernel::IMPORT_MAX_BODIES;
        let count = MAX_RECORD_BODIES / max + 1;
        let records = Arc::new(tiny_records(max, ""));
        let mut doc = Document::new("Records");
        for i in 0..count {
            doc.add_feature(records_import(&records), Some(format!("Import {i}").as_str())).unwrap();
        }
        let mut entries = parts(&write_design_container(&doc).unwrap());
        assert_eq!(entries.keys().filter(|name| name.ends_with(".records")).count(), 1, "one records part");
        for newer in [false, true] {
            if newer {
                mark_newer(&mut entries);
            }
            let opened = crate::read_design(&package(&entries)).unwrap();
            assert_eq!(opened.newer_file.is_some(), newer);
            let read = read_records(&opened).into_iter().map(Option::unwrap).collect::<Vec<_>>();
            assert_eq!(read.len(), count);
            assert_eq!(*read[0], records, "the records read as written");
            assert!(read.iter().all(|r| Arc::ptr_eq(r, read[0])), "every import shares one reading of the part");
        }
    }

    /// The records parts of one design hold at most so many bodies together. Thousands of
    /// different parts of 10,000 tiny bodies each, about a kilobyte each once compressed, filled
    /// tens of gigabytes. The part that takes a design past the bound is refused as it is read, so
    /// the design is refused with the reason, as for one part of too many bodies, and a newer
    /// build's design keeps that import as the file has it. A part named again is not counted
    /// again, and parts up to the bound read as they always did. A refused part is not counted
    /// either, so a later part of a newer build's design that fits in what the bound has left
    /// still reads. The bound is lowered here, so the test reads only a few thousand bodies.
    #[test]
    fn import_records_parts_of_more_bodies_than_a_design_holds_are_refused_as_they_are_read() {
        let (parts_count, bodies) = (20, 50);
        let records: Vec<_> = (0..parts_count).map(|i| Arc::new(tiny_records(bodies, &format!("part {i}")))).collect();
        // A different part, one body smaller than those. Once the last of those goes past the
        // bound, this one fits in what the bound has left only if the refused part is not counted.
        let after = Arc::new(tiny_records(bodies - 1, "after"));
        let mut doc = Document::new("Records");
        for (i, records) in records.iter().enumerate() {
            doc.add_feature(records_import(records), Some(format!("Import {i}").as_str())).unwrap();
        }
        // The first part again, after the one past the bound, and then the part after it.
        doc.add_feature(records_import(&records[0]), Some("First again")).unwrap();
        doc.add_feature(records_import(&after), Some("After")).unwrap();
        let written = parts(&write_design_container(&doc).unwrap());
        assert_eq!(written.keys().filter(|name| name.ends_with(".records")).count(), parts_count + 1, "a part for each import's records");
        let metadata: Value = serde_json::from_slice(&written["document.json"]).unwrap();
        let last = metadata["features"][parts_count - 1]["records_blob"].as_str().unwrap().to_string();
        let open = |entries: &BTreeMap<String, Vec<u8>>, limit: usize| {
            read_document_within(&mut PackageReader::new(Cursor::new(package(entries))).unwrap(), limit, BlobReadMode::Full)
        };
        for newer in [false, true] {
            let mut entries = written.clone();
            if newer {
                mark_newer(&mut entries);
            }
            // Every part within the bound, each read once, and the first one shared by its second
            // import.
            let opened = open(&entries, parts_count * bodies + after.bodies.len()).unwrap();
            let kept = read_records(&opened);
            let written_records: Vec<_> = records.iter().chain([&records[0], &after]).collect();
            assert_eq!(kept.len(), written_records.len());
            assert!(
                kept.iter().zip(&written_records).all(|(read, records)| read.is_some_and(|read| **read == ***records)),
                "the records read as written"
            );
            assert!(Arc::ptr_eq(kept[0].unwrap(), kept[parts_count].unwrap()), "the first part is read once");

            // A bound the last of the 20 parts goes past by one body, which leaves room for the
            // part after it only if that refused part is not counted.
            let limit = parts_count * bodies - 1;
            let said = format!("more than {limit} bodies in all");
            if newer {
                let opened = open(&entries, limit).unwrap();
                let kept = read_records(&opened);
                assert!(matches!(opened.features[parts_count - 1].kind, FeatureKind::NewerFileFeature { .. }));
                assert!(kept.iter().enumerate().all(|(i, read)| read.is_some() == (i != parts_count - 1)), "the other imports read");
                assert_eq!(
                    kept[parts_count + 1].map(|read| &**read),
                    Some(&*after),
                    "the part after the refused one reads, so the refused part is not counted"
                );
                assert!(Arc::ptr_eq(kept[0].unwrap(), kept[parts_count].unwrap()), "the first part is read once");
                let notes = &opened.newer_file.as_ref().unwrap().not_understood;
                assert!(notes.iter().any(|what| what.contains(&format!("`Import {}`", parts_count - 1)) && what.contains(&said)), "{notes:?}");
                assert_eq!(parts(&write_design_container(&opened).unwrap())[&last], written[&last], "the part is kept as the file has it");
            } else {
                let why = open(&entries, limit).unwrap_err().to_string();
                assert!(why.contains(&said), "{why}");
            }
        }
    }

    /// Review markup pictures are parts of their own under `markups/`, as bytes, named by the
    /// markup set; a design without any has none. A part that is not a picture's name, or not a
    /// PNG or JPEG, is left out. The design's JSON never holds them, and a plain JSON design can't
    /// carry them and refuses to save.
    #[test]
    fn markup_pictures_are_parts_of_the_container() {
        let doc = document();
        let without = parts(&write_design_container(&doc).unwrap());
        assert!(without.keys().all(|name| !name.starts_with("markups/")));
        let png: Vec<u8> = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A].into_iter().chain(0..=255).collect();
        let jpg: Vec<u8> = [0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3].to_vec();
        let mut with = doc.clone();
        with.markup_images.insert("0123456789abcdef0123456789abcdef.png".into(), png.as_slice().into());
        with.markup_images.insert("fedcba9876543210fedcba9876543210.jpg".into(), jpg.as_slice().into());
        let mut entries = parts(&write_design_container(&with).unwrap());
        assert_eq!(entries["markups/0123456789abcdef0123456789abcdef.png"], png, "the bytes, not text");
        assert_eq!(entries["markups/fedcba9876543210fedcba9876543210.jpg"], jpg);
        let metadata: Value = serde_json::from_slice(&entries["document.json"]).unwrap();
        assert!(metadata.get("markup_images").is_none(), "the parts stand beside the design's record");
        assert_eq!(crate::read_design(&package(&entries)).unwrap().markup_images, with.markup_images);

        entries.insert("markups/x.png".into(), png.clone());
        entries.insert("markups/00000000000000000000000000000000.png".into(), b"GIF89a".to_vec());
        let opened = crate::read_design(&package(&entries)).unwrap();
        assert_eq!(opened.markup_images, with.markup_images, "only pictures under their own names");
        assert_eq!(opened.features, doc.features);

        let refused = crate::write_design(&opened).unwrap_err().to_string();
        assert!(refused.contains("review pictures"), "{refused}");
        assert!(!opened.to_json().contains("markup_images"), "never written as text");
    }

    /// Plugin data under `plugins/<plugin-id>/` opens and saves back byte for byte with no plugin
    /// installed; a design without any has no `plugins/` part, and a part that is not a plugin data
    /// name is not kept. The model holds the bytes, never text; a plain JSON design can't carry
    /// them and refuses to save, while an older one's base64 still opens.
    #[test]
    fn plugin_data_round_trips_untouched_without_the_plugin() {
        let doc = document();
        let without = parts(&write_design_container(&doc).unwrap());
        assert!(without.keys().all(|name| !name.starts_with("plugins/")));
        assert!(crate::read_design(&package(&without)).unwrap().plugin_data.is_empty());

        let mut entries = without.clone();
        let binary: Vec<u8> = (0..=255).collect();
        entries.insert("plugins/gear-maker/state.json".into(), br#"{"teeth":24}"#.to_vec());
        entries.insert("plugins/gear-maker/cache/table.bin".into(), binary.clone());
        entries.insert("plugins/other-tool/notes.txt".into(), b"kept".to_vec());
        entries.insert("plugins/Bad_ID/x".into(), b"no".to_vec());
        entries.insert("plugins/gear-maker/.hidden".into(), b"no".to_vec());
        // A name that climbs out (`plugins/../x`) is refused by the container reader itself.
        let mut climbing = entries.clone();
        climbing.insert("plugins/../escape".into(), b"no".to_vec());
        assert!(crate::read_design(&package(&climbing)).is_err());
        let opened = crate::read_design(&package(&entries)).unwrap();
        assert_eq!(opened.features, doc.features);
        assert_eq!(opened.plugin_data.len(), 3, "{:?}", opened.plugin_data.keys().collect::<Vec<_>>());

        let resaved = parts(&write_design_container(&opened).unwrap());
        assert_eq!(resaved["plugins/gear-maker/state.json"], br#"{"teeth":24}"#);
        assert_eq!(resaved["plugins/gear-maker/cache/table.bin"], binary);
        assert_eq!(resaved["plugins/other-tool/notes.txt"], b"kept");
        assert_eq!(resaved.keys().filter(|name| name.starts_with("plugins/")).count(), 3);
        let metadata: Value = serde_json::from_slice(&resaved["document.json"]).unwrap();
        assert!(metadata.get("plugin_data").is_none(), "the parts stand beside the design, not inside it");
        assert_eq!(crate::read_design(&package(&resaved)).unwrap(), opened);

        assert_eq!(opened.plugin_data["gear-maker/cache/table.bin"].as_bytes(), binary, "the bytes, not text");

        // A plain JSON design can't carry them: saving one is refused, naming them.
        let refused = crate::write_design(&opened).unwrap_err().to_string();
        assert!(refused.contains("plugin files") && refused.contains(".sc"), "{refused}");
        assert!(!opened.to_json().contains("plugin_data"), "never written as text");

        // An older plain JSON design kept them as base64: it opens with the bytes, and a container
        // made from it has the parts. Text that is not base64 is left out; the design still opens.
        let mut older: Value = serde_json::from_str(&opened.to_json()).unwrap();
        older["plugin_data"] = json!({
            "gear-maker/state.json": solidcraft_doc::canvas::base64_encode(br#"{"teeth":24}"#),
            "gear-maker/cache/table.bin": solidcraft_doc::canvas::base64_encode(&binary),
            "other-tool/notes.txt": solidcraft_doc::canvas::base64_encode(b"kept"),
            "other-tool/broken.bin": "not base64!",
        });
        let from_json = Document::from_json(&older.to_string()).unwrap();
        assert_eq!(&*from_json.plugin_data, &*opened.plugin_data);
        assert!(from_json.plugin_data.warnings().iter().any(|warning| warning.contains("other-tool/broken.bin")));
        let copy = crate::read_design(&write_design_container(&from_json).unwrap()).unwrap();
        assert_eq!(&*copy.plugin_data, &*opened.plugin_data, "a partial copy keeps all readable files");
        assert_eq!(copy.plugin_data.warnings(), from_json.plugin_data.warnings(), "the unread legacy value stays named");
    }

    #[test]
    fn plugin_data_container_preserves_every_file_at_the_limit() {
        let mut doc = Document::new("Plugin files without an installed plugin");
        for i in 0..solidcraft_doc::plugin_data::MAX_FILES {
            doc.plugin_data.insert(format!("uninstalled-plugin/file-{i:04}.bin"), i.to_le_bytes().to_vec().into());
        }
        assert!(doc.features.is_empty(), "the file limit must not depend on mesh imports");
        for input in [write_design_container(&doc), write_design_container_as_is(&doc), write_recovery_container(&doc, None)] {
            let opened = crate::read_design(&input.unwrap()).unwrap();
            assert_eq!(opened.plugin_data, doc.plugin_data);
        }
        let resaved = parts(&write_design_container(&doc).unwrap());
        assert_eq!(resaved.keys().filter(|name| name.starts_with("plugins/")).count(), solidcraft_doc::plugin_data::MAX_FILES);
        for (key, encoded) in &doc.plugin_data {
            assert_eq!(resaved[&format!("plugins/{key}")], encoded.as_bytes());
        }
    }

    #[test]
    fn plugin_data_container_opens_excess_files_and_keeps_omissions_in_copies() {
        let doc = Document::new("Too many opaque plugin files");
        let mut entries = parts(&write_design_container(&doc).unwrap());
        for i in 0..=solidcraft_doc::plugin_data::MAX_FILES {
            entries.insert(format!("plugins/uninstalled-plugin/file-{i:04}.bin"), i.to_le_bytes().to_vec());
        }
        let opened = crate::read_design(&package(&entries)).unwrap();
        assert_eq!(opened.name, doc.name);
        assert_eq!(opened.plugin_data.len(), solidcraft_doc::plugin_data::MAX_FILES);
        assert!(opened.plugin_data.warnings().iter().any(|warning| warning.contains("uninstalled-plugin/file-1024.bin")));
        for result in [write_design_container(&opened), write_design_container_as_is(&opened), write_recovery_container(&opened, None)] {
            let copy = crate::read_design(&result.unwrap()).unwrap();
            assert_eq!(copy.plugin_data.len(), opened.plugin_data.len());
            assert_eq!(copy.plugin_data.warnings(), opened.plugin_data.warnings());
        }
    }

    #[test]
    fn plugin_data_container_writer_refuses_excess_valid_files() {
        let mut doc = Document::new("Too many opaque plugin files");
        for i in 0..=solidcraft_doc::plugin_data::MAX_FILES {
            doc.plugin_data.insert(format!("uninstalled-plugin/file-{i:04}.bin"), i.to_le_bytes().to_vec().into());
        }
        assert!(doc.features.is_empty(), "the file limit must not depend on mesh imports");
        for (kind, result) in [
            ("checked", write_design_container(&doc)),
            ("as-is", write_design_container_as_is(&doc)),
            ("recovery", write_recovery_container(&doc, None)),
        ] {
            assert!(
                matches!(result, Err(IoError::Invalid(message)) if message.contains("plugin")),
                "{kind} saving must not create a container whose valid plugin files this build cannot reopen without loss"
            );
        }
    }

    #[test]
    fn plugin_data_container_opens_with_unreadable_parts_and_keeps_loss_evidence() {
        let doc = Document::new("Unreadable opaque plugin file");
        let mut entries = parts(&write_design_container(&doc).unwrap());
        let name = "plugins/uninstalled-plugin/state.bin";
        entries.insert(name.into(), b"opaque plugin sentinel".to_vec());
        entries.insert("plugins/another-plugin/good.bin".into(), b"kept".to_vec());
        let mut bytes = package(&entries);
        let offset = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap().by_name(name).unwrap().data_start().unwrap() as usize;
        bytes[offset] ^= 0xff;
        let mut probe = PackageReader::new(Cursor::new(&bytes)).unwrap();
        assert!(probe.limited_part(name, part_limit(name)).is_err(), "the fixture must fail reading its supported part");
        let opened = crate::read_design(&bytes).unwrap();
        assert_eq!(opened.name, doc.name);
        assert_eq!(opened.plugin_data["another-plugin/good.bin"].as_bytes(), b"kept");
        assert!(!opened.plugin_data.contains_key("uninstalled-plugin/state.bin"));
        assert!(opened.plugin_data.warnings().iter().any(|warning| warning.contains("uninstalled-plugin/state.bin")));
        for mut copy in [opened.clone(), opened] {
            copy.plugin_data.clear();
            for result in [
                write_design_container(&copy),
                write_design_container_as_is(&copy),
                write_recovery_container(&copy, None),
                crate::write_design(&copy),
            ] {
                let reopened = crate::read_design(&result.unwrap()).unwrap();
                assert!(reopened.plugin_data.is_empty());
                assert_eq!(reopened.plugin_data.warnings(), copy.plugin_data.warnings(), "edits cannot erase loss evidence");
            }
        }
    }

    #[test]
    fn plugin_data_newer_container_ignores_invalid_base64_when_counting_files() {
        let doc = Document::new("Newer plugin files with invalid legacy text");
        let mut raw: Value = serde_json::from_str(&doc.to_json()).unwrap();
        let mut files = Map::new();
        for i in 0..solidcraft_doc::plugin_data::MAX_FILES {
            files.insert(format!("uninstalled-plugin/file-{i:04}.bin"), json!(solidcraft_doc::canvas::base64_encode(&i.to_le_bytes())));
        }
        files.insert("uninstalled-plugin/invalid.bin".into(), json!("not base64!"));
        raw["plugin_data"] = Value::Object(files);
        raw["format"] = json!(solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT + 1));
        let mut entries = parts(&write_design_container(&doc).unwrap());
        entries.insert("document.json".into(), serde_json::to_vec(&raw).unwrap());
        // The container replaces a decoded key; it does not add a file beyond the limit.
        entries.insert("plugins/uninstalled-plugin/file-0000.bin".into(), b"replacement bytes".to_vec());
        let opened = crate::read_design(&package(&entries)).unwrap();
        assert!(opened.newer_file.is_some());
        assert_eq!(opened.plugin_data.len(), solidcraft_doc::plugin_data::MAX_FILES);
        assert_eq!(opened.plugin_data["uninstalled-plugin/file-0000.bin"].as_bytes(), b"replacement bytes");
        assert!(!opened.plugin_data.contains_key("uninstalled-plugin/invalid.bin"));
        assert!(opened.plugin_data.warnings().iter().any(|warning| warning.contains("uninstalled-plugin/invalid.bin")));
        let copied = crate::read_design(&write_design_container(&opened).unwrap()).unwrap();
        assert_eq!(copied.plugin_data.warnings(), opened.plugin_data.warnings());
    }

    #[test]
    fn plugin_data_newer_container_opens_legacy_overflow_with_parts() {
        let mut raw: Value = serde_json::from_str(&Document::new("Newer plugin files").to_json()).unwrap();
        let files: std::collections::BTreeMap<_, _> = (0..=solidcraft_doc::plugin_data::MAX_FILES)
            .map(|i| (format!("uninstalled-plugin/file-{i:04}.bin"), solidcraft_doc::canvas::base64_encode(&i.to_le_bytes())))
            .collect();
        raw["plugin_data"] = serde_json::to_value(files).unwrap();
        raw["format"] = json!(solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT + 1));
        let mut entries = parts(&write_design_container(&Document::new("Container shell")).unwrap());
        entries.insert("document.json".into(), serde_json::to_vec(&raw).unwrap());
        entries.insert("plugins/uninstalled-plugin/from-container.bin".into(), b"separate part".to_vec());
        let opened = crate::read_design(&package(&entries)).unwrap();
        assert!(opened.newer_file.is_some());
        assert_eq!(opened.plugin_data.len(), solidcraft_doc::plugin_data::MAX_FILES);
        let warnings = opened.plugin_data.warnings();
        assert!(warnings.iter().any(|warning| warning.contains("uninstalled-plugin/file-1024.bin")));
        assert!(warnings.iter().any(|warning| warning.contains("uninstalled-plugin/from-container.bin")));
        let copied = crate::read_design(&write_design_container(&opened).unwrap()).unwrap();
        assert_eq!(copied.plugin_data.warnings(), warnings);
    }

    #[test]
    fn plugin_data_partial_copy_does_not_mistake_fallback_bytes_for_recovered_data() {
        let mut raw: Value = serde_json::from_str(&Document::new("Fallback plugin bytes").to_json()).unwrap();
        raw["plugin_data"] = json!({"tool/state.bin": "bGVnYWN5"});
        let mut entries = parts(&write_design_container(&Document::new("Shell")).unwrap());
        entries.insert("document.json".into(), serde_json::to_vec(&raw).unwrap());
        let name = "plugins/tool/state.bin";
        entries.insert(name.into(), b"newer authoritative state".to_vec());
        let mut bytes = package(&entries);
        let offset = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap().by_name(name).unwrap().data_start().unwrap() as usize;
        bytes[offset] ^= 0xff;
        let mut opened = crate::read_design(&bytes).unwrap();
        assert_eq!(opened.plugin_data["tool/state.bin"].as_bytes(), b"legacy");
        assert!(!opened.plugin_data.warnings().is_empty());
        opened.plugin_data.protect_sources(["/original.sc".into()]);
        for result in [write_design_container(&opened), write_recovery_container(&opened, None)] {
            let copy = crate::read_design(&result.unwrap()).unwrap();
            assert_eq!(copy.plugin_data["tool/state.bin"].as_bytes(), b"legacy");
            assert_eq!(copy.plugin_data.warnings(), opened.plugin_data.warnings());
            assert_eq!(copy.plugin_data.protected_sources().collect::<Vec<_>>(), vec!["/original.sc"]);
        }
    }

    #[test]
    fn plugin_data_new_damage_in_a_partial_copy_protects_both_sources() {
        let mut doc = Document::new("Partial copy");
        doc.plugin_data.read_omissions(json!({
            "files": {"tool/state.bin": "the original authoritative part was unreadable"},
            "source_paths": ["/original.sc"]
        }));
        doc.plugin_data.insert("tool/state.bin".into(), b"fallback bytes".to_vec().into());
        let mut bytes = write_design_container(&doc).unwrap();
        let offset = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap().by_name("plugins/tool/state.bin").unwrap().data_start().unwrap() as usize;
        bytes[offset] ^= 0xff;
        let mut copy = crate::read_design(&bytes).unwrap();
        copy.plugin_data.protect_sources(["/copy.sc".into()]);
        assert_eq!(copy.plugin_data.protected_sources().collect::<Vec<_>>(), vec!["/copy.sc", "/original.sc"]);
        assert!(copy.plugin_data.save_error().is_some());
    }

    #[test]
    fn plugin_data_container_can_supply_an_unread_legacy_value() {
        let mut raw: Value = serde_json::from_str(&Document::new("Recovered plugin file").to_json()).unwrap();
        raw["plugin_data"] = json!({"tool/state.bin": "not base64!"});
        let mut entries = parts(&write_design_container(&Document::new("Container shell")).unwrap());
        entries.insert("document.json".into(), serde_json::to_vec(&raw).unwrap());
        entries.insert("plugins/tool/state.bin".into(), b"readable authoritative part".to_vec());
        let opened = crate::read_design(&package(&entries)).unwrap();
        assert!(opened.plugin_data.warnings().is_empty());
        assert_eq!(opened.plugin_data["tool/state.bin"].as_bytes(), b"readable authoritative part");
        assert_eq!(crate::read_design(&write_design_container(&opened).unwrap()).unwrap().plugin_data, opened.plugin_data);
    }

    /// A canvas's image is its bytes: a container keeps them as a part of their own (its record
    /// has an empty `data`, as older releases read it), a plain JSON design refuses to save it,
    /// and an older design's base64 image (JSON, or inline in a container) still opens.
    #[test]
    fn canvas_images_are_bytes_in_a_part_and_older_base64_still_opens() {
        let doc = document();
        assert_eq!(doc.canvases[0].bytes(), b"original image bytes");
        let entries = parts(&write_design_container(&doc).unwrap());
        let metadata: Value = serde_json::from_slice(&entries["document.json"]).unwrap();
        let record = &metadata["canvases"][0];
        assert_eq!(record["data"], "", "older releases read an empty `data` and take the blob");
        assert_eq!(entries[record["image_blob"].as_str().unwrap()], b"original image bytes");
        assert_eq!(crate::read_design(&package(&entries)).unwrap(), doc);

        let refused = crate::write_design(&doc).unwrap_err().to_string();
        assert!(refused.contains("images") && refused.contains(".sc"), "{refused}");
        assert!(!doc.to_json().contains(&solidcraft_doc::canvas::base64_encode(b"original image bytes")), "never written as text");

        // An older plain JSON design kept the image as base64 in `data`.
        let mut older: Value = serde_json::from_str(&without_images(&doc).to_json()).unwrap();
        let mut canvas = serde_json::to_value(&doc.canvases[0]).unwrap();
        canvas["data"] = json!(solidcraft_doc::canvas::base64_encode(b"original image bytes"));
        older["canvases"] = json!([canvas]);
        let opened = Document::from_json(&older.to_string()).unwrap();
        assert_eq!(opened.canvases, doc.canvases);
        assert_eq!(parts(&write_design_container(&opened).unwrap())[record["image_blob"].as_str().unwrap()], b"original image bytes");
        canvas["data"] = json!("not base64!");
        older["canvases"] = json!([canvas]);
        let damaged = Document::from_json(&older.to_string()).unwrap();
        assert!(damaged.canvases[0].bytes().is_empty(), "a damaged image reads as none; the design still opens");
    }

    /// A scan of three points, `size` apart along X and Y, with an edge, a face and a number on
    /// each point.
    fn triangle_scan(id: u64, size: f32) -> solidcraft_doc::point_cloud::PointCloud {
        use solidcraft_doc::point_cloud::{ColorBy, Colors, Column, Complex, Floats, Indices, On, PointCloud, Points};
        PointCloud {
            id: solidcraft_doc::ids::ObjectId::numbered(id),
            name: "Scan".into(),
            file: "scan.ply".into(),
            origin: cad_values::Vec3::new(0.0, 0.0, 0.0),
            points: Points::new(vec![0.0, 0.0, 0.0, size, 0.0, 0.0, 0.0, size, 0.0].into()),
            colors: Colors::default(),
            source_points: 3,
            units: "mm".into(),
            up: Default::default(),
            transform: solidcraft_doc::IDENTITY,
            point_size: 2.0,
            color_by: ColorBy::File,
            color: None,
            height_range: None,
            visible: true,
            complex: Complex {
                segments: Indices(vec![0, 1].into()),
                triangles: Indices(vec![0, 1, 2].into()),
                columns: vec![Column { name: "nz".into(), on: On::Point, integer: false, values: Floats(vec![1.0, 1.0, 1.0].into()) }],
                names: Vec::new(),
            },
            color_property: None,
            filters: Vec::new(),
            source: String::new(),
            max_points: None,
        }
    }

    /// A newer build's point cloud with numbers, an edge and a face (#14572): a field this build
    /// doesn't know inside them, or numbers it can't read at all, still open and save back.
    #[test]
    fn a_newer_builds_point_cloud_numbers_open_and_save_back_whole() {
        let mut doc = Document::new("Scan");
        doc.point_clouds.push(triangle_scan(7, 1.0));
        // This build reads its own file whole.
        let file = write_design_container(&doc).unwrap();
        assert_eq!(crate::read_design(&file).unwrap().point_clouds, doc.point_clouds);
        // Its segments, triangles and properties are a part of their own, never base64 text in the
        // metadata, which keeps their shape with empty numbers.
        let saved: Value = serde_json::from_slice(&parts(&file)["document.json"]).unwrap();
        let record = &saved["point_clouds"][0];
        assert!(record["complex_blob"].as_str().is_some_and(|name| name.ends_with(".complex")), "{record}");
        assert_eq!((record["complex"]["segments"].clone(), record["complex"]["columns"][0]["values"].clone()), (json!(""), json!("")));
        assert_eq!(record["complex"]["columns"][0]["name"], "nz");
        // An older file kept them inline, base64: it opens the same.
        let mut older = parts(&file);
        let mut metadata = saved.clone();
        let b64 = |words: Vec<[u8; 4]>| json!(solidcraft_doc::canvas::base64_encode(&words.concat()));
        metadata["point_clouds"][0].as_object_mut().unwrap().remove("complex_blob");
        metadata["point_clouds"][0]["complex"]["segments"] = b64(vec![0u32.to_le_bytes(), 1u32.to_le_bytes()]);
        metadata["point_clouds"][0]["complex"]["triangles"] = b64([0u32, 1, 2].map(u32::to_le_bytes).to_vec());
        metadata["point_clouds"][0]["complex"]["columns"][0]["values"] = b64([1.0f32; 3].map(f32::to_le_bytes).to_vec());
        older.insert("document.json".into(), serde_json::to_vec(&metadata).unwrap());
        assert_eq!(crate::read_design(&package(&older)).unwrap().point_clouds, doc.point_clouds);
        // A plain JSON design can't hold the points: saving one is refused, naming them.
        assert!(crate::write_design(&doc).unwrap_err().to_string().contains("point clouds"));

        let newer = solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT + 1);
        for complex in [json!("future curvature"), json!("columns this build can't read")] {
            let mut entries = parts(&file);
            let mut metadata: Value = serde_json::from_slice(&entries["document.json"]).unwrap();
            metadata["format"] = json!(newer);
            if complex == json!("future curvature") {
                metadata["point_clouds"][0]["complex"]["curvature"] = json!([0.5, 0.25, 0.0]);
            } else {
                metadata["point_clouds"][0]["complex"]["columns"] = json!({"nz": "packed"});
            }
            let original = metadata["point_clouds"][0]["complex"].clone();
            entries.insert("document.json".into(), serde_json::to_vec(&metadata).unwrap());

            let opened = crate::read_design(&package(&entries)).unwrap_or_else(|e| panic!("{complex}: {e}"));
            // What this build can read of the cloud is there, its numbers with it (#39386), and only
            // what it can't read is named.
            let said = &opened.newer_file.as_ref().unwrap().not_understood;
            if complex == json!("future curvature") {
                assert_eq!(opened.point_clouds, doc.point_clouds);
                assert_eq!(*said, ["field `point_clouds[Scan].complex.curvature`"]);
            } else {
                assert!(opened.point_clouds.is_empty());
                assert!(said.len() == 1 && said[0].starts_with("point cloud `Scan` ("), "{said:?}");
            }
            let resaved = parts(&write_design_container(&opened).unwrap());
            let again: Value = serde_json::from_slice(&resaved["document.json"]).unwrap();
            assert_eq!(again["point_clouds"][0]["complex"], original, "{complex}");
            let blob = metadata["point_clouds"][0]["points_blob"].as_str().unwrap();
            assert_eq!(resaved[blob], entries[blob], "{complex}");
        }
    }

    /// Whatever a newer build's point cloud holds (numbers, names, segments, triangles, none or all
    /// of them), nothing this build reads is named, each field it doesn't know is named where it is,
    /// and saving puts each back there once, also after an edit that empties the cloud's `complex`.
    /// Numbers of one name on the points and on the triangles stay apart, as the PLY reader makes
    /// them of a file with a `quality` on both.
    #[test]
    fn a_newer_builds_point_cloud_of_any_shape_saves_back_whole() {
        use solidcraft_doc::point_cloud::{Column, Complex, Filter, Floats, Keep, Names, On};
        let newer = solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT + 1);
        let record_of = |file: &[u8]| -> Value {
            let saved: Value = serde_json::from_slice(&parts(file)["document.json"]).unwrap();
            assert_eq!(saved["point_clouds"].as_array().unwrap().len(), 1);
            saved["point_clouds"][0].clone()
        };
        let said = |doc: &Document| {
            let mut said = doc.newer_file.as_ref().unwrap().not_understood.clone();
            said.sort();
            said
        };
        let Complex { segments, triangles, .. } = triangle_scan(7, 1.0).complex;
        let quality = |on: On, count: usize| Column { name: "quality".into(), on, integer: false, values: Floats(vec![2.0; count].into()) };
        let names = vec![Names { property: "role".into(), values: vec![(0, "wall".into())] }];
        let on_all = vec![quality(On::Point, 3), quality(On::Segment, 1), quality(On::Triangle, 1), quality(On::Triangle, 1)];
        for (shape, complex, columns) in [
            ("nothing", Complex::default(), vec![]),
            ("segments", Complex { segments: segments.clone(), ..Default::default() }, vec![]),
            ("triangles", Complex { triangles: triangles.clone(), ..Default::default() }, vec![]),
            ("numbers", Complex { columns: vec![quality(On::Point, 3)], ..Default::default() }, vec!["point"]),
            ("names", Complex { names: names.clone(), ..Default::default() }, vec![]),
            ("all", Complex { segments, triangles, columns: on_all, names }, vec!["point", "segment", "triangle", "triangle, 2"]),
        ] {
            let mut doc = Document::new("Scan");
            let mut cloud = triangle_scan(7, 1.0);
            cloud.complex = complex;
            cloud.filters = vec![Filter { property: "x".into(), keep: Keep::Range { range: [0.0, 5.0] } }];
            doc.point_clouds.push(cloud);
            let mut entries = parts(&write_design_container(&doc).unwrap());
            let mut metadata: Value = serde_json::from_slice(&entries["document.json"]).unwrap();
            metadata["format"] = json!(newer);
            entries.insert("document.json".into(), serde_json::to_vec(&metadata).unwrap());

            // Nothing unknown: nothing is named, and it saves back as it was.
            let opened = crate::read_design(&package(&entries)).unwrap();
            assert_eq!(opened.point_clouds, doc.point_clouds, "{shape}");
            assert!(said(&opened).is_empty(), "{shape}: {:?}", said(&opened));
            assert_eq!(record_of(&write_design_container(&opened).unwrap()), metadata["point_clouds"][0], "{shape}");

            // A field this build doesn't know at every level.
            let record = &mut metadata["point_clouds"][0];
            record["license"] = json!("free");
            record["filters"][0]["invert"] = json!(true);
            record["complex"]["curvature"] = json!([0.5, 0.25]);
            let mut named = vec!["license".to_string(), "filters[0].invert".into(), "complex.curvature".into()];
            for (i, on) in columns.iter().enumerate() {
                record["complex"]["columns"][i]["unit"] = json!(format!("unit {i}"));
                named.push(format!("complex.columns[quality ({on})].unit"));
            }
            if record["complex"].get("names").is_some() {
                record["complex"]["names"][0]["language"] = json!("en");
                named.push("complex.names[0].language".into());
            }
            let mut named: Vec<String> = named.iter().map(|path| format!("field `point_clouds[Scan].{path}`")).collect();
            named.sort();
            let mut record = record.clone();
            entries.insert("document.json".into(), serde_json::to_vec(&metadata).unwrap());

            let mut opened = crate::read_design(&package(&entries)).unwrap();
            assert_eq!(opened.point_clouds, doc.point_clouds, "{shape}");
            assert_eq!(said(&opened), named, "{shape}");
            opened.point_clouds[0].visible = false;
            record["visible"] = json!(false);
            assert!(solidcraft_doc::newer_file::not_kept(&opened).is_empty(), "{shape}");
            let resaved = write_design_container(&opened).unwrap();
            assert_eq!(record_of(&resaved), record, "{shape}");
            // Again from the saved file.
            let mut twice = crate::read_design(&resaved).unwrap();
            assert_eq!(twice.point_clouds, opened.point_clouds, "{shape}");
            assert_eq!(said(&twice), named, "{shape}");
            assert_eq!(record_of(&write_design_container(&twice).unwrap()), record, "{shape}");

            // Read again from a file that has only points: the cloud's own unknown fields stay.
            twice.point_clouds[0].complex = Complex::default();
            assert!(solidcraft_doc::newer_file::not_kept(&twice).is_empty(), "{shape}");
            let emptied = write_design_container(&twice).unwrap();
            assert_eq!(record_of(&emptied)["complex"]["curvature"], record["complex"]["curvature"], "{shape}");
            assert_eq!(crate::read_design(&emptied).unwrap().point_clouds, twice.point_clouds, "{shape}");
        }
    }

    /// The numbers' names go back as they were, brackets and all, on a cloud this build reads and
    /// on one it leaves out.
    #[test]
    fn a_newer_builds_point_cloud_numbers_keep_names_with_brackets() {
        let mut doc = Document::new("Scans");
        for id in [7, 8] {
            let mut cloud = triangle_scan(id, 1.0);
            cloud.complex.columns[0].name = "speed (mm/s)".into();
            doc.point_clouds.push(cloud);
        }
        let mut entries = parts(&write_design_container(&doc).unwrap());
        let mut metadata: Value = serde_json::from_slice(&entries["document.json"]).unwrap();
        metadata["format"] = json!(solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT + 1));
        metadata["point_clouds"][1]["units"] = json!("a later unit");
        entries.insert("document.json".into(), serde_json::to_vec(&metadata).unwrap());
        let opened = crate::read_design(&package(&entries)).unwrap();
        assert_eq!(opened.point_clouds, doc.point_clouds[..1]);
        let again: Value = serde_json::from_slice(&parts(&write_design_container(&opened).unwrap())["document.json"]).unwrap();
        assert_eq!(again["point_clouds"], metadata["point_clouds"]);
    }

    /// A cloud of a newer build's design that this build can't read is left out by itself (#39386),
    /// whether its record or one of its parts doesn't read. The others open, each with its own
    /// points, and saving keeps the one left out even after another cloud was added, though all of
    /// them share a name.
    #[test]
    fn a_newer_builds_unreadable_point_cloud_leaves_the_others_open() {
        let mut doc = Document::new("Scans");
        doc.point_clouds.extend([triangle_scan(7, 1.0), triangle_scan(8, 2.0), triangle_scan(9, 3.0)]);
        let mut entries = parts(&write_design_container(&doc).unwrap());
        let mut metadata: Value = serde_json::from_slice(&entries["document.json"]).unwrap();
        // The same file with nothing unknown in it opens whole, with nothing to say.
        metadata["format"] = json!(solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT + 1));
        entries.insert("document.json".into(), serde_json::to_vec(&metadata).unwrap());
        let whole = crate::read_design(&package(&entries)).unwrap();
        assert_eq!(whole.point_clouds, doc.point_clouds);
        assert!(whole.newer_file.as_ref().unwrap().not_understood.is_empty());

        // Parts in encodings this build doesn't have.
        let [points, complex] = ["points", "complex"].map(|extension| {
            let bytes = format!("a later encoding of {extension}").into_bytes();
            let name = format!("blobs/{}.{extension}", digest(&bytes));
            entries.insert(name.clone(), bytes);
            name
        });
        for (field, value) in [
            ("points_blob", json!(points)),
            ("complex_blob", json!(complex)),
            ("complex_blob", json!({"parts": [complex]})),
            ("color_by", json!("a later colouring")),
            ("units", json!("a later unit")),
        ] {
            // The first and the last cloud in turn: those after one left out keep their own parts.
            for unread in [0usize, 2] {
                let mut metadata = metadata.clone();
                metadata["point_clouds"][unread][field] = value.clone();
                let record = metadata["point_clouds"][unread].clone();
                let mut entries = entries.clone();
                entries.insert("document.json".into(), serde_json::to_vec(&metadata).unwrap());

                let mut opened = crate::read_design(&package(&entries)).unwrap_or_else(|e| panic!("{field}: {e}"));
                let mut others = doc.point_clouds.clone();
                others.remove(unread);
                assert_eq!(opened.point_clouds, others, "{field}");
                let said = &opened.newer_file.as_ref().unwrap().not_understood;
                assert!(said.len() == 1 && said[0].starts_with("point cloud `Scan` ("), "{field}: {said:?}");

                opened.point_clouds.push(triangle_scan(10, 4.0));
                assert!(solidcraft_doc::newer_file::not_kept(&opened).is_empty(), "{field}");
                let resaved = parts(&write_design_container(&opened).unwrap());
                let again: Value = serde_json::from_slice(&resaved["document.json"]).unwrap();
                let clouds = again["point_clouds"].as_array().unwrap();
                assert_eq!(clouds.len(), 4, "{field}");
                assert!(clouds.contains(&record), "{field}: {clouds:?}");
                for name in ["points_blob", "complex_blob"].into_iter().filter_map(|key| record[key].as_str()) {
                    assert_eq!(resaved[name], entries[name], "{field}");
                }
                let twice = crate::read_design(&package(&resaved)).unwrap();
                assert_eq!(twice.point_clouds, opened.point_clouds, "{field}");
            }
        }
    }

    fn parts(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        (0..zip.len())
            .map(|i| {
                let mut entry = zip.by_index(i).unwrap();
                let name = entry.name().unwrap().into_owned();
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).unwrap();
                (name, bytes)
            })
            .collect()
    }

    fn package(parts: &BTreeMap<String, Vec<u8>>) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in parts {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn portable_thumbnail_is_keyed_bounded_and_does_not_read_sources() {
        // IO validates an opaque PNG header/hash; UI tests exercise real PNG decoding.
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        for side in crate::THUMBNAIL_SIZE {
            png.extend((side as u32).to_be_bytes());
        }
        let mut doc = Document::from_json(&document().to_json()).unwrap();
        if let FeatureKind::Import { step, .. } = &mut doc.features[0].kind {
            *step = "source data".repeat(250_000).into();
        }
        let bytes = write_design_container_with_thumbnail(&doc, DesignCompression::Fast, None, None, Some(&png)).unwrap();
        let count = std::rc::Rc::new(std::cell::Cell::new(0));
        let mut reader = DesignContainerReader::new(CountingReader { source: Cursor::new(bytes.clone()), count: count.clone() }).unwrap();
        assert_eq!(reader.thumbnail(), Some(png.clone()));
        assert!(count.get() < 256 * 1024);
        assert_eq!(reader.read_document().unwrap(), doc);
        let original = parts(&bytes);
        for field in ["format", "document", "payload"] {
            let mut entries = original.clone();
            let mut key: Value = serde_json::from_slice(&entries["cache/thumbnail.json"]).unwrap();
            key[field] = json!("mismatch");
            entries.insert("cache/thumbnail.json".into(), serde_json::to_vec(&key).unwrap());
            let changed = package(&entries);
            assert!(read_design_thumbnail(&changed).is_none());
            assert_eq!(crate::read_design(&changed).unwrap(), doc);
        }
        // A picture another version saved is still the design's picture: an update hides none.
        let mut entries = original.clone();
        let mut key: Value = serde_json::from_slice(&entries["cache/thumbnail.json"]).unwrap();
        key["app"] = json!("0.0.1");
        entries.insert("cache/thumbnail.json".into(), serde_json::to_vec(&key).unwrap());
        assert_eq!(read_design_thumbnail(&package(&entries)), Some(png.clone()));
        let mut entries = original.clone();
        let source = entries.keys().find(|k| k.ends_with(".step")).unwrap().clone();
        entries.insert(source, b"corrupt source".to_vec());
        let changed = package(&entries);
        assert_eq!(read_design_thumbnail(&changed), Some(png));
        assert!(crate::read_design(&changed).is_err());
        for n in [0, 1, 8, bytes.len() / 2, bytes.len() - 1] {
            assert!(read_design_thumbnail(&bytes[..n]).is_none());
        }
        for i in (0..bytes.len()).step_by((bytes.len() / 128).max(1)) {
            let mut changed = bytes.clone();
            changed[i] ^= 0xff;
            assert!(std::panic::catch_unwind(|| read_design_thumbnail(&changed)).is_ok());
        }
        for invalid in [vec![], vec![0; 300_000]] {
            let bytes = write_design_container_with_thumbnail(&doc, DesignCompression::Fast, None, None, Some(&invalid)).unwrap();
            assert!(read_design_thumbnail(&bytes).is_none());
            assert_eq!(crate::read_design(&bytes).unwrap(), doc);
        }
    }

    #[test]
    fn optional_preview_is_bounded_keyed_and_never_authoritative() {
        let doc = Document::from_json(&document().to_json()).unwrap();
        let preview = DesignPreview { meshes: vec![mesh()], ..Default::default() };
        let bytes = write_design_container_with_preview(&doc, DesignCompression::Fast, Some(&preview)).unwrap();
        let loaded = read_design_preview(&bytes).unwrap();
        assert_eq!(loaded.meshes, preview.meshes);
        assert_eq!(crate::read_design(&bytes).unwrap(), doc);
        let original = parts(&bytes);
        for field in ["format", "build", "document", "payload"] {
            let mut entries = original.clone();
            let mut manifest: Value = serde_json::from_slice(&entries["cache/preview.json"]).unwrap();
            manifest[field] = json!("obsolete");
            entries.insert("cache/preview.json".into(), serde_json::to_vec(&manifest).unwrap());
            let changed = package(&entries);
            assert!(read_design_preview(&changed).is_none(), "{field}");
            assert_eq!(crate::read_design(&changed).unwrap(), doc);
        }
        let mut entries = original.clone();
        let mut metadata: Value = serde_json::from_slice(&entries["document.json"]).unwrap();
        metadata["name"] = json!("Changed document");
        entries.insert("document.json".into(), serde_json::to_vec(&metadata).unwrap());
        assert!(read_design_preview(&package(&entries)).is_none());
        for damaged in [vec![], vec![0; 128], vec![0; MAX_PREVIEW_BYTES + 1]] {
            let mut entries = original.clone();
            entries.insert("cache/preview.bin".into(), damaged);
            let changed = package(&entries);
            assert!(read_design_preview(&changed).is_none());
            assert_eq!(crate::read_design(&changed).unwrap(), doc);
        }
        // Even a matching checksum does not excuse invalid indices or overlapping slices.
        for overlap in [false, true] {
            let mut entries = original.clone();
            let mut manifest: Value = serde_json::from_slice(&entries["cache/preview.json"]).unwrap();
            if overlap {
                manifest["meshes"][0]["offset"] = json!(1);
            } else {
                let data = entries.get_mut("cache/preview.bin").unwrap();
                let end = data.len();
                data[end - 4..].copy_from_slice(&u32::MAX.to_le_bytes());
                manifest["payload"] = json!(digest(data));
            }
            entries.insert("cache/preview.json".into(), serde_json::to_vec(&manifest).unwrap());
            assert!(read_design_preview(&package(&entries)).is_none());
        }
        let mut too_large = mesh();
        too_large.triangles = vec![0; (MAX_PREVIEW_TRIANGLES + 1) * 3].into();
        let bytes = write_design_container_with_preview(
            &doc,
            DesignCompression::Fast,
            Some(&DesignPreview { meshes: vec![too_large], ..Default::default() }),
        )
        .unwrap();
        assert!(read_design_preview(&bytes).is_none());
        assert_eq!(crate::read_design(&bytes).unwrap(), doc);
        assert!(read_design_preview(&crate::write_design(&doc).unwrap()).is_none());
    }

    /// A quarter turn about Z, then a move: a rigid placement (`cad_geom::affine::Matrix`).
    fn turned_and_moved(by: [f64; 3]) -> [[f64; 4]; 4] {
        [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [by[0], by[1], by[2], 1.0]]
    }

    /// A mesh with shading normals, and two placed copies of it around another
    /// mesh stored in full.
    fn preview_with_placed_copies() -> DesignPreview {
        let mut part = mesh();
        part.corner_normals = vec![0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0].into();
        let named = |name: &str, color| MeshData {
            name: name.into(),
            positions: Vec::new().into(),
            triangles: Vec::new().into(),
            color,
            corner_normals: Default::default(),
            fan_diagonals: Default::default(),
        };
        DesignPreview {
            meshes: vec![part, mesh(), named("Second", None), named("Third", Some([1.0, 0.0, 0.0]))],
            instances: vec![
                None,
                None,
                Some(PreviewInstance { of: 0, placement: turned_and_moved([40.0, 0.0, 0.0]) }),
                Some(PreviewInstance { of: 0, placement: turned_and_moved([2.0e6, -3.0e6, 5.0]) }),
            ],
        }
    }

    /// #31607: a part placed again is stored as its placement, and read back as its whole mesh.
    #[test]
    fn preview_keeps_a_placed_copy_as_its_placement_and_reads_the_whole_mesh() {
        let doc = Document::from_json(&document().to_json()).unwrap();
        let preview = preview_with_placed_copies();
        let bytes = write_design_container_with_preview(&doc, DesignCompression::Fast, Some(&preview)).unwrap();
        let entries = parts(&bytes);
        let manifest: Value = serde_json::from_slice(&entries["cache/preview.json"]).unwrap();
        assert_eq!(manifest["format"], "solidcraft-preview/2");
        let lengths: Vec<u64> = manifest["meshes"].as_array().unwrap().iter().map(|m| m["length"].as_u64().unwrap()).collect();
        assert_eq!(lengths[2..], [PLACED_COPY_LEN as u64; 2], "a copy costs its placement, not its mesh: {lengths:?}");
        let loaded = read_design_preview(&bytes).unwrap();
        assert!(loaded.instances.is_empty(), "a read preview holds every mesh in full");
        assert_eq!(loaded.meshes.len(), 4);
        assert_eq!(loaded.meshes[..2], preview.meshes[..2]);
        let part = &preview.meshes[0];
        for (index, by) in [(2, [40.0, 0.0, 0.0]), (3, [2.0e6, -3.0e6, 5.0])] {
            let copy = &loaded.meshes[index];
            assert_eq!((&copy.name, copy.color), (&preview.meshes[index].name, preview.meshes[index].color));
            assert_eq!(copy.triangles, part.triangles);
            // (x, y, z) turns to (-y, x, z), then moves.
            for (p, q) in part.positions.as_chunks::<3>().0.iter().zip(copy.positions.as_chunks::<3>().0) {
                let expected = [by[0] - p[1], by[1] + p[0], by[2] + p[2]];
                assert!(expected.iter().zip(q).all(|(e, q)| (e - q).abs() <= 1e-12 * e.abs().max(1.0)), "{expected:?} {q:?}");
            }
            // Normals turn and do not move.
            assert_eq!(&*copy.corner_normals, [0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0]);
        }
        assert_eq!(crate::read_design(&bytes).unwrap(), doc);
    }

    /// A mesh smaller than a placement's 144 bytes is written whole where it is placed, so what a
    /// file stores never passes what a reader gets back from it.
    #[test]
    fn preview_writes_a_placed_copy_of_a_tiny_mesh_whole() {
        let doc = Document::from_json(&document().to_json()).unwrap();
        let mut copy = mesh();
        copy.name = "Copy".into();
        copy.positions = Vec::new().into();
        copy.triangles = Vec::new().into();
        let placed = Some(PreviewInstance { of: 0, placement: turned_and_moved([40.0, 0.0, 0.0]) });
        let preview = DesignPreview { meshes: vec![mesh(), copy.clone(), copy], instances: vec![None, placed, placed] };
        let bytes = write_design_container_with_preview(&doc, DesignCompression::Fast, Some(&preview)).unwrap();
        let entries = parts(&bytes);
        let manifest: Value = serde_json::from_slice(&entries["cache/preview.json"]).unwrap();
        let lengths: Vec<u64> = manifest["meshes"].as_array().unwrap().iter().map(|m| m["length"].as_u64().unwrap()).collect();
        assert!(lengths[0] < PLACED_COPY_LEN as u64, "{lengths:?}");
        assert_eq!(lengths, [lengths[0]; 3], "each copy as a whole mesh of the same size");
        let loaded = read_design_preview(&bytes).unwrap();
        assert_eq!(loaded.meshes.len(), 3);
        // (x, y, z) turns to (-y, x, z), then moves by 40 along X.
        for placed in &loaded.meshes[1..] {
            assert_eq!(placed.name, "Copy");
            assert_eq!(placed.triangles, loaded.meshes[0].triangles);
            for (p, q) in loaded.meshes[0].positions.as_chunks::<3>().0.iter().zip(placed.positions.as_chunks::<3>().0) {
                assert_eq!([40.0 - p[1], p[0], p[2]], *q);
            }
        }
    }

    /// The copy entry `change` rewrites, back in its container with a matching checksum.
    fn with_changed_copy(bytes: &[u8], change: impl FnOnce(&mut [u8])) -> Vec<u8> {
        let mut entries = parts(bytes);
        let mut manifest: Value = serde_json::from_slice(&entries["cache/preview.json"]).unwrap();
        let offset = manifest["meshes"][2]["offset"].as_u64().unwrap() as usize;
        let data = entries.get_mut("cache/preview.bin").unwrap();
        change(&mut data[offset..offset + PLACED_COPY_LEN]);
        manifest["payload"] = json!(digest(data));
        entries.insert("cache/preview.json".into(), serde_json::to_vec(&manifest).unwrap());
        package(&entries)
    }

    #[test]
    fn a_damaged_placed_copy_is_a_preview_miss_and_never_unfolds_past_the_bounds() {
        let doc = Document::from_json(&document().to_json()).unwrap();
        let preview = preview_with_placed_copies();
        let bytes = write_design_container_with_preview(&doc, DesignCompression::Fast, Some(&preview)).unwrap();
        assert!(read_design_preview(&with_changed_copy(&bytes, |_| {})).is_some(), "the unchanged copy reads");
        // The copy is entry 2 of four: itself, a later entry, one past the end and nothing sensible.
        for of in [2u64, 3, 4, u64::MAX] {
            let changed = with_changed_copy(&bytes, |copy| copy[8..16].copy_from_slice(&of.to_le_bytes()));
            assert!(read_design_preview(&changed).is_none(), "copy of entry {of}");
            assert_eq!(crate::read_design(&changed).unwrap(), doc);
        }
        // A number that is not one, a placement out of reach and, below, one that flattens the normals.
        for (cell, value) in [(0, f64::NAN), (12, f64::INFINITY), (12, 2.0e9)] {
            let changed = with_changed_copy(&bytes, |copy| copy[16 + cell * 8..24 + cell * 8].copy_from_slice(&value.to_le_bytes()));
            assert!(read_design_preview(&changed).is_none(), "placement cell {cell} = {value}");
        }
        let flat = with_changed_copy(&bytes, |copy| copy[16..].fill(0));
        assert!(read_design_preview(&flat).is_none(), "normals of no length");
        // A copy of a copy is refused by the reader and by the writer.
        let chained = with_changed_copy(&bytes, |_| {});
        let mut entries = parts(&chained);
        let mut manifest: Value = serde_json::from_slice(&entries["cache/preview.json"]).unwrap();
        let offset = manifest["meshes"][3]["offset"].as_u64().unwrap() as usize;
        let data = entries.get_mut("cache/preview.bin").unwrap();
        data[offset + 8..offset + 16].copy_from_slice(&2u64.to_le_bytes());
        manifest["payload"] = json!(digest(data));
        entries.insert("cache/preview.json".into(), serde_json::to_vec(&manifest).unwrap());
        assert!(read_design_preview(&package(&entries)).is_none(), "a copy of a copy");
        for instances in [
            vec![
                None,
                None,
                Some(PreviewInstance { of: 0, placement: turned_and_moved([0.0; 3]) }),
                Some(PreviewInstance { of: 2, placement: turned_and_moved([0.0; 3]) }),
            ],
            vec![Some(PreviewInstance { of: 0, placement: turned_and_moved([0.0; 3]) })],
            vec![Some(PreviewInstance { of: 1, placement: turned_and_moved([0.0; 3]) })],
            vec![None, None, Some(PreviewInstance { of: 9, placement: turned_and_moved([0.0; 3]) })],
            vec![None, None, Some(PreviewInstance { of: 0, placement: turned_and_moved([f64::NAN, 0.0, 0.0]) })],
        ] {
            let refused = DesignPreview { meshes: preview_with_placed_copies().meshes, instances };
            let written = write_design_container_with_preview(&doc, DesignCompression::Fast, Some(&refused)).unwrap();
            assert!(!parts(&written).contains_key("cache/preview.bin"), "a preview that cannot be written is left out");
        }
        // The triangle bound counts every copy as the mesh it shows: 60,000 triangles twice are
        // past it, written or read.
        let mut large = mesh();
        large.triangles = vec![0; 60_000 * 3].into();
        let mut twice = DesignPreview {
            meshes: vec![large.clone(), mesh()],
            instances: vec![None, Some(PreviewInstance { of: 0, placement: turned_and_moved([0.0; 3]) })],
        };
        let written = write_design_container_with_preview(&doc, DesignCompression::Fast, Some(&twice)).unwrap();
        assert!(!parts(&written).contains_key("cache/preview.bin"));
        // Read: a file whose two entries are within the bound, the second then pointed at the first.
        // The small mesh has shading normals, so its copy is kept as a placement.
        twice.meshes[0] = preview_with_placed_copies().meshes.swap_remove(0);
        twice.meshes.push(large);
        twice.instances = vec![None, Some(PreviewInstance { of: 0, placement: turned_and_moved([0.0; 3]) })];
        let within = write_design_container_with_preview(&doc, DesignCompression::Fast, Some(&twice)).unwrap();
        assert_eq!(read_design_preview(&within).unwrap().meshes.len(), 3);
        let mut entries = parts(&within);
        let mut manifest: Value = serde_json::from_slice(&entries["cache/preview.json"]).unwrap();
        // The same three slices in another order: the large mesh, the copy (which now names
        // it), the small mesh.
        let (small, copy, big) = (manifest["meshes"][0].clone(), manifest["meshes"][1].clone(), manifest["meshes"][2].clone());
        let slice = |m: &Value, data: &[u8]| data[m["offset"].as_u64().unwrap() as usize..][..m["length"].as_u64().unwrap() as usize].to_vec();
        let data = entries["cache/preview.bin"].clone();
        let (small_bytes, copy_bytes, big_bytes) = (slice(&small, &data), slice(&copy, &data), slice(&big, &data));
        let mut rebuilt = Vec::new();
        let mut meshes = Vec::new();
        for (name, bytes) in [("big", &big_bytes), ("copy", &copy_bytes), ("small", &small_bytes)] {
            meshes.push(json!({"name": name, "color": null, "offset": rebuilt.len(), "length": bytes.len()}));
            rebuilt.extend_from_slice(bytes);
        }
        manifest["meshes"] = json!(meshes);
        manifest["payload"] = json!(digest(&rebuilt));
        entries.insert("cache/preview.bin".into(), rebuilt);
        entries.insert("cache/preview.json".into(), serde_json::to_vec(&manifest).unwrap());
        assert!(read_design_preview(&package(&entries)).is_none(), "120,000 triangles once unfolded");
    }

    #[test]
    fn round_trip_deduplicates_and_preserves_binary_precision() {
        let source = Document::from_json(&document().to_json()).unwrap();
        let bytes = write_design_container(&source).unwrap();
        assert!(is_design_container(&bytes));
        let reopened = crate::read_design(&bytes).unwrap();
        assert_eq!(source, reopened);
        let FeatureKind::MeshImport { meshes, .. } = &reopened.features[2].kind else { panic!() };
        assert_eq!(meshes[0].positions[1].to_bits(), (-0.0f64).to_bits());
        let entries = parts(&bytes);
        assert_eq!(entries.keys().filter(|n| n.ends_with(".step")).count(), 1);
        assert_eq!(entries.keys().filter(|n| n.ends_with(".mesh")).count(), 1);
        assert_eq!(entries.keys().filter(|n| n.ends_with(".png")).count(), 1);
        let json: Value = serde_json::from_slice(&entries["document.json"]).unwrap();
        assert_eq!(json["features"][2]["meshes"][0]["positions"], json!([]));
        assert_eq!(crate::read_design(&crate::write_design(&reopened).unwrap()).unwrap(), source);
        assert_eq!(write_design_container(&source).unwrap(), bytes, "deterministic archive");
        let compact = write_design_container_with_compression(&source, DesignCompression::Compact).unwrap();
        assert_eq!(crate::read_design(&compact).unwrap(), source);
    }

    /// #37576: each different mesh is an entry of the file, and a design of 10,000 of them could
    /// not be saved.
    #[test]
    fn a_design_of_more_than_ten_thousand_meshes_is_saved() {
        let mut doc = document();
        let FeatureKind::MeshImport { meshes, .. } = &mut doc.features[2].kind else { panic!() };
        let mesh = |i: u32| {
            let mut positions = meshes[0].positions.to_vec();
            positions[0] = f64::from(i);
            MeshData { positions: positions.into(), ..meshes[0].clone() }
        };
        let many: Vec<_> = (0..10_050).map(mesh).collect();
        *meshes = many;
        let source = Document::from_json(&doc.to_json()).unwrap();
        let bytes = write_design_container(&source).unwrap();
        assert!(zip::ZipArchive::new(Cursor::new(&bytes)).unwrap().len() > 10_050);
        assert!(crate::read_design(&bytes).unwrap() == source);
    }

    #[test]
    fn draft_container_marker_remains_readable() {
        let doc = Document::from_json(&document().to_json()).unwrap();
        let mut entries = parts(&write_design_container(&doc).unwrap());
        let marker: Value = serde_json::from_slice(&entries["container.json"]).unwrap();
        assert_eq!(marker["format"], VERSION);
        entries.insert("container.json".into(), serde_json::to_vec(&json!({"format": LEGACY_VERSION})).unwrap());
        assert_eq!(crate::read_design(&package(&entries)).unwrap(), doc);
    }

    #[test]
    fn required_blobs_must_exist_and_match_hashes() {
        let bytes = write_design_container(&document()).unwrap();
        let mut entries = parts(&bytes);
        let name = entries.keys().find(|n| n.ends_with(".step")).unwrap().clone();
        let original = entries.remove(&name).unwrap();
        assert!(crate::read_design(&package(&entries)).unwrap_err().to_string().contains("required part"));
        entries.insert(name.clone(), b"damaged".to_vec());
        assert!(crate::read_design(&package(&entries)).unwrap_err().to_string().contains("hash mismatch"));
        entries.insert(name, original);
        entries.insert("cache/obsolete.bin".into(), b"untrusted optional cache".to_vec());
        assert!(crate::read_design(&package(&entries)).is_ok());
    }

    #[test]
    fn refuses_hostile_mesh_lengths_numbers_indices_and_versions() {
        let valid = encode_mesh(&mesh()).unwrap();
        for offset in [8, 16] {
            let mut bytes = valid.clone();
            bytes[offset..offset + 8].copy_from_slice(&u64::MAX.to_le_bytes());
            assert!(decode_mesh(&bytes, &mut mesh()).is_err());
        }
        let mut bytes = valid.clone();
        bytes[24..32].copy_from_slice(&f64::NAN.to_le_bytes());
        assert!(decode_mesh(&bytes, &mut mesh()).is_err());
        let mut bytes = valid.clone();
        let offset = bytes.len() - 4;
        bytes[offset..].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode_mesh(&bytes, &mut mesh()).is_err());
        for length in 0..valid.len() {
            assert!(decode_mesh(&valid[..length], &mut mesh()).is_err());
        }
        let mut bytes = valid;
        bytes[7] = b'2';
        assert!(decode_mesh(&bytes, &mut mesh()).is_err());
    }

    /// A point cloud's segments, triangles and numbers decode as saved, and counts that don't fit
    /// the blob are refused. On a 32-bit build (the web app) 64 counts of 20 million values pass
    /// `u32::MAX` bytes, so an unchecked length panics there, or wraps and lets a short blob
    /// through with shorter columns than its counts.
    #[test]
    fn a_point_cloud_complex_whose_counts_overflow_its_length_is_refused() {
        use solidcraft_doc::point_cloud::{Column, Complex, Floats, Indices, MAX_CELLS, MAX_COLUMNS, MAX_POINTS, On};
        let column = Column { name: "nz".into(), on: On::Point, integer: false, values: Floats::default() };
        let saved = Complex {
            segments: Indices(vec![0, 1].into()),
            triangles: Indices(vec![0, 1, 2].into()),
            columns: vec![Column { values: Floats(vec![1.0, 2.0, 3.0].into()), ..column.clone() }],
            names: Vec::new(),
        };
        let valid = encode_complex(&saved).unwrap().unwrap();
        let read = |bytes: &[u8], columns: usize| {
            let mut complex = Complex { columns: vec![column.clone(); columns], ..Complex::default() };
            decode_complex(bytes, &mut complex).map(|()| complex)
        };
        assert_eq!(read(&valid, 1).unwrap(), saved);
        for length in 0..valid.len() {
            assert!(read(&valid[..length], 1).is_err());
        }
        assert!(read(&[valid.as_slice(), &[0; 4]].concat(), 1).is_err());

        // Lengths past a `usize` are `None` at any width, never a panic.
        assert_eq!(complex_len(32, usize::MAX, 1, &[]), None);
        assert_eq!(complex_len(32, 0, 0, &[usize::MAX, 1]), None);
        assert_eq!(complex_len(32, 0, 0, &[usize::MAX / 4 + 1]), None);
        assert_eq!(complex_len(usize::MAX, 0, 0, &[1]), None);
        assert_eq!(complex_len(40, 2, 3, &[3]), Some(40 + 8 * 4));

        // A blob of its header alone whose counts (each clamped as it is read) add up to 2^30
        // values. At 4 bytes each that is 2^32, which a 32-bit length wraps to 0, so an unchecked
        // sum took the header alone for the whole blob (a 64-bit host refused it even so).
        let clamp = MAX_POINTS.max(MAX_CELLS) + 1;
        let full = (1usize << 30) / clamp;
        assert!(full < MAX_COLUMNS);
        let mut counts = vec![u32::MAX as usize; full];
        counts.push((1 << 30) - full * clamp);
        counts.resize(MAX_COLUMNS, 0);
        let mut header = COMPLEX_MAGIC.to_vec();
        for n in [0, 0, MAX_COLUMNS].into_iter().chain(counts) {
            header.extend_from_slice(&(n as u64).to_le_bytes());
        }
        let e = read(&header, MAX_COLUMNS).unwrap_err();
        assert!(e.to_string().contains("invalid point cloud complex lengths"), "{e}");
    }

    #[test]
    fn generator_metadata_round_trips_without_a_newer_file_warning() {
        let original = Document::new("Generated");
        let mut entries = parts(&write_design_container(&original).unwrap());
        for generator in [json!("ExampleTool 1.2.3"), json!({"name": "ExampleTool", "version": "1.2.3", "source": {"id": 7, "tags": ["example"]}})] {
            let header = json!({"format": VERSION, "generator": generator});
            entries.insert("container.json".into(), serde_json::to_vec(&header).unwrap());
            let mut opened = crate::read_design(&package(&entries)).unwrap();
            assert!(opened.newer_file.is_none());
            assert_eq!(opened.container_generator.as_ref(), Some(&generator));
            opened.name = "Renamed".into();
            let resaved = parts(&write_design_container(&opened).unwrap());
            assert_eq!(serde_json::from_slice::<Value>(&resaved["container.json"]).unwrap(), header);
            let document: Value = serde_json::from_slice(&resaved["document.json"]).unwrap();
            assert!(document.get("generator").is_none());
            assert!(document.get("container_generator").is_none());
            let reopened = crate::read_design(&package(&resaved)).unwrap();
            assert_eq!(reopened, opened);
        }
    }

    #[test]
    fn generator_does_not_hide_unknown_container_fields_or_versions() {
        let mut entries = parts(&write_design_container(&Document::new("Generated")).unwrap());
        for header in [
            json!({"format": VERSION, "generator": {"name": "ExampleTool"}, "future": {"value": 42}}),
            json!({"format": VERSION, "generator": "ExampleTool"}),
            json!({"format": "solidcraft-container/999", "generator": "ExampleTool"}),
            json!({"format": VERSION, "generator": 42}),
        ] {
            entries.insert("container.json".into(), serde_json::to_vec(&header).unwrap());
            entries.insert("extra/note.txt".into(), b"keep me".to_vec());
            let opened = crate::read_design(&package(&entries)).unwrap();
            assert!(opened.newer_file.is_some());
            let resaved = parts(&write_design_container(&opened).unwrap());
            assert_eq!(serde_json::from_slice::<Value>(&resaved["container.json"]).unwrap(), header);
            assert_eq!(resaved["extra/note.txt"], b"keep me");
        }
    }

    #[test]
    fn invalid_or_oversized_generator_cannot_be_written() {
        let mut doc = Document::new("Generated");
        doc.container_generator = Some(json!(42));
        assert!(write_design_container(&doc).is_err());
        doc.container_generator = Some(json!("x".repeat(4096)));
        assert!(write_design_container(&doc).is_err());
    }

    #[test]
    fn hostile_archive_paths_versions_and_truncations_are_errors() {
        let bytes = write_design_container(&document()).unwrap();
        let mut entries = parts(&bytes);
        entries.insert("../escape".into(), vec![]);
        assert!(crate::read_design(&package(&entries)).is_err());
        entries.remove("../escape");
        // A later container still holds a design: it opens, says so, and saving keeps its note.
        entries.insert("container.json".into(), br#"{"format":"solidcraft-container/999","more":1}"#.to_vec());
        let later = crate::read_design(&package(&entries)).unwrap();
        assert!(later.newer_file.as_ref().unwrap().notice().contains("solidcraft-container/999"));
        let resaved = parts(&write_design_container(&later).unwrap());
        assert_eq!(resaved["container.json"], entries["container.json"]);
        entries.insert("container.json".into(), br#"{"format":"another-tool/1"}"#.to_vec());
        assert!(crate::read_design(&package(&entries)).unwrap_err().to_string().contains("unsupported container version"));
        for length in (0..bytes.len()).step_by(17) {
            assert!(crate::read_design(&bytes[..length]).is_err());
        }
    }

    #[test]
    fn rejects_duplicate_entries_and_declared_expansion_before_reading_payloads() {
        let bytes = write_design_container(&document()).unwrap();
        let mut entries = parts(&bytes);
        entries.insert("cache/one.bin".into(), vec![1]);
        entries.insert("cache/two.bin".into(), vec![2]);
        let mut duplicate = package(&entries);
        let offsets: Vec<_> = duplicate.windows(13).enumerate().filter_map(|(i, v)| (v == b"cache/two.bin").then_some(i)).collect();
        // Both the local header and central-directory name are changed.
        for i in offsets {
            duplicate[i..i + 13].copy_from_slice(b"cache/one.bin");
        }
        assert!(crate::read_design(&duplicate).is_err());
        let mut bomb = bytes.clone();
        let central = bomb.windows(4).position(|v| v == b"PK\x01\x02").unwrap();
        bomb[central + 24..central + 28].copy_from_slice(&((max_step_part() + 1) as u32).to_le_bytes());
        assert!(crate::read_design(&bomb).unwrap_err().to_string().contains("expanded package too large"));
        let mut excessive = bytes;
        let end = excessive.windows(4).rposition(|v| v == b"PK\x05\x06").unwrap();
        excessive[end + 8..end + 12].copy_from_slice(&[0xff; 4]);
        assert!(crate::read_design(&excessive).is_err());
    }

    #[test]
    fn an_unpacked_size_refusal_names_the_size_the_limit_and_the_remedy() {
        let mut bomb = write_design_container(&document()).unwrap();
        let central = bomb.windows(4).position(|v| v == b"PK\x01\x02").unwrap();
        let name_length = u16::from_le_bytes([bomb[central + 28], bomb[central + 29]]) as usize;
        let name = String::from_utf8(bomb[central + 46..central + 46 + name_length].to_vec()).unwrap();
        let size = part_limit(&name) + 1;
        bomb[central + 24..central + 28].copy_from_slice(&(size as u32).to_le_bytes());
        let message = crate::read_design(&bomb).unwrap_err().to_string();
        assert!(message.contains("expanded package too large"), "{message}");
        assert!(message.contains(&crate::limits::describe(size as u64)), "{message}");
        assert!(message.contains(&crate::limits::describe(part_limit(&name) as u64)), "{message}");
        assert!(message.contains(crate::limits::how_to_raise()), "{message}");
    }

    #[test]
    fn a_total_unpacked_size_refusal_names_the_whole_total() {
        const MIB: usize = 1 << 20;
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let mut total = 0;
        for i in 0..4 {
            zip.start_file(format!("cache/{i}.bin"), options).unwrap();
            zip.write_all(&vec![0; 5 * MIB]).unwrap();
            total += 5 * MIB;
        }
        let bytes = zip.finish().unwrap().into_inner();
        crate::limits::test_cap::set(Some(8 * MIB));
        let limit = max_expanded();
        let message = crate::read_design(&bytes).unwrap_err().to_string();
        crate::limits::test_cap::set(None);
        assert!(message.contains("expanded package too large"), "{message}");
        assert!(message.contains(&crate::limits::describe(total as u64)), "{message}");
        assert!(message.contains(&crate::limits::describe(limit as u64)), "{message}");
        assert!(message.contains(crate::limits::how_to_raise()), "{message}");
    }

    /// Printable text that compresses poorly (93 characters: about 6.5 bits each). No `*`, so
    /// it never ends a STEP comment.
    pub(super) fn noise(length: usize) -> String {
        let mut state = 0x2545_f491_4f6c_dd1du64;
        (0..length)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                let c = b'!' + ((state >> 32) % 93) as u8;
                char::from(if c >= b'*' { c + 1 } else { c })
            })
            .collect()
    }

    /// A valid STEP cube, padded with a comment to `length` bytes. `noisy` padding barely
    /// compresses; otherwise it is repetitive like the text of a real large export.
    fn padded_step(length: usize, noisy: bool) -> String {
        use cad_values::Vec3;
        let cube = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let step = solidcraft_kernel::step_export(&[&cube], "padded").unwrap();
        let (head, tail) = step.split_at(step.find("DATA;").unwrap() + 5);
        let end = length - tail.len() - 2;
        let mut out = String::with_capacity(length);
        out.push_str(head);
        out.push_str("\n/*");
        if noisy {
            out.push_str(&noise(end - out.len()));
        } else {
            let mut line = 0u64;
            while out.len() + 64 < end {
                line += 1;
                out.push_str(&format!("#{line}=CARTESIAN_POINT('',({}.,{}.5,-{}.25));\n", line % 997, line % 89, line % 13));
            }
            out.extend(std::iter::repeat_n(' ', end - out.len()));
        }
        out.push_str("*/");
        out.push_str(tail);
        assert_eq!(out.len(), length);
        out
    }

    /// #3221: a STEP file larger than a design part used to import, then fail to save.
    #[test]
    fn step_over_the_part_limit_imports_saves_compressed_and_reopens() {
        let step = padded_step(crate::MAX_DESIGN_BYTES + (1 << 20), false);
        let imported = crate::step_import_feature(step.as_bytes(), "large.step").unwrap();
        drop(step);
        let mut doc = Document::new("Large import");
        doc.add_feature(imported.kind, None).unwrap();
        let bytes = write_design_container(&doc).unwrap();
        assert!(bytes.len() < crate::MAX_DESIGN_BYTES / 2, "saved {} MB", bytes.len() >> 20);
        let restored = crate::read_design(&bytes).unwrap();
        let (Some(FeatureKind::Import { step: before, .. }), Some(FeatureKind::Import { step: after, .. })) =
            (doc.features.first().map(|f| &f.kind), restored.features.first().map(|f| &f.kind))
        else {
            panic!("the reopened design lost its import");
        };
        assert!(before.len() > crate::MAX_DESIGN_BYTES && before == after, "the reopened STEP text differs");
        let reopened = crate::step_import_feature(after.as_bytes(), "large.step").unwrap();
        assert_eq!(reopened.body_names, imported.body_names);
        assert_eq!(reopened.import.bodies.len(), 1);
    }

    /// #6600: a mesh whose binary form is larger than a design file used to import, then
    /// fail to save (`mesh too large`) before compression was considered.
    #[test]
    fn mesh_larger_than_the_file_saves_compressed_and_reopens() {
        let positions: Arc<[f64]> = Arc::from([0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        let overhead = 24 + positions.len() * 8;
        let min_indices = (crate::MAX_DESIGN_BYTES - overhead) / 4 + 1;
        let indices = min_indices.div_ceil(3) * 3;
        let encoded = overhead + indices * 4;
        assert!(encoded > crate::MAX_DESIGN_BYTES && encoded <= max_mesh_part(), "encoded {encoded}");
        let mesh = MeshData {
            name: "Large".into(),
            positions: Arc::clone(&positions),
            triangles: (0..indices).map(|i| (i % 3) as u32).collect(),
            color: None,
            corner_normals: Default::default(),
            fan_diagonals: Default::default(),
        };
        let mut doc = Document::new("Large mesh");
        doc.add_feature(FeatureKind::MeshImport { file: "large.stl".into(), meshes: vec![mesh] }, None).unwrap();
        for compression in [DesignCompression::Fast, DesignCompression::Compact] {
            let bytes = write_design_container_with_compression(&doc, compression).unwrap();
            assert!(bytes.len() < crate::MAX_DESIGN_BYTES / 2, "saved {} MB", bytes.len() >> 20);
            {
                let mut archive = zip::ZipArchive::new(Cursor::new(bytes.as_slice())).unwrap();
                let index = (0..archive.len())
                    .find(|&i| archive.name_for_index(i).and_then(|name| name.ok()).is_some_and(|name| name.ends_with(".mesh")))
                    .unwrap();
                let file = archive.by_index(index).unwrap();
                assert_eq!(file.compression(), zip::CompressionMethod::Deflated);
                assert_eq!(file.size(), encoded as u64);
            }
            let restored = crate::read_design(&bytes).unwrap();
            assert_eq!(restored, doc, "{compression:?} must preserve every coordinate and triangle index");
        }
    }

    #[test]
    fn mesh_over_the_expanded_cap_is_too_large_before_it_is_encoded() {
        assert_eq!(mesh_encoded_len(0, 0), Some(24));
        let at_cap = (max_mesh_part() - 24) / 4;
        assert_eq!(mesh_encoded_len(0, at_cap), Some(max_mesh_part()));
        assert!(mesh_encoded_len(0, at_cap + 1).is_none());
        let indices = (max_mesh_part() / 4 + 3).div_ceil(3) * 3;
        assert!(mesh_encoded_len(0, indices).is_none());
        assert!(mesh_encoded_len(usize::MAX, 0).is_none());
        assert!(mesh_encoded_len(0, usize::MAX).is_none());
        assert!(mesh_encoded_len(usize::MAX, usize::MAX).is_none());
    }

    #[test]
    fn mesh_archives_keep_expansion_and_repeated_reference_limits() {
        // Change only the declared sizes in a tiny archive: admission must reject these
        // without allocating or decompressing a half-gigabyte payload.
        let entries = BTreeMap::from([("blobs/a.mesh".into(), vec![0]), ("blobs/b.mesh".into(), vec![0])]);
        let original = package(&entries);
        let headers: Vec<_> = original.windows(4).enumerate().filter_map(|(i, v)| (v == b"PK\x01\x02").then_some(i)).collect();
        assert_eq!(headers.len(), 2);
        for sizes in [[max_mesh_part() + 1, 1], [max_mesh_part(), max_mesh_part()]] {
            let mut bytes = original.clone();
            for (header, size) in headers.iter().zip(sizes) {
                bytes[header + 24..header + 28].copy_from_slice(&(size as u32).to_le_bytes());
            }
            let error = PackageReader::new(Cursor::new(bytes)).err().unwrap();
            assert!(error.to_string().contains("expanded package too large"), "{error}");
        }
        let mut doc = Document::new("Mesh budget");
        doc.add_feature(FeatureKind::MeshImport { file: "triangle.stl".into(), meshes: vec![mesh()] }, None).unwrap();
        let bytes = write_design_container(&doc).unwrap();
        let entries = parts(&bytes);
        let metadata: Value = serde_json::from_slice(&entries["document.json"]).unwrap();
        let reference = &metadata["features"][0]["meshes"][0];
        let mut reader = PackageReader::new(Cursor::new(&bytes)).unwrap();
        let length = reader.blob(reference, "mesh_blob", "mesh").unwrap().len();
        reader.hydrated = max_expanded() - length;
        assert!(reader.blob(reference, "mesh_blob", "mesh").is_ok());
        assert!(reader.blob(reference, "mesh_blob", "mesh").unwrap_err().to_string().contains("resolved payloads too large"));
    }

    /// #19988: one save's level is the save's own, else the design's, else the preference, else
    /// the default; a level out of range is passed over.
    #[test]
    fn a_saves_level_is_its_own_then_the_designs_then_the_preference_then_the_default() {
        assert_eq!(saved_model_level(Some(2), Some(4), Some(9)), 2, "the save's own level wins");
        assert_eq!(saved_model_level(None, Some(4), Some(9)), 4, "then the design's");
        assert_eq!(saved_model_level(None, None, Some(9)), 9, "then the preference");
        assert_eq!(i64::from(saved_model_level(None, None, None)), SAVED_MODEL_LEVEL, "then the default");
        assert_eq!(saved_model_level(Some(0), Some(10), Some(3)), 3, "a level out of range names nothing");
        assert_eq!(i64::from(saved_model_level(Some(200), Some(0), Some(77))), SAVED_MODEL_LEVEL);
        for level in SAVED_MODEL_LEVELS {
            assert_eq!(saved_model_level(Some(level), None, None), level);
        }
    }

    /// A saved model large enough to be deflated on several threads is one Deflate entry like any
    /// other, as long as the budget check counted, and reads back as it was.
    #[test]
    fn a_large_saved_model_deflated_in_pieces_reads_back() {
        let mut model = native_geometry();
        let name: String = (0..9u32 << 20).map(|i| char::from(b'a' + (i.wrapping_mul(2_654_435_761) >> 28) as u8)).collect();
        model.records["model_bodies"][0]["name"] = json!(name);
        let bytes = write_design_container_with_cache(&document(), DesignCompression::Fast, None, Some(&model)).unwrap();
        let [manifest, _] = native_cache::ENTRIES;
        let raw = parts(&bytes);
        assert!(deflate::in_pieces(raw[manifest].len()), "the manifest holds the long name");
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes.as_slice())).unwrap();
        let entry = archive.by_name(manifest).unwrap();
        assert_eq!(entry.compression(), zip::CompressionMethod::Deflated);
        assert_eq!(entry.compressed_size(), native_cache::deflated_len(&raw[manifest], manifest).unwrap() as u64);
        drop(entry);
        let back = DesignContainerReader::new(Cursor::new(&bytes)).unwrap().geometry().unwrap();
        assert_eq!(back.records["model_bodies"][0]["name"], json!(name));
        assert_eq!(back.bodies.len(), model.bodies.len());
    }

    /// The saved model is deflated at [`SAVED_MODEL_LEVEL`] by a plain save and a compact one
    /// alike, smaller than level 1 left it, and reads back as the same bodies (#19988).
    #[test]
    fn the_saved_model_is_deflated_at_its_own_level_under_either_policy() {
        use std::io::Write as _;
        let deflated = |bytes: &[u8], level: u32| {
            let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(level));
            encoder.write_all(bytes).unwrap();
            encoder.finish().unwrap().len() as u64
        };
        let boxes = (1..=24)
            .map(|i| solidcraft_kernel::box_solid(cad_values::Vec3::ZERO, cad_values::Vec3::new(10. + f64::from(i), 20., 30.)).unwrap())
            .collect::<Vec<_>>();
        let model = saved_model(boxes);
        let doc = document();
        for policy in [DesignCompression::Fast, DesignCompression::Compact] {
            let bytes = write_design_container_with_cache(&doc, policy, None, Some(&model)).unwrap();
            let raw = parts(&bytes);
            let mut archive = zip::ZipArchive::new(Cursor::new(bytes.as_slice())).unwrap();
            for name in native_cache::ENTRIES {
                let entry = archive.by_name(name).unwrap();
                assert_eq!(entry.compression(), zip::CompressionMethod::Deflated, "{name} under {policy:?}");
                assert_eq!(entry.compressed_size(), deflated(&raw[name], SAVED_MODEL_LEVEL as u32), "{name} under {policy:?}");
            }
            let bodies = archive.by_name("cache/bodies.bin").unwrap().compressed_size();
            assert!(bodies < deflated(&raw["cache/bodies.bin"], 1), "level 1 left the bodies no larger under {policy:?}");
            assert_eq!(read_design_geometry(&bytes).unwrap().bodies.len(), 24);
        }
        // A save asked for a level writes the saved model at it, and only that save.
        let size = |bytes: &[u8]| zip::ZipArchive::new(Cursor::new(bytes)).unwrap().by_name("cache/bodies.bin").unwrap().compressed_size();
        let write = || write_design_container_with_cache(&doc, DesignCompression::Fast, None, Some(&model)).unwrap();
        let raw = parts(&write())["cache/bodies.bin"].clone();
        for level in [1, 4, 9] {
            let bytes = with_saved_model_level(Some(level), write);
            assert_eq!(size(&bytes), deflated(&raw, u32::from(level)), "level {level}");
            assert_eq!(read_design_geometry(&bytes).unwrap().bodies.len(), 24, "level {level}");
        }
        assert_eq!(size(&with_saved_model_level(Some(0), write)), deflated(&raw, 1), "a level under the range is level 1");
        assert_eq!(size(&with_saved_model_level(Some(200), write)), deflated(&raw, 9), "a level over the range is level 9");
        assert_eq!(size(&with_saved_model_level(None, write)), deflated(&raw, SAVED_MODEL_LEVEL as u32));
        assert_eq!(size(&write()), deflated(&raw, SAVED_MODEL_LEVEL as u32), "the level asked for ends with its save");
        // A design with a level of its own is written at it by the writer itself, and a level the
        // save was asked for wins over it.
        let mut own = doc.clone();
        own.metadata.set(solidcraft_doc::metadata::Owner::Design, solidcraft_doc::metadata::CACHE_LEVEL, serde_json::json!(1)).unwrap();
        let write_own = || write_design_container_with_cache(&own, DesignCompression::Fast, None, Some(&model)).unwrap();
        let raw_own = parts(&write_own())["cache/bodies.bin"].clone();
        assert_eq!(size(&write_own()), deflated(&raw_own, 1), "the design's own level");
        assert_eq!(size(&with_saved_model_level(Some(9), write_own)), deflated(&raw_own, 9), "the level asked for wins");
        assert_eq!(size(&write()), deflated(&raw, SAVED_MODEL_LEVEL as u32), "another design is not touched by it");
    }

    #[test]
    fn smaller_meshes_keep_the_compression_policy_and_older_designs_reopen() {
        let mut doc = Document::new("Small mesh");
        doc.add_feature(FeatureKind::MeshImport { file: "triangle.stl".into(), meshes: vec![mesh()] }, None).unwrap();
        for (policy, method) in
            [(DesignCompression::Fast, zip::CompressionMethod::Stored), (DesignCompression::Compact, zip::CompressionMethod::Deflated)]
        {
            let bytes = write_design_container_with_compression(&doc, policy).unwrap();
            let mut entries = parts(&bytes);
            let mut metadata: Value = serde_json::from_slice(&entries["document.json"]).unwrap();
            assert_eq!(metadata["format"], solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT));
            let blob = metadata["features"][0]["meshes"][0]["mesh_blob"].as_str().unwrap();
            let mut archive = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
            assert_eq!(archive.by_name(blob).unwrap().compression(), method);
            // Format 36 is the last release before large mesh blobs. Its payload needs no
            // migration, in either stored or compressed form.
            metadata["format"] = json!("solidcraft/36");
            metadata.as_object_mut().unwrap().remove("format_pending");
            entries.insert("document.json".into(), serde_json::to_vec(&metadata).unwrap());
            let mut legacy = zip::ZipWriter::new(Cursor::new(Vec::new()));
            for (name, data) in entries {
                legacy.start_file(name, zip::write::SimpleFileOptions::default().compression_method(method)).unwrap();
                legacy.write_all(&data).unwrap();
            }
            // Its features keep the order of the pieces they split bodies into (#21552).
            let mut upgraded = doc.clone();
            upgraded.features.iter_mut().for_each(|f| f.least_face_piece_order = true);
            assert_eq!(crate::read_design(&legacy.finish().unwrap().into_inner()).unwrap(), upgraded);
        }
    }

    /// #24539: a large mesh is deflated by a Fast save too, so a design that links a part placed
    /// many times does not keep every placement's mesh uncompressed. It reopens unchanged.
    #[test]
    fn a_fast_save_deflates_a_large_mesh_and_it_reopens() {
        let side = 200u32;
        let positions: Vec<f64> = (0..side * side)
            .flat_map(|i| {
                let (x, y) = (f64::from(i % side), f64::from(i / side));
                [x * 0.5, y * 0.5, f64::from((i % side) * (i / side) % 97) * 0.01]
            })
            .collect();
        let triangles: Vec<u32> = (0..side - 1)
            .flat_map(|y| (0..side - 1).map(move |x| y * side + x))
            .flat_map(|v| [v, v + 1, v + side, v + 1, v + side + 1, v + side])
            .collect();
        let large = MeshData { name: "Heightfield".into(), positions: positions.into(), triangles: triangles.into(), ..mesh() };
        let encoded = encode_mesh(&large).unwrap().len();
        assert!(encoded > FAST_MESH_DEFLATE_BYTES && encoded <= max_part(), "encoded {encoded}");
        let mut doc = Document::new("Large mesh");
        doc.add_feature(FeatureKind::MeshImport { file: "heightfield.stl".into(), meshes: vec![large] }, None).unwrap();
        let bytes = write_design_container_with_compression(&doc, DesignCompression::Fast).unwrap();
        {
            let metadata: Value = serde_json::from_slice(&parts(&bytes)["document.json"]).unwrap();
            let blob = metadata["features"][0]["meshes"][0]["mesh_blob"].as_str().unwrap();
            let mut archive = zip::ZipArchive::new(Cursor::new(bytes.as_slice())).unwrap();
            let entry = archive.by_name(blob).unwrap();
            assert_eq!(entry.compression(), zip::CompressionMethod::Deflated);
            assert_eq!(entry.size(), encoded as u64);
            assert!(entry.compressed_size() < entry.size() / 2, "{} of {} bytes", entry.compressed_size(), entry.size());
        }
        assert_eq!(crate::read_design(&bytes).unwrap(), doc);
    }

    /// #2721: the limit of a file being imported is the limit of its format, not the design
    /// file's. A STEP within the import limit (512 MB) is not refused by the design limit
    /// (256 MB): that one applies to the design that is saved, which refuses it there.
    #[test]
    fn a_step_within_the_import_limit_is_not_refused_by_the_design_limit() {
        let step = padded_step(500 << 20, true);
        assert!(step.len() <= crate::MAX_STEP_BYTES, "the STEP is within the import limit");
        check_step_importable(&step).unwrap_or_else(|e| panic!("a STEP within the import limit is refused: {e}"));
    }

    #[test]
    fn designs_with_uncompressed_step_sources_still_open() {
        // Saves before #3221 stored the STEP source without compression.
        let doc = document();
        let entries = parts(&write_design_container(&doc).unwrap());
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in &entries {
            let method = if name.ends_with(".step") { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated };
            zip.start_file(name, zip::write::SimpleFileOptions::default().compression_method(method)).unwrap();
            zip.write_all(bytes).unwrap();
        }
        let old = zip.finish().unwrap().into_inner();
        assert!(old.windows(13).any(|v| v == b"ISO-10303-21;"));
        assert_eq!(crate::read_design(&old).unwrap(), doc);
    }

    #[test]
    fn decompression_bomb_is_refused_without_expanding_it() {
        // 64 MiB that deflate to a few hundred kilobytes, declared as a 1 KiB STEP source.
        let mut doc = Document::new("Bomb");
        let step = format!("ISO-10303-21;{}", " ".repeat(64 << 20));
        doc.add_feature(
            FeatureKind::Import {
                file: "bomb.step".into(),
                step: step.into(),
                components: Vec::new(),
                skip: Vec::new(),
                records: None,
                body_index: None,
            },
            None,
        )
        .unwrap();
        let honest = write_design_container(&doc).unwrap();
        assert!(honest.len() < 1 << 20);
        let central = honest.windows(4).position(|v| v == b"PK\x01\x02").unwrap();
        let mut bomb = honest.clone();
        // The STEP source is the first part: its local header is at 0.
        bomb[22..26].copy_from_slice(&1024u32.to_le_bytes());
        bomb[central + 24..central + 28].copy_from_slice(&1024u32.to_le_bytes());
        let message = crate::read_design(&bomb).unwrap_err().to_string();
        assert!(message.contains("declared uncompressed size") || message.contains("length mismatch"), "{message}");
        // An honest declaration over the limit is refused before the part is read at all.
        let mut over = honest;
        over[central + 24..central + 28].copy_from_slice(&((max_step_part() + 1) as u32).to_le_bytes());
        assert!(crate::read_design(&over).unwrap_err().to_string().contains("expanded package too large"));
    }

    #[test]
    fn rejects_invalid_references_and_repeated_payload_expansion() {
        let bytes = write_design_container(&document()).unwrap();
        let mut entries = parts(&bytes);
        let mut metadata: Value = serde_json::from_slice(&entries["document.json"]).unwrap();
        let reference = metadata["features"][0].clone();
        let mut reader = PackageReader::new(Cursor::new(&bytes)).unwrap();
        reader.hydrated = max_expanded();
        assert!(reader.blob(&reference, "step_blob", "step").unwrap_err().to_string().contains("resolved payloads too large"));
        for name in ["../escape.step", "blobs/not-a-hash.step", "blobs/00.png"] {
            metadata["features"][0]["step_blob"] = json!(name);
            entries.insert("document.json".into(), serde_json::to_vec(&metadata).unwrap());
            assert!(crate::read_design(&package(&entries)).is_err());
        }
    }

    #[test]
    fn deterministic_archive_mutations_never_panic() {
        let preview = DesignPreview { meshes: vec![mesh()], ..Default::default() };
        let bytes = write_design_container_with_preview(&document(), DesignCompression::Fast, Some(&preview)).unwrap();
        assert!(read_design_preview(&bytes).is_some());
        for end in 0..bytes.len() {
            assert!(
                std::panic::catch_unwind(|| {
                    let _ = crate::read_design(&bytes[..end]);
                    let _ = read_design_preview(&bytes[..end]);
                    if let Ok(mut reader) = DesignContainerReader::new(Cursor::new(&bytes[..end])) {
                        let _ = reader.preview();
                        let _ = reader.read_document();
                    }
                })
                .is_ok(),
                "truncated at {end}"
            );
        }
        let mut seed = 0x303_u64;
        for _ in 0..512 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let mut changed = bytes.clone();
            let index = seed as usize % changed.len();
            changed[index] ^= (seed >> 32) as u8 | 1;
            assert!(
                std::panic::catch_unwind(|| {
                    let _ = crate::read_design(&changed);
                    let _ = read_design_preview(&changed);
                    if let Ok(mut reader) = DesignContainerReader::new(Cursor::new(&changed)) {
                        let _ = reader.preview();
                        let _ = reader.read_document();
                    }
                })
                .is_ok()
            );
        }
    }

    #[test]
    fn a_route_is_saved_without_joints_or_other_assembly_records() {
        use cad_values::Vec3;
        use solidcraft_doc::routes::{CableRoute, RouteAnchor};

        let mut doc = Document::new("Static cable");
        let id = doc.allocate_id().unwrap();
        let anchor = |point| RouteAnchor {
            occurrence: vec![],
            component: 0,
            point,
            radius: None,
            round: false,
            direction: None,
            slides: false,
            normal: None,
            sources: vec![],
        };
        doc.cable_routes.push(CableRoute {
            id,
            name: "Cable".into(),
            anchors: vec![anchor(Vec3::ZERO), anchor(Vec3::new(25.0, 0.0, 0.0))],
            from: None,
            od: Some(3.0),
            min_bend_radius: None,
            lengths: None,
            section: None,
            support: None,
            accepted: None,
        });
        let plain = crate::write_design(&doc).unwrap();
        let raw: serde_json::Value = serde_json::from_slice(&plain).unwrap();
        assert!(raw.get("assembly").is_none(), "routes do not need a joint record");
        assert!(raw["cable_routes"].is_array(), "older readers keep the independent field");
        assert!(raw["cable_routes"][0].get("min_bend_radius").is_none());
        assert!(raw["cable_routes"][0].get("from").is_none(), "standalone route omits `from`");
        for bytes in [plain, write_design_container(&doc).unwrap()] {
            let reopened = crate::read_design(&bytes).unwrap();
            assert_eq!(reopened.cable_routes, doc.cable_routes);
        }

        // The older reader knows no routes and writes no `assembly` until the first origin
        // is added. If it had to keep the whole unknown `assembly` object, its edit would
        // replace that object and lose the routes.
        let mut old = serde_json::to_value(Document::new("Static cable")).unwrap();
        let format = solidcraft_doc::format::FORMAT;
        let mut keep = solidcraft_doc::newer_file::newer_file(&solidcraft_doc::format::Newer {
            format,
            reads_up_to: format - 1,
            unknown_changes: vec!["assembly-routes".into()],
        });
        keep.compare(&raw, &old, "newer_file_feature", &[]);
        old["assembly"] = serde_json::json!({"origins": [{"name": "First origin", "origin": {
            "occurrence": 0, "snap": {"type": "point", "point": [0, 0, 5], "z": [0, 0, 1]}
        }}]});
        assert!(keep.restore_into(&mut old).is_empty());
        assert_eq!(old["cable_routes"], raw["cable_routes"]);
        let edited = crate::read_design(&serde_json::to_vec(&old).unwrap()).unwrap();
        assert_eq!(edited.cable_routes, doc.cable_routes);
        assert_eq!(edited.assembly.origins[0].name, "First origin");

        // A reader that knows routes but not bend targets keeps the field on the same route
        // even through a rename. Both containers also preserve a target in a current design.
        doc.cable_routes[0].min_bend_radius = Some(12.5);
        let plain = crate::write_design(&doc).unwrap();
        let newer: serde_json::Value = serde_json::from_slice(&plain).unwrap();
        for bytes in [plain, write_design_container(&doc).unwrap()] {
            assert_eq!(crate::read_design(&bytes).unwrap().cable_routes, doc.cable_routes);
        }
        let mut keep = solidcraft_doc::newer_file::newer_file(&solidcraft_doc::format::Newer {
            format,
            reads_up_to: format - 1,
            unknown_changes: vec!["route-min-bend-radius".into()],
        });
        keep.compare(&newer, &raw, "newer_file_feature", &[]);
        let mut old = raw;
        old["cable_routes"][0]["name"] = json!("Renamed");
        assert!(keep.restore_into(&mut old).is_empty());
        assert_eq!(old["cable_routes"][0]["min_bend_radius"], 12.5);
        assert_eq!(old["cable_routes"][0]["name"], "Renamed");

        // The restored minimum is inspection data, not an input to the cable's body.
        let mut restored = crate::read_design(&serde_json::to_vec(&old).unwrap()).unwrap();
        restored.add_feature(FeatureKind::CableBody { route: id, corner_radius: None }, None).unwrap();
        let mut edit = restored.clone();
        edit.cable_routes[0].min_bend_radius = None;
        assert!(restored.differs_only_in_routes(&edit));
        edit.cable_routes[0].od = Some(4.0);
        assert!(restored.cable_body_reads_changed_route(&edit));
    }

    #[test]
    fn a_cable_installation_keeps_its_first_part_axes_but_never_guesses_old_ones() {
        use cad_values::Vec3;

        let mut doc = Document::new("Installed cable");
        let id = doc.allocate_id().unwrap();
        let mut raw: Value = serde_json::from_slice(&crate::write_design(&doc).unwrap()).unwrap();
        let ends = [Vec3::new(2.0, 3.0, 4.0), Vec3::new(2.0, 23.0, 4.0)];
        raw["cable_routes"] = json!([{
            "id": id, "name": "Cable", "lengths": [20],
            "anchors": ends.map(|point| json!({"occurrence": [], "component": 0, "point": point})),
            "accepted": {"anchors": ends, "spans": [{"length_mm": 20, "points": ends}]}
        }]);
        let read = |value: &Value| crate::read_design(&serde_json::to_vec(value).unwrap());
        let old = read(&raw).unwrap();
        let mut older: Value = serde_json::from_slice(&crate::write_design(&old).unwrap()).unwrap();
        assert!(older["cable_routes"][0]["accepted"].get("first_axes").is_none());

        let axes = json!([Vec3::Y, -Vec3::X]);
        raw["cable_routes"][0]["accepted"]["first_axes"] = axes.clone();
        let with_axes = read(&raw).unwrap();
        for bytes in [crate::write_design(&with_axes).unwrap(), write_design_container(&with_axes).unwrap()] {
            let reopened = crate::read_design(&bytes).unwrap();
            let installation = serde_json::to_value(&reopened.cable_routes[0].accepted).unwrap();
            assert_eq!(installation["first_axes"], axes);
            assert_eq!(installation["anchors"], json!(ends));
            assert_eq!(installation["spans"][0]["points"], json!(ends));
        }
        // A reader that knows the installation but not its axes keeps them on a rename.
        let format = solidcraft_doc::format::FORMAT;
        let mut keep = solidcraft_doc::newer_file::newer_file(&solidcraft_doc::format::Newer {
            format,
            reads_up_to: format - 1,
            unknown_changes: vec!["route-installation-frame".into()],
        });
        keep.compare(&raw, &older, "newer_file_feature", &[]);
        older["cable_routes"][0]["name"] = json!("Renamed");
        assert!(keep.restore_into(&mut older).is_empty());
        assert_eq!(older["cable_routes"][0]["accepted"]["first_axes"], axes);

        for bad in [[Vec3::X, Vec3::X], [Vec3::X, Vec3::ZERO], [Vec3::X, Vec3::Y * 2.0]] {
            raw["cable_routes"][0]["accepted"]["first_axes"] = json!(bad);
            assert!(read(&raw).is_err(), "not a rotation: {bad:?}");
        }
        raw["cable_routes"][0]["accepted"]["first_axes"] = axes;
        raw["cable_routes"][0]["accepted"]["anchors"] = json!([]);
        assert!(read(&raw).is_err(), "the installation has no frame origin");
    }

    #[test]
    fn a_branched_route_round_trips_through_json_and_container() {
        use cad_values::Vec3;
        use solidcraft_doc::routes::{CableRoute, RouteAnchor, RouteBranch};

        let mut doc = Document::new("Y-Harness");
        let trunk_id = doc.allocate_id().unwrap();
        let branch_id = doc.allocate_id().unwrap();
        let anchor = |point| RouteAnchor {
            occurrence: vec![],
            component: 0,
            point,
            radius: None,
            round: false,
            direction: None,
            slides: false,
            normal: None,
            sources: vec![],
        };
        doc.cable_routes.push(CableRoute {
            id: trunk_id,
            name: "Trunk".into(),
            anchors: vec![anchor(Vec3::ZERO), anchor(Vec3::new(120.0, 0.0, 0.0))],
            from: None,
            od: Some(4.0),
            min_bend_radius: None,
            lengths: None,
            section: None,
            support: None,
            accepted: None,
        });
        doc.cable_routes.push(CableRoute {
            id: branch_id,
            name: "Branch".into(),
            anchors: vec![anchor(Vec3::new(120.0, 60.0, 0.0))],
            from: Some(RouteBranch { route: trunk_id, anchor: 1 }),
            od: Some(4.0),
            min_bend_radius: None,
            lengths: None,
            section: None,
            support: None,
            accepted: None,
        });
        let plain = crate::write_design(&doc).unwrap();
        let raw: serde_json::Value = serde_json::from_slice(&plain).unwrap();
        assert!(raw["cable_routes"][0].get("from").is_none());
        assert_eq!(raw["cable_routes"][1]["from"], serde_json::json!({"route": trunk_id, "anchor": 1}));
        for bytes in [plain, write_design_container(&doc).unwrap()] {
            let reopened = crate::read_design(&bytes).unwrap();
            assert_eq!(reopened.cable_routes, doc.cable_routes);
        }
    }

    #[test]
    fn saved_sections_round_trip_and_an_old_design_has_none() {
        use cad_values::Vec3;
        let mut doc = Document::new("Sections");
        assert!(!String::from_utf8_lossy(&crate::write_design(&doc).unwrap()).contains("saved_sections"), "none saved, nothing written");
        let plane = solidcraft_doc::SavedSectionPlane {
            attachment: None,
            id: 1,
            origin: Vec3::new(0.0, 15.0, 0.0),
            normal: Vec3::Y,
            hidden: false,
            slice: None,
        };
        doc.saved_sections.push(solidcraft_doc::SavedSection { id: 0, name: "Wall".into(), planes: vec![plane.clone()], hatch: true });
        doc.saved_sections.push(solidcraft_doc::SavedSection {
            id: 0,
            name: "Hidden".into(),
            planes: vec![solidcraft_doc::SavedSectionPlane { hidden: true, ..plane }],
            hatch: false,
        });
        let back = crate::read_design(&crate::write_design(&doc).unwrap()).unwrap();
        assert_eq!(back.saved_sections, doc.saved_sections);
        assert_eq!(crate::read_design(&write_design_container(&doc).unwrap()).unwrap().saved_sections, doc.saved_sections);
        // A design written before sections could be saved opens with none.
        let old = Document::new("Old");
        assert!(crate::read_design(&crate::write_design(&old).unwrap()).unwrap().saved_sections.is_empty());
    }

    /// A Remove that opening a design added stays marked through a save, also once the bodies it
    /// takes away changed after the open: its mark is saved with the bodies it has then (#38071).
    #[test]
    fn a_remove_the_open_added_stays_marked_through_saves_with_the_bodies_it_has_then() {
        let mut doc = Document::new("Kept");
        let id = doc.add_remove_for_open(vec!["Block".into()], "Remove Block").unwrap();
        for more in [None, Some("Block (2)")] {
            if let (Some(name), Some(FeatureKind::Remove { bodies, .. })) = (more, doc.feature_mut(id).map(|f| &mut f.kind)) {
                bodies.push(name.into());
            }
            for bytes in [write_design_container(&doc).unwrap(), crate::write_design(&doc).unwrap()] {
                let opened = crate::read_design(&bytes).unwrap();
                assert!(opened.features[0].added_by_open.is_some(), "{more:?}: {:?}", opened.features[0]);
                assert_eq!(opened, doc);
            }
            doc = crate::read_design(&write_design_container(&doc).unwrap()).unwrap();
        }
    }

    #[test]
    fn metadata_round_trip_preserves_new_and_existing_fields() {
        let mut doc = Document::new("Empty");
        doc.units = "in".into();
        doc.named_views.push(solidcraft_doc::NamedView { name: "View".into(), ..Default::default() });
        doc.param_comments.insert("test".into(), "metadata".into());
        let setup = solidcraft_doc::render_settings::RenderSetup { exposure_ev: 1.5, ..Default::default() };
        std::sync::Arc::make_mut(&mut doc.render).setups.insert("Studio".into(), setup);
        // Design properties and other tools' data (#1015), kept as they are in both forms.
        doc.metadata = serde_json::from_value(json!({
            "author": 42,
            "revision": "B",
            "com.acme.description": {"shop_id": 88123, "list": [1, 2.5, null, true, "x", {"deep": []}]},
        }))
        .unwrap();
        let expected = crate::read_design(&crate::write_design(&doc).unwrap()).unwrap();
        assert_eq!(expected, doc);
        assert_eq!(crate::read_design(&write_design_container(&doc).unwrap()).unwrap(), expected);
    }

    #[test]
    fn portable_numerical_render_jobs_survive_json_and_design_container_reopen() {
        let mut doc = document();
        let before = doc.clone();
        doc.render = std::sync::Arc::new(serde_json::from_value(json!({"setups":{
            "CPU":{"exposure_ev":1.25,"job":{"method":"cpu_raytrace","options":{"primary_samples":4,"lights":[],"shadows":false,
                "area_lights":[{"center_mm":[0,0,20],"edge_u_mm":[10,0,0],"edge_v_mm":[0,-10,0],"color":[0.4,0.6,1],"intensity":2}],"area_samples":16,"seed":123}}},
            "GPU":{"exposure_ev":-1.5,"job":{"method":"gpu_path","transparent_background":true,"options":{"samples":91,"max_depth":11,"seed":456,
                "tone_map":"aces_fitted","denoise":true,"lighting":{"environment":[0,0,0],"area_lights":[]},
                "environment":{"kind":"sky","rotation_rad":0.25,"intensity":0.5,"gradient":{"zenith":[0.4,0.2,0.1],"horizon":[0.7,0.6,0.3],"ground":[0.2,0.1,0.05]}}}}}
        }})).unwrap());
        assert!(doc.differs_only_in_render(&before));
        // A plain JSON design holds no images: the same design without its canvas goes that way.
        for (doc, bytes) in
            [(without_images(&doc), crate::write_design(&without_images(&doc)).unwrap()), (doc.clone(), write_design_container(&doc).unwrap())]
        {
            let reopened = crate::read_design(&bytes).unwrap();
            assert_eq!(reopened, doc);
            assert_eq!(reopened.render, doc.render);
        }
    }

    #[test]
    fn embedded_hdr_is_one_required_blob_shared_by_cpu_gpu_and_strictly_hydrated() {
        use solidcraft_doc::{render_resources::HdrResource, render_settings::RenderSettings};
        let mut source = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\nPRIMARIES=0.64 0.33 0.30 0.60 0.15 0.06 0.3127 0.3290\n\n-Y 2 +X 4\n".to_vec();
        for _ in 0..8 {
            source.extend_from_slice(&[128, 64, 32, 129]);
        }
        let resource = HdrResource::new(source.clone()).unwrap();
        let id = resource.id().to_string();
        let mut render = RenderSettings::default();
        render.resources.insert(resource).unwrap();
        for (name, job) in [
            ("CPU", json!({"method":"cpu_raytrace","options":{"lights":[],"hdr":{"resource":id,"rotation_rad":0.75,"intensity":2,"samples":64}}})),
            (
                "GPU",
                json!({"method":"gpu_path","options":{"samples":37,"hdr":{"resource":id,"rotation_rad":-0.25,"intensity":1,"assume_linear_srgb":false}}}),
            ),
        ] {
            render.setups.insert(name.into(), serde_json::from_value(json!({"exposure_ev":1.25,"job":job})).unwrap());
        }
        let mut doc = document();
        doc.render = Arc::new(render);
        let bytes = write_design_container(&doc).unwrap();
        assert_eq!(crate::read_design(&bytes).unwrap(), doc);
        // A plain JSON design can't hold the file: saving one is refused, naming it.
        assert!(crate::write_design(&without_images(&doc)).unwrap_err().to_string().contains("render environments and textures"));
        let original = parts(&bytes);
        let blob = format!("blobs/{id}.hdr");
        assert_eq!(original.keys().filter(|name| name.ends_with(".hdr")).count(), 1);
        assert_eq!(original[&blob], source);
        let metadata: Value = serde_json::from_slice(&original["document.json"]).unwrap();
        assert_eq!(metadata["render"]["resources"][&id], json!({"kind":"radiance_hdr","data":"","hdr_blob":blob}));
        assert!(Document::from_json(&metadata.to_string()).is_err(), "container metadata is not standalone JSON");
        let mut missing = original.clone();
        missing.remove(&blob);
        assert!(crate::read_design(&package(&missing)).unwrap_err().to_string().contains("required part"));
        let mut corrupt = original.clone();
        corrupt.get_mut(&blob).unwrap()[0] ^= 1;
        assert!(crate::read_design(&package(&corrupt)).unwrap_err().to_string().contains("hash mismatch"));
        for (field, value) in
            [("kind", json!("png")), ("data", json!("AAAA")), ("path", json!("original.hdr")), ("hdr_blob", json!(format!("blobs/{id}.png")))]
        {
            let mut entries = original.clone();
            let mut altered = metadata.clone();
            altered["render"]["resources"][&id][field] = value;
            entries.insert("document.json".into(), serde_json::to_vec(&altered).unwrap());
            assert!(crate::read_design(&package(&entries)).is_err(), "{field}");
        }
        let mut entries = original.clone();
        let mut altered = metadata.clone();
        let value = altered["render"]["resources"].as_object_mut().unwrap().remove(&id).unwrap();
        altered["render"]["resources"]["0".repeat(64)] = value;
        entries.insert("document.json".into(), serde_json::to_vec(&altered).unwrap());
        assert!(crate::read_design(&package(&entries)).unwrap_err().to_string().contains("resource key"));
        let entry = &metadata["render"]["resources"][&id];
        let duplicate = format!("{{\"render\":{{\"resources\":{{\"{id}\":{entry},\"{id}\":{entry}}}}}}}");
        entries.insert("document.json".into(), duplicate.into_bytes());
        assert!(crate::read_design(&package(&entries)).unwrap_err().to_string().contains("duplicate"));
    }

    /// A newer build's file whose render section this build can't read keeps that section as it
    /// came, and with it the HDR and texture parts it names: saved again, the parts are the same bytes
    /// and the section still names them. Nothing is dropped on save.
    #[test]
    fn a_newer_files_unread_render_section_keeps_its_hdr_and_texture_parts() {
        use solidcraft_doc::render_resources::HdrResource;
        use solidcraft_doc::render_texture_resources::{TextureProvenance, TextureResource};
        let mut hdr = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\nPRIMARIES=0.64 0.33 0.30 0.60 0.15 0.06 0.3127 0.3290\n\n-Y 2 +X 4\n".to_vec();
        for _ in 0..8 {
            hdr.extend_from_slice(&[128, 64, 32, 129]);
        }
        let texture = solidcraft_doc::SURF_027_BASE_COLOR.to_vec();
        let provenance = TextureProvenance {
            author: "Original SolidCraft test".into(),
            source: "original bundled diagnostic".into(),
            license: "MIT OR Apache-2.0".into(),
        };
        let mut doc = document();
        let render = Arc::make_mut(&mut doc.render);
        let hdr_id = render.resources.insert(HdrResource::new(hdr.clone()).unwrap()).unwrap();
        let texture_id = render.texture_resources.insert(TextureResource::new(texture.clone(), provenance).unwrap()).unwrap();
        let mut entries = parts(&write_design_container(&doc).unwrap());
        let (hdr_part, texture_part) = (format!("blobs/{hdr_id}.hdr"), format!("blobs/{texture_id}.texture"));
        assert_eq!((&entries[&hdr_part], &entries[&texture_part]), (&hdr, &texture));
        // A newer build saved it with a render setup this build can't read.
        let mut metadata: Value = serde_json::from_slice(&entries["document.json"]).unwrap();
        metadata["format"] = json!(solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT + 1));
        metadata["render"]["setups"] = json!({"Future": {"job": {"method": "a_future_renderer"}}});
        let section = metadata["render"].clone();
        entries.insert("document.json".into(), serde_json::to_vec(&metadata).unwrap());

        let opened = crate::read_design(&package(&entries)).unwrap();
        assert!(opened.newer_file.is_some());
        let resaved = parts(&write_design_container(&opened).unwrap());
        assert_eq!(resaved.get(&hdr_part), Some(&hdr), "the HDR's bytes survive the save");
        assert_eq!(resaved.get(&texture_part), Some(&texture), "the texture's bytes survive the save");
        let again: Value = serde_json::from_slice(&resaved["document.json"]).unwrap();
        assert_eq!(again["render"], section, "the section comes back as it came, naming its parts");
        // And it opens again with them.
        crate::read_design(&package(&resaved)).unwrap();
    }

    #[test]
    fn embedded_texture_container_keeps_exact_blobs_provenance_and_offline_bindings() {
        use solidcraft_doc::{
            render_settings::{GpuJob, RenderJob, RenderSetup},
            render_surface::{EmbeddedSurfaceKind, EmbeddedSurfaceSource, RenderBodyTarget, SavedSurface, SurfaceSource},
            render_texture_resources::{TextureProvenance, TextureResource},
        };
        let source = solidcraft_doc::SURF_027_BASE_COLOR.to_vec();
        let resource = TextureResource::new(
            source.clone(),
            TextureProvenance {
                author: "Original SolidCraft test".into(),
                source: "original bundled diagnostic".into(),
                license: "MIT OR Apache-2.0".into(),
            },
        )
        .unwrap();
        let id = resource.id();
        let mut doc = document();
        let render = Arc::make_mut(&mut doc.render);
        render.texture_resources.insert(resource).unwrap();
        let mut setup = RenderSetup {
            job: Some(RenderJob::GpuPath { transparent_background: false, options: Box::new(GpuJob::default()) }),
            ..Default::default()
        };
        setup
            .surfaces
            .set(
                SavedSurface {
                    target: RenderBodyTarget { definition: "Wood".into(), feature: 7, component: 0, occurrence_path: vec![] },
                    source: SurfaceSource::Embedded(EmbeddedSurfaceSource {
                        kind: EmbeddedSurfaceKind::Embedded,
                        base_color: Some(id),
                        normal_open_gl: None,
                        roughness: Some(id),
                        metallic: None,
                        flip_v: true,
                    }),
                    local_frame: serde_json::from_value(serde_json::json!({"origin":[0.,0.,0.],"u":[240.,0.,0.],"v":[0.,480.,0.]})).unwrap(),
                    normal_strength: 0.75,
                },
                false,
            )
            .unwrap();
        render.setups.insert("Wood".into(), setup);
        let bytes = write_design_container(&doc).unwrap();
        assert_eq!(crate::read_design(&bytes).unwrap(), doc);
        // A plain JSON design can't hold the file: saving one is refused, naming it.
        assert!(crate::write_design(&without_images(&doc)).unwrap_err().to_string().contains("render environments and textures"));
        let original = parts(&bytes);
        let blob = format!("blobs/{id}.texture");
        assert_eq!(original.keys().filter(|name| name.ends_with(".texture")).count(), 1);
        assert_eq!(original[&blob], source);
        let metadata: Value = serde_json::from_slice(&original["document.json"]).unwrap();
        let entry = &metadata["render"]["texture_resources"][id.to_string()];
        assert_eq!(entry["data"], "");
        assert_eq!(entry["texture_blob"], blob);
        assert_eq!(entry["provenance"]["author"], "Original SolidCraft test");
        assert!(Document::from_json(&metadata.to_string()).is_err());
        let mut missing = original.clone();
        missing.remove(&blob);
        assert!(crate::read_design(&package(&missing)).unwrap_err().to_string().contains("required part"));
        let mut corrupt = original.clone();
        corrupt.get_mut(&blob).unwrap()[0] ^= 1;
        assert!(crate::read_design(&package(&corrupt)).unwrap_err().to_string().contains("hash mismatch"));
        for (field, value) in
            [("kind", json!("png")), ("data", json!("AAAA")), ("path", json!("wood.png")), ("texture_blob", json!(format!("blobs/{id}.hdr")))]
        {
            let mut entries = original.clone();
            let mut changed = metadata.clone();
            changed["render"]["texture_resources"][id.to_string()][field] = value;
            entries.insert("document.json".into(), serde_json::to_vec(&changed).unwrap());
            assert!(crate::read_design(&package(&entries)).is_err(), "{field}");
        }
        let duplicate = format!("{{\"render\":{{\"texture_resources\":{{\"{id}\":{entry},\"{id}\":{entry}}}}}}}");
        assert!(check_texture_manifest(duplicate.as_bytes()).unwrap_err().to_string().contains("duplicate"));
    }

    #[test]
    fn texture_manifest_refuses_escaped_inline_payload_before_value_materialization() {
        let id = "0".repeat(64);
        let escaped = "\\u0041".repeat(4096);
        let wire = format!(
            "{{\"render\":{{\"texture_resources\":{{\"{id}\":{{\"kind\":\"opaque_texture\",\"data\":\"{escaped}\",\"texture_blob\":\"blobs/{id}.texture\",\"provenance\":{{}}}}}}}}}}"
        );
        assert!(check_texture_manifest(wire.as_bytes()).unwrap_err().to_string().contains("marker exceeds its budget"));
    }

    #[test]
    fn embedded_hdr_container_refuses_oversized_part_before_reading_payload() {
        use solidcraft_doc::render_resources::{HdrId, MAX_HDR_BYTES};
        let source = vec![0u8; MAX_HDR_BYTES + 1];
        let id = HdrId::of(&source).to_string();
        let blob = format!("blobs/{id}.hdr");
        let mut metadata = serde_json::to_value(Document::default()).unwrap();
        metadata["render"] = json!({"setups":{},"resources":{(id):{"kind":"radiance_hdr","data":"","hdr_blob":blob}}});
        let entries = BTreeMap::from([
            ("container.json".into(), serde_json::to_vec(&json!({"format":VERSION})).unwrap()),
            ("document.json".into(), serde_json::to_vec(&metadata).unwrap()),
            (blob, source),
        ]);
        let bytes = package(&entries);
        let count = std::rc::Rc::new(std::cell::Cell::new(0));
        let reader = DesignContainerReader::new(CountingReader { source: Cursor::new(bytes), count: count.clone() }).unwrap();
        assert!(reader.read_document().unwrap_err().to_string().contains("part too large"));
        assert!(count.get() < 256 * 1024, "read {} bytes before refusing an oversized HDR", count.get());
    }

    #[test]
    fn embedded_hdr_manifest_rejects_escaped_inline_payload_before_value_materialization() {
        let id = "0".repeat(64);
        let escaped = "\\u0041".repeat(4096);
        let wire = format!(
            "{{\"render\":{{\"resources\":{{\"{id}\":{{\"kind\":\"radiance_hdr\",\"data\":\"{escaped}\",\"hdr_blob\":\"blobs/{id}.hdr\"}}}}}}}}"
        );
        assert!(check_hdr_manifest(wire.as_bytes()).unwrap_err().to_string().contains("marker exceeds its budget"));
        let oversized = "\\u0030".repeat(4096);
        let wire = format!("{{\"render\":{{\"resources\":{{\"{id}\":{{\"kind\":\"radiance_hdr\",\"data\":\"\",\"hdr_blob\":\"{oversized}\"}}}}}}}}");
        assert!(check_hdr_manifest(wire.as_bytes()).unwrap_err().to_string().contains("marker exceeds its budget"));
    }

    /// Public-safe generated data, no geometry evaluation. Print medians without
    /// timing assertions, which would be unreliable on shared build machines.
    #[test]
    #[ignore = "manual IO performance measurement"]
    fn benchmark_design_storage() {
        let mut doc = Document::new("Generated mesh benchmark");
        let mut large = mesh();
        large.positions = (0..300_000).map(|i| (i as f64 * 0.001234567890123).det_sin() * 100.0).collect();
        large.triangles = (0..300_000).map(|i| (i % 100_000) as u32).collect();
        doc.add_feature(FeatureKind::MeshImport { file: "generated.obj".into(), meshes: vec![large] }, None).unwrap();
        measure_storage(&doc, "mesh");
    }

    #[test]
    #[ignore = "manual IO performance measurement"]
    fn benchmark_step_storage() {
        use cad_values::Vec3;
        let bodies: Vec<_> = (0..512)
            .map(|i| {
                let corner = Vec3::new((i % 32) as f64 * 12.0, (i / 32) as f64 * 12.0, 0.0);
                solidcraft_kernel::box_solid(corner, corner + Vec3::new(10.0, 10.0, 10.0)).unwrap()
            })
            .collect();
        let step = solidcraft_kernel::step_export(&bodies.iter().collect::<Vec<_>>(), "SolidCraft storage benchmark").unwrap();
        let mut doc = Document::new("Generated STEP benchmark");
        doc.add_feature(
            FeatureKind::Import {
                file: "generated.step".into(),
                step: step.into(),
                components: Vec::new(),
                skip: Vec::new(),
                records: None,
                body_index: None,
            },
            None,
        )
        .unwrap();
        measure_storage(&doc, "step");
    }

    fn measure_storage(doc: &Document, label: &str) {
        let json = crate::write_design(doc).unwrap();
        let container = write_design_container(doc).unwrap();
        let dir = std::env::var_os("CARGO_TARGET_DIR").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from("target"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("issue303-{label}.json")), &json).unwrap();
        std::fs::write(dir.join(format!("issue303-{label}.solidcraft")), &container).unwrap();
        let mut timings = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        for _ in 0..9 {
            let start = std::time::Instant::now();
            std::hint::black_box(crate::write_design(doc).unwrap());
            timings[0].push(start.elapsed().as_secs_f64() * 1000.0);
            let start = std::time::Instant::now();
            std::hint::black_box(write_design_container(doc).unwrap());
            timings[1].push(start.elapsed().as_secs_f64() * 1000.0);
            let start = std::time::Instant::now();
            let plain = crate::read_design(&json).unwrap();
            timings[2].push(start.elapsed().as_secs_f64() * 1000.0);
            let start = std::time::Instant::now();
            let zipped = crate::read_design(&container).unwrap();
            timings[3].push(start.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(plain, zipped);
        }
        for times in &mut timings {
            times.sort_by(f64::total_cmp);
        }
        eprintln!(
            "{label}: bytes json={} container={}; median ms save_json={:.3} save_container={:.3} read_json={:.3} read_container={:.3}",
            json.len(),
            container.len(),
            timings[0][4],
            timings[1][4],
            timings[2][4],
            timings[3][4]
        );
        let mut saves = [Vec::new(), Vec::new()];
        for round in 0..9 {
            // Alternate ordering; include encoding, flushing, replacement and backup.
            for index in if round % 2 == 0 { [0, 1] } else { [1, 0] } {
                let start = std::time::Instant::now();
                let bytes = if index == 0 { crate::write_design(doc).unwrap() } else { write_design_container(doc).unwrap() };
                crate::write_atomic(&dir.join(format!("issue303-{label}-atomic-{index}.solidcraft")), &bytes, true).unwrap();
                saves[index].push(start.elapsed().as_secs_f64() * 1000.0);
            }
        }
        for times in &mut saves {
            times.sort_by(f64::total_cmp);
        }
        eprintln!("{label}: median atomic-save ms json={:.3} container={:.3}", saves[0][4], saves[1][4]);
    }

    /// Issue #21257: reading a current-version `.sc` container never builds a whole-document
    /// `serde_json::Value` tree in `read_document_within` or `format::read`, even when
    /// `document.json` holds a large unknown array of tiny objects and blob-backed features.
    #[test]
    fn container_with_large_unknown_json_field_opens_directly_and_round_trips() {
        let doc = document();
        let bytes = write_design_container(&doc).unwrap();
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut entries: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        for i in 0..archive.len() {
            let mut file = archive.by_index(i).unwrap();
            let mut buf = Vec::new();
            file.read_to_end(&mut buf).unwrap();
            entries.insert(file.name().unwrap().into_owned(), buf);
        }
        let orig = String::from_utf8(entries.get("document.json").unwrap().clone()).unwrap();
        let close = orig.rfind('}').unwrap();
        let mut padded = String::with_capacity(orig.len() + 450_000);
        padded.push_str(&orig[..close]);
        padded.push_str(r#","crafted_padding":["#);
        for i in 0..50_000 {
            if i > 0 {
                padded.push(',');
            }
            padded.push_str(r#"{"a":0}"#);
        }
        padded.push_str("]}");
        entries.insert("document.json".into(), padded.into_bytes());

        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in &entries {
            writer.start_file(name.as_str(), zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(data).unwrap();
        }
        let modified = writer.finish().unwrap().into_inner();
        let restored = crate::read_design(&modified).unwrap();
        assert_eq!(restored.to_json(), doc.to_json());
    }

    #[test]
    fn a_container_is_checked_against_the_limits_given() {
        let bytes = write_design_container(&Document::new("Given limits")).unwrap();
        assert!(exceeds_expanded_limits(&bytes, crate::limits::FileLimits { step: 1, design: 1 }));
        assert!(!exceeds_expanded_limits(&bytes, crate::limits::FileLimits::from_mb(64, 64)));
    }

    #[test]
    fn inspect_design_links_and_content_sha256_matches_separate_calls() {
        // 1. Packaged `.sc` container with component links and authoritative STEP + mesh blobs.
        let mut doc = document();
        doc.links.insert(1, solidcraft_doc::DesignLink { path: "parts/bracket.sc".into(), ..Default::default() });
        doc.links.insert(2, solidcraft_doc::DesignLink { path: "parts/bolt.sc".into(), ..Default::default() });
        let container = write_design_container(&doc).unwrap();
        let (links_single, sha_single) = inspect_design_links_and_content_sha256(&container);
        assert_eq!(links_single.unwrap(), read_design_link_paths_bytes(&container).unwrap());
        assert_eq!(sha_single.unwrap(), design_content_sha256(&container).unwrap());

        // 2. Plain JSON design with links.
        let json_bytes = crate::write_design(&without_images(&doc)).unwrap();
        let (links_single, sha_single) = inspect_design_links_and_content_sha256(&json_bytes);
        assert_eq!(links_single.unwrap(), read_design_link_paths_bytes(&json_bytes).unwrap());
        assert_eq!(sha_single.unwrap(), design_content_sha256(&json_bytes).unwrap());

        // 3. Drawing container: content_sha256 must return the drawing error just like design_content_sha256.
        let mut ids = solidcraft_doc::ids::IdSource::seeded(27254);
        let sheet = solidcraft_geom::drawing_sheet::Sheet::standard(
            solidcraft_geom::drawing_sheet::PaperSize::A3,
            solidcraft_geom::drawing_sheet::Orientation::Landscape,
        );
        let drawing = solidcraft_doc::drawing::Drawing::new(
            "Sheet",
            "en-GB",
            "Sheet 1",
            sheet,
            Some(solidcraft_geom::drawing_sheet::DrawingBorderProfile::iso()),
            &BTreeSet::new(),
            &mut ids,
        )
        .unwrap();
        let drawing_bytes = write_drawing_container(&drawing).unwrap();
        let (links_single, sha_single) = inspect_design_links_and_content_sha256(&drawing_bytes);
        assert_eq!(links_single.is_ok(), read_design_link_paths_bytes(&drawing_bytes).is_ok());
        assert!(sha_single.is_err());
        assert_eq!(sha_single.unwrap_err().to_string(), design_content_sha256(&drawing_bytes).unwrap_err().to_string());

        // 4. Non-ZIP / non-JSON bytes (e.g. STEP payload) and corrupt ZIP bytes.
        for non_design in [b"ISO-10303-21;\nHEADER;\nENDSEC;\nEND-ISO-10303-21;".as_slice(), b"PK\x03\x04truncated".as_slice()] {
            let (links_single, sha_single) = inspect_design_links_and_content_sha256(non_design);
            assert_eq!(links_single.is_ok(), read_design_link_paths_bytes(non_design).is_ok());
            assert_eq!(sha_single.is_ok(), design_content_sha256(non_design).is_ok());
        }

        // 5. Legacy untagged format-1 plain JSON: link paths succeed while content_sha256 rejects missing format.
        let untagged = br#"{"links":{"1":{"path":"sub.sc"}}}"#;
        let (links_single, sha_single) = inspect_design_links_and_content_sha256(untagged);
        assert_eq!(links_single.unwrap(), read_design_link_paths_bytes(untagged).unwrap());
        assert!(sha_single.is_err());
        assert!(design_content_sha256(untagged).is_err());
    }

    struct ReopensTestSigner(ed25519_dalek::SigningKey);

    impl Signer for ReopensTestSigner {
        fn public_key(&self) -> [u8; 32] {
            self.0.verifying_key().to_bytes()
        }
        fn sign(&self, message: &[u8]) -> Result<[u8; 64]> {
            use ed25519_dalek::Signer as _;
            Ok(self.0.sign(message).to_bytes())
        }
    }

    fn doc_with_step_records_and_mesh() -> Document {
        let mut doc = Document::new("Reopens blobs");
        doc.add_feature(
            FeatureKind::Import {
                file: "part.step".into(),
                step: "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n".repeat(16).into(),
                components: Vec::new(),
                skip: Vec::new(),
                records: None,
                body_index: None,
            },
            None,
        )
        .unwrap();
        let records = Arc::new(tiny_records(3, "FreeCAD"));
        doc.add_feature(records_import(&records), Some("Records import")).unwrap();
        doc.add_feature(FeatureKind::MeshImport { file: "part.obj".into(), meshes: vec![mesh()] }, None).unwrap();
        doc
    }

    fn test_thumbnail_png() -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        for side in crate::THUMBNAIL_SIZE {
            png.extend((side as u32).to_be_bytes());
        }
        png
    }

    #[test]
    fn reopens_skips_blob_inflation_for_step_records_and_mesh_while_round_tripping() {
        let doc = doc_with_step_records_and_mesh();
        let preview = DesignPreview { meshes: vec![mesh()], ..Default::default() };
        let png = test_thumbnail_png();

        for compression in [DesignCompression::Fast, DesignCompression::Compact] {
            reset_reopens_blobs_inflated();
            let written = write_design_container_with_thumbnail(&doc, compression, Some(&preview), None, Some(&png)).unwrap();
            assert_eq!(reopens_blobs_inflated(), 0, "write_design_container_with_thumbnail ({compression:?}) must not inflate blobs");

            // Container bytes remain byte-for-byte identical to `write_container`.
            let raw = write_container(&doc, compression, Some(&preview), None, Some(&png), max_design(), ContainerContents::Design, None).unwrap();
            assert_eq!(written, raw);

            reset_reopens_blobs_inflated();
            let reused = write_design_container_reusing(&doc, compression, Some(&preview), None, Some(&png), &written).unwrap();
            assert_eq!(reopens_blobs_inflated(), 0, "write_design_container_reusing ({compression:?}) must not inflate blobs in reopens");
            assert_eq!(reused, written);

            let signer = ReopensTestSigner(ed25519_dalek::SigningKey::from_bytes(&[19; 32]));
            let save = ProvenanceSave {
                source: Some(SignatureSource::Cose(&signer)),
                chain: &ProvenanceChain::default(),
                author: Some("Ada"),
                tool: Some("test"),
                note: None,
                created: Some(1_700_000_000),
            };
            reset_reopens_blobs_inflated();
            let signed = write_design_container_with_provenance(&doc, compression, Some(&preview), None, Some(&png), &save).unwrap();
            assert_eq!(reopens_blobs_inflated(), 0, "write_design_container_with_provenance ({compression:?}) must not inflate blobs");

            // Full read_design on saved bytes still inflates, verifies, and round-trips identically.
            for saved in [&written, &reused, &signed] {
                reset_reopens_blobs_inflated();
                let restored = crate::read_design(saved).unwrap();
                assert_eq!(reopens_blobs_inflated(), 4, "full read_design must inflate STEP, records, and mesh blobs");
                assert_eq!(restored, doc);
            }
        }

        // Newer-format containers also skip blob inflation during `reopens` while full `read_design` still inflates.
        let mut newer_entries = parts(&write_design_container(&doc).unwrap());
        mark_newer(&mut newer_entries);
        let newer_bytes = package(&newer_entries);
        reset_reopens_blobs_inflated();
        let checked = reopens(newer_bytes.clone()).unwrap();
        assert_eq!(reopens_blobs_inflated(), 0);
        assert_eq!(checked, newer_bytes);
        reset_reopens_blobs_inflated();
        let reopened = crate::read_design(&checked).unwrap();
        assert_eq!(reopens_blobs_inflated(), 4);
        assert!(reopened.newer_file.is_some());
    }

    #[test]
    fn reopens_still_rejects_malformed_document_and_missing_or_invalid_blobs() {
        let mut bad_doc = doc_with_step_records_and_mesh();
        let valid_bytes = write_design_container(&bad_doc).unwrap();
        bad_doc.named_views.push(solidcraft_doc::NamedView {
            name: "TooFar".into(),
            target: cad_values::Vec3::new(1e12, 0.0, 0.0),
            distance: 1.0,
            ..Default::default()
        });

        let signer = ReopensTestSigner(ed25519_dalek::SigningKey::from_bytes(&[23; 32]));
        let save = ProvenanceSave {
            source: Some(SignatureSource::Cose(&signer)),
            chain: &ProvenanceChain::default(),
            author: Some("Ada"),
            tool: Some("test"),
            note: None,
            created: Some(1_700_000_000),
        };
        assert!(write_design_container_with_thumbnail(&bad_doc, DesignCompression::Fast, None, None, None).is_err());
        assert!(write_design_container_reusing(&bad_doc, DesignCompression::Fast, None, None, None, &valid_bytes).is_err());
        assert!(write_design_container_with_provenance(&bad_doc, DesignCompression::Fast, None, None, None, &save).is_err());

        let original = parts(&valid_bytes);

        // Malformed document.json is still rejected.
        let mut bad_json = original.clone();
        bad_json.insert("document.json".into(), b"{not valid json".to_vec());
        assert!(reopens(package(&bad_json)).is_err());

        // Malformed container.json is still rejected.
        let mut bad_container = original.clone();
        bad_container.insert("container.json".into(), br#"{"format":"bad"}"#.to_vec());
        assert!(reopens(package(&bad_container)).is_err());

        // Removing any required STEP, records, or mesh blob entry is rejected.
        for ext in [".step", ".records", ".mesh"] {
            let mut missing = original.clone();
            let key = missing.keys().find(|name| name.ends_with(ext)).unwrap().clone();
            missing.remove(&key);
            assert!(reopens(package(&missing)).is_err(), "missing {ext} blob must be rejected");
        }

        // Missing or invalid blob reference in document.json is rejected.
        let metadata: Value = serde_json::from_slice(&original["document.json"]).unwrap();
        for (idx, field, bad_val) in [
            (0usize, "step_blob", Value::Null),
            (0usize, "step_blob", json!("blobs/not-a-sha.step")),
            (1usize, "records_blob", Value::Null),
            (1usize, "records_blob", json!("blobs/not-a-sha.records")),
        ] {
            let mut changed = metadata.clone();
            if bad_val.is_null() && field == "step_blob" {
                changed["features"][idx].as_object_mut().unwrap().remove(field);
            } else {
                changed["features"][idx][field] = bad_val;
            }
            let mut entries = original.clone();
            entries.insert("document.json".into(), serde_json::to_vec(&changed).unwrap());
            assert!(reopens(package(&entries)).is_err(), "invalid {field} reference must be rejected");
        }
        let mut changed_mesh = metadata;
        changed_mesh["features"][2]["meshes"][0].as_object_mut().unwrap().remove("mesh_blob");
        let mut missing_mesh_ref = original;
        missing_mesh_ref.insert("document.json".into(), serde_json::to_vec(&changed_mesh).unwrap());
        assert!(reopens(package(&missing_mesh_ref)).is_err(), "missing mesh_blob reference must be rejected");

        // Corrupting only the compressed payload of step_blob leaves headers intact: `reopens`
        // skips inflating it, while external `read_design` still inflates and rejects it.
        let mut corrupted = valid_bytes.clone();
        let (start, length) = {
            let mut zip = zip::ZipArchive::new(Cursor::new(corrupted.as_slice())).unwrap();
            let step_name = (0..zip.len())
                .find_map(|i| zip.name_for_index(i).and_then(|n| n.ok()).filter(|n| n.ends_with(".step")).map(std::borrow::Cow::into_owned))
                .unwrap();
            let part = zip.by_name(&step_name).unwrap();
            (part.data_start().unwrap() as usize, part.compressed_size() as usize)
        };
        for byte in &mut corrupted[start..start + length] {
            *byte ^= 0x5a;
        }
        reset_reopens_blobs_inflated();
        assert!(reopens(corrupted.clone()).is_ok());
        assert_eq!(reopens_blobs_inflated(), 0);
        assert!(crate::read_design(&corrupted).is_err());
    }

    #[test]
    fn write_design_rejects_import_records_above_body_limit() {
        let max = solidcraft_kernel::IMPORT_MAX_BODIES;
        let records = Arc::new(tiny_records(max + 1, "oversized"));
        let mut doc = Document::new("Records");
        doc.add_feature(records_import(&records), Some("Too many")).unwrap();
        let err = write_design_container(&doc).unwrap_err().to_string();
        assert!(err.contains(&format!("more than {max} bodies")), "{err}");
    }

    /// An autosave copies an import's STEP from the copy it replaces instead of deflating it again,
    /// and writes the same bytes (#29329). Another import, or a copy that cannot be read, is not
    /// copied from: the copy is written as with nothing to copy from.
    #[test]
    fn a_recovery_copy_copies_an_unchanged_import_from_the_previous_copy() {
        let import = |step: &str| {
            let mut doc = Document::new("Recovery");
            let kind = FeatureKind::Import {
                file: "large.step".into(),
                step: step.to_owned().into(),
                components: Vec::new(),
                skip: Vec::new(),
                records: None,
                body_index: None,
            };
            doc.add_feature(kind, None).unwrap();
            doc
        };
        let step: String = (0..4000).map(|i| format!("#{i}=CARTESIAN_POINT('',({}.{},{}.5,0.));\n", i % 97, i % 13, i % 31)).collect();
        let doc = import(&step);
        let draft = Some(br#"{"test":"draft"}"#.as_slice());
        let first = write_recovery_container(&doc, draft).unwrap();
        assert_eq!(write_recovery_container_reusing(&doc, draft, &first).unwrap(), first, "the same bytes");
        let edited = import(&format!("{step}/* edited */\n"));
        assert_eq!(write_recovery_container_reusing(&edited, draft, &first).unwrap(), write_recovery_container(&edited, draft).unwrap());
        for broken in [&first[..first.len() / 2], b"not a container".as_slice(), &[]] {
            assert_eq!(write_recovery_container_reusing(&doc, draft, broken).unwrap(), first, "a copy that cannot be read");
        }

        // The part is copied as it is stored: a previous copy holding it deflated at another level
        // passes that on, and the new copy reads back as the same design and draft.
        let name = parts(&first).into_keys().find(|n| n.ends_with(".step")).unwrap();
        let mut source = zip::ZipArchive::new(Cursor::new(first.as_slice())).unwrap();
        let mut planted = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..source.len() {
            let entry = source.by_index_raw(i).unwrap();
            if entry.name().unwrap() != name.as_str() {
                planted.raw_copy_file(entry).unwrap();
                continue;
            }
            drop(entry);
            let level9 = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).compression_level(Some(9));
            planted.start_file(name.as_str(), level9).unwrap();
            planted.write_all(step.as_bytes()).unwrap();
        }
        let planted = planted.finish().unwrap().into_inner();
        let stored = |bytes: &[u8]| zip::ZipArchive::new(Cursor::new(bytes)).unwrap().by_name(&name).unwrap().compressed_size();
        assert_ne!(stored(&planted), stored(&first), "the planted part is stored otherwise");
        let copied = write_recovery_container_reusing(&doc, draft, &planted).unwrap();
        assert_eq!(stored(&copied), stored(&planted), "the part was copied, not deflated again");
        let (back, back_draft) = read_recovery_container(&copied).unwrap();
        assert_eq!((back.to_json(), back_draft.as_deref()), (doc.to_json(), draft));
    }

    #[test]
    fn write_design_container_reusing_recovers_from_damaged_step_and_records_parts() {
        fn le_u16(b: &[u8], at: usize) -> u16 {
            u16::from_le_bytes([b[at], b[at + 1]])
        }
        fn le_u32(b: &[u8], at: usize) -> u32 {
            u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
        }
        fn put_u32(b: &mut [u8], at: usize, v: u32) {
            b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        #[derive(Clone, Copy)]
        enum Damage {
            BytesChanged,
            PartCutShort,
            UncompressedSize(i64),
            CompressedSize(i64),
        }
        fn damage_zip_part(bytes: &[u8], suffix: &str, damage: Damage) -> Vec<u8> {
            let mut out = bytes.to_vec();
            let eocd = out.windows(4).rposition(|w| w == b"PK\x05\x06").expect("EOCD");
            let cd_size = le_u32(&out, eocd + 12) as usize;
            let cd_offset = le_u32(&out, eocd + 16) as usize;
            let mut cur = cd_offset;
            let mut entries = Vec::new();
            while cur < cd_offset + cd_size {
                assert_eq!(&out[cur..cur + 4], b"PK\x01\x02");
                let comp = le_u32(&out, cur + 20) as usize;
                let uncomp = le_u32(&out, cur + 24) as usize;
                let nlen = le_u16(&out, cur + 28) as usize;
                let elen = le_u16(&out, cur + 30) as usize;
                let clen = le_u16(&out, cur + 32) as usize;
                let lfh = le_u32(&out, cur + 42) as usize;
                let name = std::str::from_utf8(&out[cur + 46..cur + 46 + nlen]).unwrap().to_owned();
                entries.push((cur, comp, uncomp, lfh, name));
                cur += 46 + nlen + elen + clen;
            }
            let &(cd_pos, comp, uncomp, lfh, _) = entries.iter().find(|e| e.4.ends_with(suffix)).expect("target part");
            assert_eq!(&out[lfh..lfh + 4], b"PK\x03\x04");
            let lfh_nlen = le_u16(&out, lfh + 26) as usize;
            let lfh_elen = le_u16(&out, lfh + 28) as usize;
            let data_start = lfh + 30 + lfh_nlen + lfh_elen;
            assert!(comp >= 8, "compressed part must be non-trivial ({comp})");

            match damage {
                Damage::BytesChanged => {
                    out[data_start + comp / 2] ^= 0x5A;
                }
                Damage::PartCutShort => {
                    let kept = (comp / 2).max(1);
                    let cut = comp - kept;
                    put_u32(&mut out, lfh + 18, kept as u32);
                    put_u32(&mut out, cd_pos + 20, kept as u32);
                    for &(pos, _, _, other_lfh, _) in &entries {
                        if other_lfh > lfh {
                            put_u32(&mut out, pos + 42, (other_lfh - cut) as u32);
                        }
                    }
                    put_u32(&mut out, eocd + 16, (cd_offset - cut) as u32);
                    out.drain(data_start + kept..data_start + comp);
                }
                Damage::UncompressedSize(delta) => {
                    let edited = u32::try_from((uncomp as i64 + delta).max(1)).unwrap();
                    put_u32(&mut out, cd_pos + 24, edited);
                }
                Damage::CompressedSize(delta) => {
                    let edited = u32::try_from((comp as i64 + delta).max(1)).unwrap();
                    put_u32(&mut out, cd_pos + 20, edited);
                }
            }
            out
        }

        let mut doc = Document::new("Damaged reuse");
        let step: String = (0..64).map(|i| format!("#{i}=CARTESIAN_POINT('',({i}.0,1.5,0.0));\n")).collect();
        doc.add_feature(
            FeatureKind::Import {
                file: "part.step".into(),
                step: step.into(),
                components: Vec::new(),
                skip: Vec::new(),
                records: None,
                body_index: None,
            },
            None,
        )
        .unwrap();
        let records = Arc::new(tiny_records(8, "FreeCAD"));
        doc.add_feature(records_import(&records), Some("Records import")).unwrap();

        let saved = write_design_container(&doc).unwrap();
        let fresh = write_design_container_reusing(&doc, DesignCompression::Fast, None, None, None, &[]).unwrap();
        assert_eq!(fresh, saved);

        let damages = [
            ("bytes changed", Damage::BytesChanged, true),
            ("cut short", Damage::PartCutShort, true),
            ("uncompressed size too small", Damage::UncompressedSize(-1), true),
            ("uncompressed size too large", Damage::UncompressedSize(1), true),
            ("compressed size too small", Damage::CompressedSize(-4), false),
            ("compressed size too large", Damage::CompressedSize(4), false),
        ];

        for suffix in [".step", ".records"] {
            for (label, damage, exact_match) in damages {
                let corrupted = damage_zip_part(&saved, suffix, damage);
                let resaved = write_design_container_reusing(&doc, DesignCompression::Fast, None, None, None, &corrupted)
                    .unwrap_or_else(|e| panic!("{suffix} / {label}: save failed: {e}"));
                assert_eq!(crate::read_design(&resaved).unwrap(), doc, "{suffix} / {label}: reopened design differs");
                if exact_match {
                    assert_eq!(resaved, fresh, "{suffix} / {label}: expected byte-for-byte match with fresh save");
                }
            }
        }
    }

    #[test]
    fn non_finite_import_record_placement_is_refused_on_save() {
        let mut records = tiny_records(1, "FreeCAD");
        records.bodies[0].placement = Some([[f64::NAN, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]);
        let records = Arc::new(records);
        let mut doc = Document::new("NaN placement");
        doc.add_feature(records_import(&records), Some("NaN import")).unwrap();

        let valid_reuse = write_design_container(&doc_with_step_records_and_mesh()).unwrap();
        let err = write_design_container_reusing(&doc, DesignCompression::Fast, None, None, None, &valid_reuse).unwrap_err().to_string();
        assert!(err.contains("import records") || err.contains("would not open again"), "{err}");
        assert!(write_design_container(&doc).is_err());
    }

    /// The model an open keeps for a design is named by what its file holds
    /// ([`DesignFile::content`], #29795), no longer by the document written out again: two files
    /// share a name only where the document written out (the old name) was the same, the same
    /// file keeps its name whatever its caches hold, and naming one reads its small parts, not
    /// the STEP it imports.
    #[test]
    fn a_design_file_is_named_by_its_parts_not_by_its_document_written_out() {
        let import = |step: String| {
            let mut doc = Document::new("Kept");
            let kind = FeatureKind::Import {
                file: "kept.step".into(),
                step: step.into(),
                components: Vec::new(),
                skip: Vec::new(),
                records: None,
                body_index: None,
            };
            doc.add_feature(kind, None).unwrap();
            doc
        };
        let doc = import("source data".repeat(250_000));
        let edited = import("source data".repeat(250_000) + " ");
        let mut renamed = doc.clone();
        renamed.name = "Renamed".into();
        let container = write_design_container(&doc).unwrap();
        // The same parts, a cache added and every part stored otherwise.
        let mut cached = parts(&container);
        cached.insert("cache/preview.json".into(), b"{}".to_vec());
        let files = [
            container.clone(),
            package(&cached),
            write_design_container(&edited).unwrap(),
            write_design_container(&renamed).unwrap(),
            crate::write_design(&doc).unwrap(),
            crate::write_design(&edited).unwrap(),
        ];
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kept.sc");
        // (the name, the old name: the document written out, the bytes read to name it)
        let named: Vec<(String, String, usize)> = files
            .iter()
            .map(|bytes| {
                std::fs::write(&path, bytes).unwrap();
                CONTENT_BYTES.with(|n| n.set(0));
                let file = read_design_file_once(path.to_str().unwrap(), None::<fn(DesignPreview)>, false).unwrap();
                (file.content.expect("no model to take"), digest(file.doc.to_json().as_bytes()), CONTENT_BYTES.with(|n| n.get()))
            })
            .collect();
        for (i, a) in named.iter().enumerate() {
            for b in &named[i + 1..] {
                assert!(a.0 != b.0 || a.1 == b.1, "one name for two designs");
            }
        }
        assert_eq!(named[0].0, named[1].0, "a cache and the parts' storage are not the design");
        assert!(named[2..4].iter().all(|n| n.0 != named[0].0) && named[4].0 != named[5].0, "an edit is another design");
        let written = doc.to_json().len();
        for (_, _, read) in &named[..4] {
            assert!(*read > 0 && *read * 20 < written, "{read} bytes read to name a design written out as {written}");
        }
    }
}
