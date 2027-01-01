//! SolidCraft native, versioned binary geometry. No STEP conversion or display meshes.
//! Exact: a decoded body is the encoded one, number for number, for the same producer.
use crate::{Body, KernelError, Result, guard};
use cad_geom::det::DetMath;
use solidcore_record::native::{self as file, Runtime, Saved};

mod metadata;
mod preview;
pub use preview::native_preview_mesh;

fn invalid(detail: impl std::fmt::Display) -> KernelError {
    KernelError::Invalid(format!("native B-rep: {detail}"))
}
/// A refusal of the native file (its own message, "native B-rep: ...").
fn refused(e: file::Error) -> KernelError {
    KernelError::Invalid(e.to_string())
}

/// Explicit topology, spatial geometry, construction certificates and history, exactly: the
/// body's own record and what it carries. Failure is a cache miss at the IO boundary, never a
/// failed document save.
pub fn encode_native_body(body: &Body) -> Result<Vec<u8>> {
    let _span = solidcraft_profile::span("kernel", "encode_native_body");
    guard("encode native B-rep", || {
        for source in body.face_sources.iter().flat_map(|s| s.iter()).flatten() {
            let mut at = source;
            let mut depth = 0usize;
            while let crate::FaceSource::ShellPlanar { source, .. } = at {
                depth += 1;
                if depth > 32 {
                    return Err(invalid("face-source nesting"));
                }
                at = source;
            }
        }
        if body.mesh.is_some() {
            return Err(invalid("mesh bodies are source blobs, not B-rep"));
        }
        if body.face_count() > file::MAX_ITEMS || body.edge_count() > file::MAX_ITEMS {
            return Err(invalid("native geometry budget"));
        }
        if let Some(stored) = held_store(body) {
            return encode_held(body, &stored);
        }
        let runtime = Runtime { size: body.size, coarse_missing: None };
        let saved = Saved { solid: body.try_record_uncached()?.into_owned(), metadata: metadata::encode(body)?, runtime };
        // The record's own checks: no geometric reconstruction.
        check(&saved)?;
        file::encode(&saved).map_err(refused)
    })
}

/// What [`encode_native_body`] writes a body from, held weakly, so a cache of encoded bodies
/// keyed by it hits only for a body that encodes to the very same bytes (#28222). It is built
/// here, beside the encoder, from every field the encoder reads: the body's form (record, lazy
/// move, another kernel's body or mesh), size, colour, paint, split lines, face sources,
/// history and kept boundaries. A field the encoder starts to read joins it here
/// (`an_encoded_identity_misses_when_anything_the_encoder_reads_changes`).
///
/// It holds weak references only, so it keeps no body alive; and while it lives, no allocation it
/// names can be reused for another value, and none can be changed in place (`Arc::get_mut` and
/// `Arc::make_mut` move a value out from under a weak reference), so a pointer it matches is the
/// value it saw.
#[derive(Clone, Debug)]
pub struct EncodedIdentity {
    body: crate::WeakBodyIdentity,
    size: u64,
    /// The colour's bits: the encoder writes the sign of a zero, which `==` does not tell.
    color: Option<[u32; 3]>,
    paint: Option<std::sync::Weak<crate::Paint>>,
    splits: Option<std::sync::Weak<Vec<Vec<solidcore_record::Vec3>>>>,
    face_sources: Option<std::sync::Weak<Vec<Option<crate::FaceSource>>>>,
    history: Option<std::sync::Weak<crate::history::History>>,
    bucket: usize,
}

/// Whether `weak` names the very allocation `strong` is, or both are absent: an equal value
/// elsewhere is not enough, as `==` does not tell the sign of a zero the encoder writes.
fn same_allocation<T>(weak: &Option<std::sync::Weak<T>>, strong: &Option<std::sync::Arc<T>>) -> bool {
    match (weak, strong) {
        (Some(a), Some(b)) => std::ptr::eq(a.as_ptr(), std::sync::Arc::as_ptr(b)),
        (None, None) => true,
        _ => false,
    }
}

impl EncodedIdentity {
    /// Whether `body` encodes to the bytes the body this identity came from encoded to.
    #[must_use]
    pub fn matches(&self, body: &Body) -> bool {
        self.body.matches(body)
            && self.size == body.size.to_bits()
            && self.color == body.color.map(|c| c.map(f32::to_bits))
            && same_allocation(&self.paint, &body.paint)
            && same_allocation(&self.splits, &body.splits)
            && same_allocation(&self.face_sources, &body.face_sources)
            && same_allocation(&self.history, &body.history)
    }

    /// Whether the body this identity came from is still alive anywhere: an identity whose body
    /// is gone can match no body again.
    #[must_use]
    pub fn is_alive(&self) -> bool {
        self.body.is_alive()
    }

    /// A key to file the identity under: the body's [`Body::solid_id`] when it was taken. A body
    /// it matches mostly has the same one; one that has another (a lazy move made since) is only
    /// a miss, and encoded again.
    #[must_use]
    pub fn bucket(&self) -> usize {
        self.bucket
    }
}

/// The [`EncodedIdentity`] of `body`.
#[must_use]
pub fn encoded_identity(body: &Body) -> EncodedIdentity {
    // Every field of a body, named: a field added to `Body` stops this compiling until it is
    // sorted into what the encoder writes (into the identity) or what it never reads (below).
    let Body {
        // Written: [`Body::weak_identity`] holds these.
        record: _,
        mesh: _,
        regularization_protected: _,
        // Written: held here, by bits or by allocation (the body's identity compares them by
        // value, which does not tell the sign of a zero).
        color: _,
        paint: _,
        splits: _,
        face_sources: _,
        size: _,
        history: _,
        // Never read by the encoder: worked out from the record, kept for display or for
        // answers, or not saved in the model cache.
        placing: _,
        smlib: _,
        ops: _,
        outline: _,
        volume: _,
        mass: _,
        bounds: _,
        ray_kept: _,
        ray_faces: _,
        faces_measured: _,
        import_note: _,
        material: _,
        display_of: _,
        meshes: _,
        unchecked: _,
        rounds: _,
        rounds_extended: _,
        known: _,
    } = body;
    EncodedIdentity {
        body: body.weak_identity(),
        size: body.size.to_bits(),
        color: body.color.map(|c| c.map(f32::to_bits)),
        paint: body.paint.as_ref().map(std::sync::Arc::downgrade),
        splits: body.splits.as_ref().map(std::sync::Arc::downgrade),
        face_sources: body.face_sources.as_ref().map(std::sync::Arc::downgrade),
        history: body.history.as_ref().map(std::sync::Arc::downgrade),
        bucket: body.solid_id(),
    }
}

/// The first eight bytes of a body another kernel holds, stored in that kernel's own form
/// ([`encode_held`]).
pub(crate) const HELD_MAGIC: &[u8; 8] = b"SCHELD01";

/// What the kernel holding `body` stores it as ([`solidcraft_kernel_api::HeldBody::store`]),
/// with its name; `None` for a body solidcore holds, or a kernel that stores none (the record
/// is stored then). A kernel's failure to store is logged and the record stored.
fn held_store(body: &Body) -> Option<(&'static str, solidcraft_kernel_api::StoredBody)> {
    let held = body.held_body()?;
    match held.store()? {
        Ok(stored) => Some((held.backend().0, stored)),
        Err(e) => {
            log::warn!("{}: the body could not be stored in its kernel's form ({e}); its record is stored", held.backend());
            None
        }
    }
}

/// A body another kernel holds as the model cache keeps it: [`HELD_MAGIC`], then one tagged value
/// (the kernel's name and version, the body's measured size and its metadata, as a solidcore
/// body's file holds them), then the kernel's own bytes to the end. No record is made.
fn encode_held(body: &Body, (kernel, stored): &(&'static str, solidcraft_kernel_api::StoredBody)) -> Result<Vec<u8>> {
    let header = serde_json::json!({
        "kernel": kernel,
        "version": stored.version,
        "size": body.size,
        "metadata": serde_json::to_value(metadata::encode(body)?).map_err(invalid)?,
    });
    let mut out = HELD_MAGIC.to_vec();
    file::write_value(&header, &mut out).map_err(refused)?;
    out.extend_from_slice(&stored.bytes);
    if out.len() > file::MAX_BYTES {
        return Err(invalid("version or size"));
    }
    Ok(out)
}

/// The body [`encode_held`] wrote, read back by the kernel that holds it: `Err` (a cache miss:
/// the design replays) when this build has no such kernel, another version of it wrote the body,
/// or the kernel or its metadata refuses it.
fn decode_held(bytes: &[u8], restore: &RestoreHeld<'_>) -> Result<Body> {
    if bytes.len() > file::MAX_BYTES {
        return Err(invalid("version or size"));
    }
    let mut input = bytes.get(HELD_MAGIC.len()..).ok_or_else(|| invalid("header"))?;
    let mut budget = file::MAX_VALUES;
    let header = file::read_value(&mut input, &mut budget).map_err(refused)?;
    let text = |key: &str| header.get(key).and_then(serde_json::Value::as_str).ok_or_else(|| invalid(format!("held body {key}")));
    let (kernel, version) = (text("kernel")?, text("version")?);
    let size =
        header.get("size").and_then(serde_json::Value::as_f64).filter(|s| s.is_finite() && *s >= 0.0).ok_or_else(|| invalid("runtime values"))?;
    let saved: solidcore_record::brep::envelope::Metadata =
        serde_json::from_value(header.get("metadata").cloned().ok_or_else(|| invalid("held body metadata"))?).map_err(invalid)?;
    let stored = solidcraft_kernel_api::StoredBody { version: version.to_owned(), bytes: input.to_vec() };
    let mut body = restored(kernel, &stored, restore)?;
    check_held_metadata(&saved, body.face_count(), body.edge_count())?;
    if size > 0.0 {
        body.size = size;
    }
    metadata::apply(&mut body, saved)?;
    Ok(body)
}

/// The body `kernel` stored as `stored`, held by that kernel again: `Err` when this build has
/// no such kernel or the kernel refuses it (another version of it wrote it, say).
fn restored(kernel: &str, stored: &solidcraft_kernel_api::StoredBody, restore: &RestoreHeld<'_>) -> Result<Body> {
    #[cfg(feature = "backend-loopback")]
    if kernel == crate::loopback::NAME {
        return crate::loopback::restore(stored);
    }
    // A kernel the composition root registered reads back what it stored (the router asks it).
    if let Some(held) = restore(kernel, stored) {
        return Ok(Body::held(held));
    }
    Err(invalid(format!("a body of the kernel `{kernel}`, which this build does not have")))
}

/// The metadata's references into the body: every face source, history entry and painted face
/// names a face (and edge) the restored body has, as [`file::check`] holds them to the record.
fn check_held_metadata(saved: &solidcore_record::brep::envelope::Metadata, faces: usize, edges: usize) -> Result<()> {
    if saved.face_sources.as_ref().is_some_and(|s| s.len() != faces) {
        return Err(invalid("face source count"));
    }
    if let Some(history) = &saved.history
        && (history.faces.len() != faces
            || history.edges.len() != edges
            || history.operands as usize > file::MAX_ITEMS
            || history.edges.iter().flat_map(|e| &e.faces).any(|&f| f as usize >= faces))
    {
        return Err(invalid("history topology"));
    }
    if let Some(paint) = &saved.paint
        && paint.faces.iter().any(|p| p.face as usize >= faces)
    {
        return Err(invalid("face paint"));
    }
    Ok(())
}

/// The schema 4 record of a solid body, in canonical order with its pcurves: the body itself.
/// Mesh bodies have none. A body another kernel holds makes its record (counted where this is
/// asked from).
#[track_caller]
pub fn brep_record(body: &Body) -> Result<solidcore_record::brep::Brep> {
    let _span = solidcraft_profile::span("kernel", "brep_record");
    refuse_mesh(body)?;
    #[cfg(test)]
    RECORD_COPIES.with(|n| n.set(n.get() + 1));
    Ok(body.record().clone())
}

#[cfg(test)]
thread_local! {
    /// For tests: how many records [`brep_record`] copied on this thread.
    static RECORD_COPIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// [`brep_record`] shared with the body rather than copied: the record the body holds.
pub fn shared_brep_record(body: &Body) -> Result<std::sync::Arc<solidcore_record::brep::Brep>> {
    let _span = solidcraft_profile::span("kernel", "brep_record");
    refuse_mesh(body)?;
    Ok(body.kernel_record().clone())
}

/// A mesh body has no B-rep record: the refusal [`brep_record`] and [`shared_brep_record`] give,
/// for a query that reads the body's record itself ([`Body::try_record`]).
pub(crate) fn refuse_mesh(body: &Body) -> Result<()> {
    if body.mesh.is_some() {
        return Err(invalid("mesh bodies are source blobs, not B-rep"));
    }
    Ok(())
}

/// The body in SMLib (see [`Body::smlib`]), as an owned copy.
pub fn smlib_body(body: &Body) -> Result<solidcraft_smlib::Brep> {
    let _span = solidcraft_profile::span("kernel", "smlib_body");
    body.smlib()?.try_clone().map_err(|e| crate::smlib_error("SMLib", e))
}

/// Decode bounded untrusted data. Validate indices before topology extraction.
/// Only a caller that has checked who produced the data may treat it as evaluated geometry.
/// A body another kernel stored misses (the design replays): the router's
/// `decode_native_body` asks the kernel registered by that name ([`decode_native_body_with`]).
pub fn decode_native_body(bytes: &[u8]) -> Result<Body> {
    decode_native_body_with(bytes, &|_, _| None)
}

/// How a body another kernel stored is read back: the kernel named, given what it stored, holds
/// it again, or `None` when this build has no such kernel or it refuses the bytes.
pub type RestoreHeld<'a> = dyn Fn(&str, &solidcraft_kernel_api::StoredBody) -> Option<std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>> + 'a;

/// [`decode_native_body`] with a body another kernel stored read back by `restore`.
pub fn decode_native_body_with(bytes: &[u8], restore: &RestoreHeld<'_>) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "decode_native_body");
    if bytes.starts_with(HELD_MAGIC) {
        return guard("decode native B-rep", || decode_held(bytes, restore));
    }
    // A body stored as solidcore's is read back as solidcore's, as it was written: a body
    // another kernel held was stored in that kernel's form.
    decode_record_body(bytes, Body::from_record_unheld)
}

/// [`decode_native_body`] of a solidcore body's file, the body made of its record by `make`.
pub(crate) fn decode_record_body(bytes: &[u8], make: fn(solidcore_record::brep::Brep) -> Result<Body>) -> Result<Body> {
    guard("decode native B-rep", || {
        let saved = file::decode(bytes).map_err(refused)?;
        check(&saved)?;
        let size = saved.runtime.size;
        let (solid, note) = within_tolerance_limit(saved.solid);
        let mut body = make(solid)?;
        if let Some(note) = note {
            body = body.with_import_note(note);
        }
        if size > 0.0 {
            body.size = size;
        }
        metadata::apply(&mut body, saved.metadata)?;
        Ok(body)
    })
}

/// An SMLib body as a kernel body: SMLib's export mapped by `solidcraft_smlib` (canonical order,
/// radians, pcurves) is the body's record ([`Body::from_smlib_record`]).
pub fn body_from_smlib(brep: &solidcraft_smlib::Brep) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "body_from_smlib");
    body_from_smlib_ordered(brep).map(|(body, _)| body)
}

/// [`body_from_smlib`], with where each of SMLib's faces and edges is in the body's face and
/// edge order ([`crate::history`]).
pub(crate) fn body_from_smlib_ordered(brep: &solidcraft_smlib::Brep) -> Result<(Body, Option<solidcraft_smlib::history::Order>)> {
    let _span = solidcraft_profile::span("kernel", "body_from_smlib_ordered");
    let (record, order) = solidcraft_profile::scope("kernel", "smlib_to_native_ordered", || brep.to_native_ordered())
        .map_err(|e| KernelError::Failed(e.to_string()))?;
    // The faces built fast, or carried from an operand built fast, as the kernel reports them.
    let fast =
        if crate::rigor::results_may_be_unchecked() { brep.unchecked_faces(&order).map_err(|e| crate::smlib_error("SMLib", e))? } else { Vec::new() };
    let body = solidcraft_profile::scope("kernel", "body_from_smlib_record", || Body::from_smlib_record_unchecked(record, fast))?;
    Ok((body, Some(order)))
}

/// With healing off, a complete trusted import (or its copy) keeps the record's
/// face and edge order. A form that re-shares touching edges is numbered separately.
fn complete_record_import(record: &solidcore_record::brep::Brep, brep: &solidcraft_smlib::Brep) -> bool {
    brep.counts().ok() == Some([record.faces.len(), record.edges.len(), record.vertices.len()])
}

/// A copy of the body's trusted record import, with its face and edge numbering.
/// The import writes faces and edges in record order. MakeTopologyFromData appends them in
/// that order with the healer off, and SmApiBrepCopy walks and appends those same lists.
/// A complete copy therefore has identity numbering, including when a canonical *export*
/// would visit edges in another order. Exporting just to number it builds missing UV trims.
/// For a caller that may edit what it reads. An operation that only tags the body
/// ([`solidcraft_smlib::Brep::tagged`], itself a copy) tags its kept form
/// ([`smlib_operand_ordered`]) rather than copying it twice.
pub(crate) fn smlib_body_ordered(body: &Body) -> Result<(solidcraft_smlib::Brep, Option<solidcraft_smlib::history::Order>)> {
    number_smlib_copy(body, smlib_body(body)?)
}

/// Number round shaft stock for an operation that needs its original cylinder.
pub(crate) fn smlib_round_shaft_copy_ordered(body: &Body) -> Result<Option<(solidcraft_smlib::Brep, Option<solidcraft_smlib::history::Order>)>> {
    let shaft = body.smlib_import_round_shaft().map_err(|e| crate::smlib_error("SMLib", e))?;
    shaft.map(|brep| number_smlib_copy(body, brep)).transpose()
}

fn number_smlib_copy(body: &Body, brep: solidcraft_smlib::Brep) -> Result<(solidcraft_smlib::Brep, Option<solidcraft_smlib::history::Order>)> {
    let record = body.kernel_record();
    if complete_record_import(record, &brep) {
        return Ok((brep, Some(solidcraft_smlib::history::Order::default())));
    }
    // Keep the operand separate from the export that checks an unexpected copy's numbering:
    // filling in its trims can raise local tolerances.
    Ok((brep.try_clone().map_err(|e| crate::smlib_error("SMLib", e))?, numbering(record, &brep)))
}

/// The shared trusted import for an ordinary boolean, or any operation run on a tagged copy,
/// with its record numbering. [`solidcraft_smlib::Brep::boolean_tagged`] and
/// [`solidcraft_smlib::Brep::tagged`] read the operand to make the tagged copy the operation
/// consumes (solidcore#3359). An export or a failed-boolean check can edit its argument:
/// run either on a disposable copy, including the numbering fallback for an incomplete import.
pub(crate) fn smlib_operand_ordered(body: &Body) -> Result<(std::sync::Arc<solidcraft_smlib::Brep>, Option<solidcraft_smlib::history::Order>)> {
    operand_ordered(body, body.smlib()?)
}

/// [`smlib_operand_ordered`] for a boolean that consumes its operands: where the body keeps no
/// SMLib form yet, the one made for the operation is not kept, so the boolean takes it over
/// rather than copying it ([`Body::smlib_to_consume`]).
pub(crate) fn smlib_operand_to_consume(body: &Body) -> Result<(std::sync::Arc<solidcraft_smlib::Brep>, Option<solidcraft_smlib::history::Order>)> {
    operand_ordered(body, body.smlib_to_consume()?)
}

/// A disposable operand for a screw cut, numbered against the original stock record.
pub(crate) fn smlib_screw_cut_operand(
    body: &Body,
) -> Result<Option<(std::sync::Arc<solidcraft_smlib::Brep>, Option<solidcraft_smlib::history::Order>)>> {
    let shaft = body.smlib_import_round_shaft().map_err(|e| crate::smlib_error("SMLib", e))?;
    shaft.map(|brep| operand_ordered(body, std::sync::Arc::new(brep))).transpose()
}

fn operand_ordered(
    body: &Body,
    brep: std::sync::Arc<solidcraft_smlib::Brep>,
) -> Result<(std::sync::Arc<solidcraft_smlib::Brep>, Option<solidcraft_smlib::history::Order>)> {
    let _span = solidcraft_profile::span("kernel", "smlib_body");
    let record = body.kernel_record();
    if complete_record_import(record, &brep) {
        return Ok((brep, Some(solidcraft_smlib::history::Order::default())));
    }
    let probe = brep.try_clone().map_err(|e| crate::smlib_error("SMLib", e))?;
    let order = numbering(record, &probe);
    Ok((brep, order))
}

/// `body` in SMLib as a boolean's operand with the solids it keeps apart where they touch along
/// an edge sharing that edge again. Its numbering comes from the export, which maps each shared
/// edge to its record pieces. The record keeps one copy of such an edge and its vertices per
/// solid; SMLib gets them shared, as its own boolean made them (`solidcraft_smlib::Brep::from_record_touching`). As copies, a third
/// body's one edge or vertex there could not be related to both, and the boolean failed
/// (#14419). `None` where the record has no such copies, or SMLib refuses them shared (logged):
/// [`smlib_body_ordered`] is then the operand.
pub(crate) fn smlib_shared_operand_ordered(body: &Body) -> Result<Option<(solidcraft_smlib::Brep, Option<solidcraft_smlib::history::Order>)>> {
    body.require_brep("a boolean")?;
    match solidcraft_smlib::Brep::from_record_touching(body.kernel_record(), true) {
        Ok(Some(brep)) => {
            let order = numbering(body.kernel_record(), &brep);
            Ok(Some((brep, order)))
        }
        Ok(None) => Ok(None),
        Err(e) => {
            log::debug!(target: "smlib", "touching solids not shared for a boolean: {e}");
            Ok(None)
        }
    }
}

/// `record` in SMLib, imported as given (SMLib's own form; a record it refuses is an error that
/// names why), with where each of SMLib's faces and edges is in the record's order.
pub(crate) fn smlib_record_ordered(
    record: &solidcore_record::brep::Brep,
) -> Result<(solidcraft_smlib::Brep, Option<solidcraft_smlib::history::Order>)> {
    let brep = import_record(record, false)?;
    let order = numbering(record, &brep);
    Ok((brep, order))
}

/// [`smlib_record_ordered`] of a record whose faces `unchecked` (record face indices, sorted) are
/// unproved ([`Body::unchecked_faces`]): they are taken with their stated bounds, not refused,
/// and the results made of them are asked which they hold.
pub(crate) fn smlib_record_ordered_unchecked(
    record: &solidcore_record::brep::Brep,
    unchecked: &[usize],
) -> Result<(solidcraft_smlib::Brep, Option<solidcraft_smlib::history::Order>)> {
    let _span = solidcraft_profile::span("kernel", "smlib_record_ordered");
    crate::rigor::carries(unchecked);
    let brep = solidcraft_smlib::Brep::from_record_unchecked(record, true, unchecked).map_err(|e| crate::smlib_error("SMLib", e))?;
    let order = numbering(record, &brep);
    Ok((brep, order))
}

/// Import without exporting just to determine numbering. A caller that needs
/// the canonical record can use the order from its own export.
pub(crate) fn import_record(record: &solidcore_record::brep::Brep, enclosing_first: bool) -> Result<solidcraft_smlib::Brep> {
    let _span = solidcraft_profile::span("kernel", "smlib_import_record");
    let brep = if enclosing_first {
        solidcraft_smlib::Brep::from_record_enclosing_first(record, true)
    } else {
        solidcraft_smlib::Brep::from_record(record, true)
    }
    .map_err(|e| crate::smlib_error("SMLib", e))?;
    Ok(brep)
}

/// Where SMLib's faces and edges of `brep` (imported from `record`) are in the record's order:
/// `None` where SMLib's export does not number them as the record does.
///
/// SMLib's export is in canonical order, and `order` says where SMLib's own face and edge `i`
/// went in it. Where the canonical record numbers them as `record` does, `order` maps SMLib's
/// to the record's. Otherwise SMLib may still keep the record's own order (an import lists
/// SMLib's faces and edges in the record's order, and canonical order can list them otherwise,
/// a tube's seam edges among them): the export put back in SMLib's order then numbers them as
/// `record` does, and SMLib's face and edge `i` are the record's `i`.
fn numbering(record: &solidcore_record::brep::Brep, brep: &solidcraft_smlib::Brep) -> Option<solidcraft_smlib::history::Order> {
    match brep.to_native_ordered() {
        Ok((back, order)) => exported_numbering(record, &back, &order),
        Err(e) => {
            log::debug!(target: "smlib", "no order for an operand: {e}");
            None
        }
    }
}

/// Resolve the input numbering from the canonical export, including split edges.
pub(crate) fn exported_numbering(
    record: &solidcore_record::brep::Brep,
    back: &solidcore_record::brep::Brep,
    order: &solidcraft_smlib::history::Order,
) -> Option<solidcraft_smlib::history::Order> {
    if same_numbering(record, back) {
        return Some(order.clone());
    }
    let in_smlib_order = in_smlib_order(back, order)?;
    same_numbering(record, &in_smlib_order).then(solidcraft_smlib::history::Order::default)
}

/// The canonical record `back` with its faces and edges in SMLib's own order (`order`: where
/// SMLib's face and edge `i` are in `back`), each loop naming its edges by SMLib's numbers.
/// `None` where `order` is not a renumbering of `back`'s faces and edges (an edge split into
/// pieces where solids touch along it is more than one record edge).
fn in_smlib_order(back: &solidcore_record::brep::Brep, order: &solidcraft_smlib::history::Order) -> Option<solidcore_record::brep::Brep> {
    use solidcore_record::brep::Loop;
    let permutation = |to: &[usize], n: usize| -> Option<Vec<usize>> {
        if to.is_empty() {
            return Some((0..n).collect());
        }
        let mut from = vec![usize::MAX; n];
        for (i, &k) in to.iter().enumerate() {
            let slot = from.get_mut(k)?;
            if *slot != usize::MAX {
                return None;
            }
            *slot = i;
        }
        (to.len() == n).then_some(from)
    };
    if !order.pieces.is_empty() {
        return None;
    }
    // `faces_from[k]`: SMLib's number of `back`'s face k; likewise for edges.
    let faces_from = permutation(&order.faces, back.faces.len())?;
    let edges_from = permutation(&order.edges, back.edges.len())?;
    let mut out = back.clone();
    for (k, face) in back.faces.iter().enumerate() {
        let mut face = face.clone();
        for l in &mut face.loops {
            if let Loop::Edges { edges } = l {
                for e in edges.iter_mut() {
                    e.edge = u32::try_from(*edges_from.get(usize::try_from(e.edge).ok()?)?).ok()?;
                }
            }
        }
        *out.faces.get_mut(*faces_from.get(k)?)? = face;
    }
    for (k, edge) in back.edges.iter().enumerate() {
        *out.edges.get_mut(*edges_from.get(k)?)? = edge.clone();
    }
    Some(out)
}

/// Whether two records number faces and edges alike: the same loops and a
/// consistent vertex bijection, with each corresponding vertex in place.
fn same_numbering(a: &solidcore_record::brep::Brep, b: &solidcore_record::brep::Brep) -> bool {
    use solidcore_record::brep::Loop;
    if a.faces.len() != b.faces.len() || a.edges.len() != b.edges.len() || a.vertices.len() != b.vertices.len() {
        return false;
    }
    // Face/edge history does not number vertices. Canonical export may visit
    // their ends in a different order even when the native face/edge order is
    // unchanged. Infer a vertex bijection solely from the paired topology;
    // positions verify that correspondence, never choose it.
    let mut vertices = vec![None; a.vertices.len()];
    let mut reverse = vec![None; b.vertices.len()];
    let mut bind = |x: u32, y: u32| {
        let (Some(to), Some(from)) = (vertices.get_mut(x as usize), reverse.get_mut(y as usize)) else { return false };
        if to.is_some_and(|v| v != y) || from.is_some_and(|v| v != x) {
            return false;
        }
        *to = Some(y);
        *from = Some(x);
        true
    };
    if !a.edges.iter().zip(&b.edges).all(|(x, y)| x.vertices.into_iter().zip(y.vertices).all(|(x, y)| bind(x, y))) {
        return false;
    }
    let loops_alike = a.faces.iter().zip(&b.faces).all(|(fa, fb)| {
        fa.loops.len() == fb.loops.len()
            && fa.loops.iter().zip(&fb.loops).all(|pair| match pair {
                (Loop::Edges { edges: x }, Loop::Edges { edges: y }) => same_cycle(x, y),
                (Loop::Vertex { vertex: x }, Loop::Vertex { vertex: y }) => bind(*x, *y),
                _ => false,
            })
    });
    let at_same_place = a.vertices.iter().zip(vertices).all(|(x, y)| {
        let Some(y) = y.and_then(|i| b.vertices.get(i as usize)) else { return false };
        let d = (0..3).map(|k| (x.point[k] - y.point[k]).det_powi(2)).sum::<f64>().sqrt();
        d <= x.tolerance + y.tolerance + a.tolerance + b.tolerance
    });
    loops_alike && at_same_place
}

/// Whether two loops walk the same edges: in the same order from some edge on, or in the
/// opposite order with each edge the other way round. SMLib walks a face whose surface it turned
/// (a hole's wall) the other way, starting where it likes; its faces and edges are numbered
/// alike all the same.
fn same_cycle(x: &[solidcore_record::brep::OrientedEdge], y: &[solidcore_record::brep::OrientedEdge]) -> bool {
    let n = x.len();
    if n != y.len() {
        return false;
    }
    let Some(first) = x.first() else { return true };
    let at = |k: usize| y.get(k % n);
    (0..n).filter(|k| at(*k).is_some_and(|e| e.edge == first.edge)).any(|k| {
        let ahead = x.iter().enumerate().all(|(i, u)| at(k + i).is_some_and(|w| w.edge == u.edge && w.forward == u.forward));
        let back = x.iter().enumerate().all(|(i, u)| at(k + n - i).is_some_and(|w| w.edge == u.edge && w.forward != u.forward));
        ahead || back
    })
}

/// The kernel's checks of a saved body's record that the file's own structural checks leave to
/// it ([`solidcore_ops::record_check::geometry`]: frames, planes, placements).
fn check(saved: &Saved) -> Result<()> {
    solidcore_ops::record_check::geometry(&saved.solid).map_err(invalid)
}

/// A stored `record` with no edge or vertex tolerance above the most a body may have
/// ([`solidcraft_smlib::flat::MAX_TOLERANCE`]), which nothing can measure or work on. SolidCraft
/// 0.70.0 saved such bodies: it read very inaccurate STEP parts with tolerances of twice their
/// gaps. Every other record comes back as it is. The second value is what to say of a body whose
/// geometry is further apart than that: it is read back all the same.
pub(crate) fn within_tolerance_limit(mut record: solidcore_record::brep::Brep) -> (solidcore_record::brep::Brep, Option<String>) {
    let most = solidcraft_smlib::flat::MAX_TOLERANCE;
    let mut lowered = false;
    let tolerances = record.edges.iter_mut().map(|e| &mut e.tolerance).chain(record.vertices.iter_mut().map(|v| &mut v.tolerance));
    for tolerance in tolerances.filter(|t| **t > most) {
        *tolerance = most;
        lowered = true;
    }
    let apart = if lowered { solidcore_ops::record_check::agreement(&record).err() } else { None };
    let note = apart.map(|e| format!("some of its edges lie more than {most} mm apart, so work on it may fail: {e}"));
    (record, note)
}

/// How many values `v` is (a collection and each of its items): [`file::MAX_VALUES`] at most.
#[cfg(test)]
fn value_nodes(v: &serde_json::Value) -> usize {
    use serde_json::Value;
    match v {
        Value::Array(a) => a.iter().fold(1usize, |n, v| n.saturating_add(value_nodes(v))),
        Value::Object(o) => o.values().fold(1usize, |n, v| n.saturating_add(value_nodes(v))),
        _ => 1,
    }
}
#[cfg(test)]
mod smlib_import_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use solidcore_record::Vec3;
    use solidcraft_geom::prelude::*;
    use std::sync::Arc;

    /// A 4 x 3 x 2 mm box stored with an edge tolerance over 1 mm, as 0.70.0 stored some imported
    /// parts: read back at 1 mm, it measures 24 mm³. With a corner really 1.2 mm off its edges it
    /// is still read back, and says so.
    #[test]
    fn a_stored_body_with_a_tolerance_over_the_limit_is_still_a_body() {
        let body = crate::box_solid(Vec3::ZERO, Vec3::new(4.0, 3.0, 2.0)).unwrap();
        let mut record = body.record().clone();
        record.edges[0].tolerance = 1.04;
        for v in record.edges[0].vertices {
            record.vertices[v as usize].tolerance = 1.04;
        }
        let back = |record: &solidcore_record::brep::Brep| {
            let stored = Body::from_record(record.clone()).unwrap();
            assert!(crate::measure(&stored).is_err(), "not usable as it is");
            decode_native_body(&encode_native_body(&stored).unwrap()).unwrap()
        };
        let read = back(&record);
        assert!((crate::measure(&read).unwrap().volume - 24.0).abs() < 1e-9);
        assert!(read.import_note.is_none(), "{:?}", read.import_note);

        let corner = record.edges[0].vertices[0] as usize;
        record.vertices[corner].point[2] += 1.2;
        record.vertices[corner].tolerance = 1.5;
        let read = back(&record);
        assert_eq!(read.face_count(), 6);
        assert!(read.import_note.is_some_and(|n| n.contains("more than 1 mm apart")));
    }

    #[test]
    fn prepared_export_preserves_the_two_export_record_and_numbering() {
        let block = crate::box_solid(Vec3::ZERO, Vec3::new(40., 30., 10.)).unwrap();
        let bore = crate::cylinder(Vec3::new(10., 10., -1.), Vec3::Z, 3., 12.).unwrap();
        let cut = crate::boolean(&block, &bore, crate::BoolOp::Cut).unwrap().unwrap();
        for body in [block, bore, cut] {
            for enclosing in [false, true] {
                let input = body.record();
                let old = import_record(input, enclosing).unwrap();
                let expected = numbering(input, &old);
                let (before, indices, _, report) = old.to_native_prepared().unwrap();
                let fresh = import_record(input, enclosing).unwrap();
                let (after, order, _, actual) = fresh.to_native_prepared().unwrap();
                assert_eq!(exported_numbering(input, &after, &order), expected);
                assert_eq!(order, indices);
                assert_eq!(actual, report);
                assert_eq!(serde_json::to_vec(&after).unwrap(), serde_json::to_vec(&before).unwrap());
            }
        }
    }

    #[test]
    fn an_encoded_identity_misses_when_anything_the_encoder_reads_changes() {
        let body = crate::box_solid(Vec3::ZERO, Vec3::new(4.0, 3.0, 2.0)).unwrap();
        let id = encoded_identity(&body);
        let copy = body.clone();
        assert!(id.matches(&copy), "a clone encodes to the same bytes");
        assert_eq!(encode_native_body(&body).unwrap(), encode_native_body(&copy).unwrap());
        assert_eq!(id.bucket(), copy.solid_id());
        let history = <crate::history::History as crate::history::BodyHistory>::identity(&body);
        let faces = body.face_count();
        let changes: Vec<(&str, Body)> = vec![
            ("another record", crate::box_solid(Vec3::ZERO, Vec3::new(4.0, 3.0, 2.0)).unwrap()),
            ("size", Body { size: body.size * 2.0, ..body.clone() }),
            ("colour", body.clone().with_color(Some([0.2, 0.4, 0.6]))),
            (
                "paint",
                body.clone().with_paint(Some(crate::Paint {
                    opacity: 0.5,
                    faces: vec![crate::FacePaint { face: 0, color: [1.0, 0.0, 0.0], opacity: 0.8, name: None }],
                    name: None,
                    layer: None,
                })),
            ),
            ("split lines", Body { splits: Some(Arc::new(vec![vec![Vec3::ZERO, Vec3::new(4.0, 0.0, 0.0)]])), ..body.clone() }),
            ("face sources", Body { face_sources: Some(Arc::new(vec![None; faces])), ..body.clone() }),
            ("kept boundaries", Body { regularization_protected: !body.regularization_protected, ..body.clone() }),
            ("history", Body { history: Some(Arc::new(history.clone())), ..body.clone() }),
        ];
        for (what, changed) in &changes {
            assert!(!id.matches(changed), "a body whose {what} changed must not take the old bytes");
        }
        // The sign of a zero is written, so it is told apart, either way round.
        let black = body.clone().with_color(Some([0.0, 0.0, 0.0]));
        let minus = black.clone().with_color(Some([-0.0, 0.0, 0.0]));
        assert!(!encoded_identity(&black).matches(&minus));
        assert!(!encoded_identity(&minus).matches(&black));
        assert_ne!(encode_native_body(&black).unwrap(), encode_native_body(&minus).unwrap());
        // Equal split lines in another allocation are another identity too (only encoded again).
        let lines = || Some(Arc::new(vec![vec![Vec3::ZERO, Vec3::new(4.0, 0.0, 0.0)]]));
        let split = Body { splits: lines(), ..body.clone() };
        assert!(!encoded_identity(&split).matches(&Body { splits: lines(), ..body.clone() }));
        // The same history, made again: another allocation, so another identity.
        let with_history = Body { history: Some(Arc::new(history.clone())), ..body.clone() };
        let again = Body { history: Some(Arc::new(history)), ..body.clone() };
        assert!(encoded_identity(&with_history).matches(&with_history.clone()));
        assert!(!encoded_identity(&with_history).matches(&again));
        // Once every holder of the body is gone, the identity matches nothing.
        drop((body, copy, changes, with_history, again, black, minus, split));
        assert!(!id.is_alive());
    }

    #[test]
    fn face_edge_numbering_verifies_vertex_permutations_without_geometric_matching() {
        let body = crate::box_solid(Vec3::ZERO, Vec3::new(4.0, 3.0, 2.0)).unwrap();
        let original = body.record();
        let mut permuted = original.clone();
        let count = permuted.vertices.len();
        permuted.vertices.rotate_right(1);
        for edge in &mut permuted.edges {
            for vertex in &mut edge.vertices {
                *vertex = ((*vertex as usize + 1) % count) as u32;
            }
        }
        assert!(same_numbering(original, &permuted));
        // A coordinate match cannot rescue inconsistent endpoint topology.
        let mut inconsistent = permuted.clone();
        inconsistent.edges[0].vertices[0] = inconsistent.edges[0].vertices[1];
        assert!(!same_numbering(original, &inconsistent));
        permuted.vertices[0].point[0] += 1.0;
        assert!(!same_numbering(original, &permuted));
    }

    fn equal(a: &Body, b: &Body) {
        assert_eq!(a.face_count(), b.face_count());
        assert_eq!(a.face_sources, b.face_sources);
        assert_eq!(a.history, b.history);
        assert_eq!(a.paint, b.paint);
        assert_eq!(a.color, b.color);
        assert_eq!(a.splits, b.splits);
        assert_eq!(a.regularization_protected, b.regularization_protected);
        assert_eq!(encode_native_body(a).unwrap(), encode_native_body(b).unwrap());
        let am = crate::measure(a).unwrap();
        let bm = crate::measure(b).unwrap();
        assert!((am.volume - bm.volume).abs() < 1e-7);
    }
    #[test]
    fn native_solids_keep_geometry_metadata_and_later_modelling() {
        let cube = crate::box_solid(Vec3::ZERO, Vec3::new(40., 30., 10.)).unwrap();
        let rounded = crate::fillet(&cube, &[Vec3::new(20., 0., 10.)], 2.).unwrap();
        let bore = crate::cylinder(Vec3::new(10., 10., -1.), Vec3::Z, 3., 12.).unwrap();
        let cut = crate::boolean(&rounded, &bore, crate::BoolOp::Cut).unwrap().unwrap();
        for body in [cube, rounded, cut] {
            let body = body.with_color(Some([0.1, 0.5, 0.9]));
            let bytes = encode_native_body(&body).unwrap();
            assert!(bytes.starts_with(file::MAGIC));
            let decoded = decode_native_body(&bytes).unwrap();
            equal(&body, &decoded);
            let a = crate::boolean(&body, &bore, crate::BoolOp::Cut).unwrap().unwrap();
            let b = crate::boolean(&decoded, &bore, crate::BoolOp::Cut).unwrap().unwrap();
            assert!((crate::measure(&a).unwrap().volume - crate::measure(&b).unwrap().volume).abs() < 1e-7);
        }
    }
    #[test]
    fn native_spheres_tori_and_open_faces_round_trip_without_conversion() {
        let cube = crate::box_solid(Vec3::ZERO, Vec3::new(40., 30., 10.)).unwrap();
        let surface = crate::copy_faces(&cube, &[Vec3::new(20., 15., 10.)]).unwrap();
        let sphere = crate::sphere(Vec3::ZERO, 12.).unwrap();
        let torus = crate::torus(Vec3::ZERO, 20., 4.).unwrap();
        for body in [surface, sphere, torus] {
            let encoded = encode_native_body(&body).unwrap();
            let restored = decode_native_body(&encoded).unwrap();
            assert_eq!(body.is_surface(), restored.is_surface());
            assert_eq!(body.face_count(), restored.face_count());
            assert_eq!(encoded, encode_native_body(&restored).unwrap());
            if !body.is_surface() {
                equal(&body, &restored);
            }
        }
    }

    /// The encoding as it was made before the encoder wrote as it serialized: the whole record as
    /// a JSON value, checked, then written.
    fn encoded_through_a_value(body: &Body) -> Result<Vec<u8>> {
        let runtime = Runtime { size: body.size, coarse_missing: None };
        let saved = Saved { solid: body.record().clone(), metadata: metadata::encode(body)?, runtime };
        check(&saved)?;
        file::check(&saved).map_err(refused)?;
        let value = serde_json::to_value(saved).map_err(invalid)?;
        file::check_value(&value).map_err(refused)?;
        if value_nodes(&value) > file::MAX_VALUES {
            return Err(invalid("value budget"));
        }
        let mut out = file::MAGIC.to_vec();
        file::write_value(&value, &mut out).map_err(refused)?;
        Ok(out)
    }

    /// Written as it serializes, a body's encoding is the bytes its JSON value gave, byte for
    /// byte: plain, blended, cut (history), extruded (face sources), coloured, painted, split
    /// along lines, round (spline forms), open, and placed far off.
    #[test]
    fn the_encoding_is_the_bytes_of_the_record_as_a_json_value() {
        use solidcore_record::{Loop2, Plane, Region2, Vec2};
        let cube = crate::box_solid(Vec3::ZERO, Vec3::new(40., 30., 10.)).unwrap();
        let rounded = crate::fillet(&cube, &[Vec3::new(20., 0., 10.)], 2.).unwrap();
        let bore = crate::cylinder(Vec3::new(10., 10., -1.), Vec3::Z, 3., 12.).unwrap();
        let cut = crate::boolean(&rounded, &bore, crate::BoolOp::Cut).unwrap().unwrap();
        let region = Region2 {
            outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(20., 0.), Vec2::new(20., 20.), Vec2::new(0., 20.)]),
            holes: vec![Loop2::circle(Vec2::new(10., 10.), 4.)],
        };
        let extruded = crate::extrude(&Plane::XY, &[region], 0., 5.).unwrap().remove(0);
        assert!(extruded.face_sources().is_some_and(|s| s.iter().any(Option::is_some)), "an extrusion carries its face sources");
        assert!(cut.history().is_some(), "a cut carries its history");
        let paint = crate::Paint {
            opacity: 0.5,
            faces: vec![crate::FacePaint { face: 1, color: [0.9, 0.1, 0.2], opacity: 0.75, name: None }],
            name: None,
            layer: None,
        };
        let painted = cube.clone().with_color(Some([0.1, 0.5, 0.9])).with_paint(Some(paint));
        let top = (0..cube.face_count()).find(|f| cube.planar_face(*f).is_some_and(|p| p.normal().z > 0.5 && p.origin.z > 9.)).unwrap();
        let split =
            crate::split_faces(&cube, &[top], &crate::SplitTool::Plane(Plane::from_normal(Vec3::new(20., 0., 0.), Vec3::X).unwrap())).unwrap();
        let surface = crate::copy_faces(&cube, &[Vec3::new(20., 15., 10.)]).unwrap();
        let far = crate::transform(&cut, Vec3::new(1.0e6, -2.5e5, 3.0e4), Vec3::ZERO, Vec3::Z, 0.7).unwrap();
        let bodies = [
            cube,
            rounded,
            cut,
            extruded,
            painted,
            split,
            surface,
            crate::sphere(Vec3::ZERO, 12.).unwrap(),
            crate::torus(Vec3::ZERO, 20., 4.).unwrap(),
            far,
        ];
        for (i, body) in bodies.iter().enumerate() {
            assert_eq!(encode_native_body(body).unwrap(), encoded_through_a_value(body).unwrap(), "body {i}");
        }
    }

    #[test]
    fn box_and_fillet_have_stable_wire_records() {
        let cube = crate::box_solid(Vec3::ZERO, Vec3::new(40., 30., 10.)).unwrap();
        let rounded = crate::fillet(&cube, &[Vec3::new(20., 0., 10.)], 2.).unwrap();
        let records: Vec<_> = [cube, rounded]
            .iter()
            .map(|body| {
                let bytes = encode_native_body(body).unwrap();
                assert_eq!(&bytes[..8], b"SCBREP05");
                let mut raw = &bytes[8..];
                let value = file::read_value(&mut raw, &mut 2_000_000).unwrap();
                assert!(raw.is_empty());
                value
            })
            .collect();
        let actual = serde_json::json!(records);
        // An intended change to the wire records rewrites the fixture with NATIVE_BREP_BLESS=1.
        if std::env::var_os("NATIVE_BREP_BLESS").is_some() {
            let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/native/fixtures/box-fillet-v5.json");
            std::fs::write(path, serde_json::to_string_pretty(&actual).unwrap() + "\n").unwrap();
        }
        let expected: Value = serde_json::from_str(include_str!("native/fixtures/box-fillet-v5.json")).unwrap();
        // On a mismatch the records made are printed, so a change can be read (and blessed) from
        // the test's log without a local build.
        if let Err(e) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| compare_wire(&expected, &actual))) {
            eprintln!("WIRE_RECORDS_BEGIN\n{actual}\nWIRE_RECORDS_END");
            std::panic::resume_unwind(e);
        }
    }

    fn compare_wire(expected: &Value, actual: &Value) {
        match (expected, actual) {
            (Value::Number(a), Value::Number(b)) if a.is_f64() && b.is_f64() => {
                let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
                assert!((a - b).abs() <= 1e-10 * a.abs().max(1.), "wire number changed: {a} vs {b}");
            }
            (Value::Array(a), Value::Array(b)) => {
                assert_eq!(a.len(), b.len());
                for (a, b) in a.iter().zip(b) {
                    compare_wire(a, b);
                }
            }
            (Value::Object(a), Value::Object(b)) => {
                assert_eq!(a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>());
                for (key, a) in a {
                    compare_wire(a, &b[key]);
                }
            }
            _ => assert_eq!(expected, actual),
        }
    }

    #[test]
    fn malformed_native_geometry_is_bounded_and_never_panics() {
        let body = crate::box_solid(Vec3::ZERO, Vec3::new(10., 20., 30.)).unwrap();
        let bytes = encode_native_body(&body).unwrap();
        for n in [0, 1, 7, 8, 9, bytes.len() - 1] {
            assert!(decode_native_body(&bytes[..n]).is_err());
        }
        for i in (0..bytes.len()).step_by((bytes.len() / 256).max(1)) {
            let mut bad = bytes.clone();
            bad[i] ^= 0xff;
            assert!(std::panic::catch_unwind(|| decode_native_body(&bad)).is_ok());
        }
        let mut raw = &bytes[8..];
        let value = file::read_value(&mut raw, &mut 2_000_000).unwrap();
        for key in ["vertices", "index"] {
            let mut v = value.clone();
            if key == "vertices" {
                v["solid"]["edges"][0]["vertices"] = serde_json::json!([u64::MAX, 0]);
            } else {
                v["solid"]["faces"][0]["loops"][0]["edges"][0]["edge"] = serde_json::json!(u64::MAX);
            }
            let mut bad = file::MAGIC.to_vec();
            file::write_value(&v, &mut bad).unwrap();
            assert!(decode_native_body(&bad).is_err());
        }
        let mut huge = file::MAGIC.to_vec();
        huge.push(7);
        huge.extend(u32::MAX.to_le_bytes());
        assert!(decode_native_body(&huge).is_err());
    }

    #[test]
    fn a_kernel_body_past_the_file_item_budget_is_taken_and_a_file_of_it_refused() {
        // The box with its first edge a polyline of the file item budget's worth of points: a
        // record the kernel's own operations may make (#3992), and more than a file may carry.
        let body = crate::box_solid(Vec3::ZERO, Vec3::new(10., 20., 30.)).unwrap();
        let mut record = body.record().clone();
        let [t0, t1] = record.edges[0].interval;
        let n = solidcore_record::brep::MAX_ITEMS;
        let points = (0..n).map(|i| [i as f64 * 1e-6, 0., 0.]).collect();
        record.edges[0].curve = solidcore_record::brep::Curve::Polyline { points };
        assert!(t0 >= 0.0 && t1 <= (n - 1) as f64);
        Body::from_record(record.clone()).unwrap();
        let saved = Saved { solid: record, metadata: metadata::encode(&body).unwrap(), runtime: Runtime { size: 0.0, coarse_missing: None } };
        let refused = file::check(&saved).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(refused.contains("item budget"), "{refused}");
    }

    #[test]
    fn native_preserves_face_appearance_and_authored_boundaries() {
        let mut body = crate::box_solid(Vec3::new(1., 2., 3.), Vec3::new(10., 20., 30.)).unwrap().with_paint(Some(crate::Paint {
            opacity: 0.7,
            faces: vec![crate::FacePaint { face: 2, color: [0.25, 0.5, 0.75], opacity: 0.6, name: None }],
            name: None,
            layer: None,
        }));
        body.splits = Some(Arc::new(vec![vec![Vec3::new(1., 2., 3.), Vec3::new(11., 2., 3.)]]));
        body.regularization_protected = true;
        let restored = decode_native_body(&encode_native_body(&body).unwrap()).unwrap();
        equal(&body, &restored);
    }

    #[test]
    fn encode_native_body_does_not_materialize_lazy_move() {
        let base = crate::box_solid(Vec3::ZERO, Vec3::new(40., 30., 10.)).unwrap();
        let source = Body::from_record_unheld(base.record().clone()).unwrap();
        let placed = crate::transform(&source, Vec3::new(100.0, -50.0, 25.0), Vec3::ZERO, Vec3::Z, 0.7).unwrap();
        assert!(placed.record.pending() && !placed.lazy_move_made(), "precondition: lazy placement starts unmaterialized");
        assert!(matches!(placed.try_record_uncached().unwrap(), std::borrow::Cow::Owned(_)));
        assert!(placed.record.pending() && !placed.lazy_move_made(), "try_record_uncached must leave LazyMove::made empty");

        let uncached_bytes = encode_native_body(&placed).unwrap();
        assert!(placed.record.pending() && !placed.lazy_move_made(), "encode_native_body must not materialize LazyMove::made");

        let materialized = placed.record();
        assert!(!placed.record.pending() && placed.lazy_move_made(), "record() materializes LazyMove::made");
        let cached_cow = placed.try_record_uncached().unwrap();
        assert!(matches!(cached_cow, std::borrow::Cow::Borrowed(_)));
        assert!(std::ptr::eq(cached_cow.as_ref(), materialized), "try_record_uncached borrows an already-materialized LazyMove");

        let cached_bytes = encode_native_body(&placed).unwrap();
        assert_eq!(uncached_bytes, cached_bytes, "uncached and materialized encodings must be bit-for-bit identical");

        let decoded = decode_native_body(&uncached_bytes).unwrap();
        assert_eq!(decoded.record(), materialized);
    }

    #[test]
    fn encode_native_body_refuses_cancelled_offset_proof_on_lazy_move() {
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
        let (a, b, k) = (20.0, 14.0, 0.5523);
        let q = |x: f64, y: f64| Vec2::new(x, y);
        let segs = vec![
            Seg2::Cubic { p0: q(a, 0.0), p1: q(a, b * k), p2: q(a * k, b), p3: q(0.0, b) },
            Seg2::Cubic { p0: q(0.0, b), p1: q(-a * k, b), p2: q(-a, b * k), p3: q(-a, 0.0) },
            Seg2::Cubic { p0: q(-a, 0.0), p1: q(-a, -b * k), p2: q(-a * k, -b), p3: q(0.0, -b) },
            Seg2::Cubic { p0: q(0.0, -b), p1: q(a * k, -b), p2: q(a, -b * k), p3: q(a, 0.0) },
        ];
        let region = Region2 { outer: Loop2 { segs }, holes: vec![] };
        let oval = crate::extrude(&Plane::XY, &[region], 0.0, 10.0).unwrap().pop().unwrap();
        let body = crate::shell(&oval, &[Vec3::new(0.0, 0.0, 10.0)], 1.0).unwrap();
        let (c, s) = (17f64.to_radians().det_cos(), 17f64.to_radians().det_sin());
        let turn = [[1., 0., 0., 0.], [0., c, s, 0.], [0., -s, c, 0.], [0., 0., 0., 1.]];
        let placed = crate::transform_matrix(&body, turn).unwrap();
        assert!(placed.record.pending() && !placed.lazy_move_made());

        let stop = crate::Stop::new();
        stop.stop();
        let stopped = stop.within(|| encode_native_body(&placed));
        assert!(matches!(stopped, Err(KernelError::Stopped(_))), "{stopped:?}");
        assert!(placed.record.pending() && !placed.lazy_move_made(), "cancelled encode must leave LazyMove::made empty");

        let uncached_bytes = encode_native_body(&placed).unwrap();
        assert!(placed.record.pending() && !placed.lazy_move_made());
        let _ = placed.record();
        let cached_bytes = encode_native_body(&placed).unwrap();
        assert_eq!(uncached_bytes, cached_bytes, "uncached and materialized offset encodings must match bit-for-bit");

        // A Stop pressed when `LazyMove::record()` is first called must not strip offset
        // definitions from the cached record (`made`): encoding afterwards must match a clean
        // placement bit-for-bit.
        let placed_after_stop = crate::transform_matrix(&body, turn).unwrap();
        let placed_clean = crate::transform_matrix(&body, turn).unwrap();
        let _ = stop.within(|| placed_after_stop.record());
        let bytes_after_stop = encode_native_body(&placed_after_stop).unwrap();
        let bytes_clean = encode_native_body(&placed_clean).unwrap();
        assert_eq!(bytes_after_stop, bytes_clean, "stopped LazyMove::record() must keep offset definitions");

        // A non-Stop offset-bound proof error in `moved_strict` falls back to keeping the face's
        // net alone (just like `moved`) rather than refusing to save the body.
        let mut bad = body.record().clone();
        let mut corrupted = false;
        for f in &mut bad.faces {
            if let solidcore_record::brep::Surface::Blend { definition } = &f.surface
                && matches!(definition.as_ref(), solidcore_record::brep::blend::BlendDefinition::Offset(_))
                && f.nurbs.is_some()
            {
                f.nurbs = Some(solidcore_record::brep::Surface::Plane { origin: [0.0; 3], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] }.into());
                corrupted = true;
                break;
            }
        }
        assert!(corrupted, "oval shell should have an offset face with a NURBS net");
        let motion = crate::placement::Rigid::of_matrix(&turn).unwrap();
        let strict = crate::placement::moved_strict(&bad, &motion).expect("rigid move succeeds").expect("non-Stop proof error falls back to net");
        let plain = crate::placement::moved(&bad, &motion).expect("plain rigid move succeeds");
        assert_eq!(strict, plain, "moved_strict must match moved on non-Stop offset-bound proof errors");
    }

    #[test]
    fn record_uncached_borrows_ready_and_preserves_chained_lazy_moves() {
        let base = crate::cylinder(Vec3::ZERO, Vec3::Z, 8.0, 24.0).unwrap();
        let ready = Body::from_record_unheld(base.record().clone()).unwrap();
        let ready_cow = ready.try_record_uncached().unwrap();
        assert!(matches!(ready_cow, std::borrow::Cow::Borrowed(_)));
        assert!(std::ptr::eq(ready_cow.as_ref(), ready.record()), "ready record must be borrowed without cloning");

        let once = crate::transform(&ready, Vec3::new(15.0, 20.0, -5.0), Vec3::ZERO, Vec3::X, 0.4).unwrap();
        let twice = crate::transform(&once, Vec3::new(-30.0, 10.0, 40.0), Vec3::ZERO, Vec3::Y, -0.9).unwrap();
        assert!(once.record.pending() && twice.record.pending());

        let uncached_bytes = encode_native_body(&twice).unwrap();
        assert!(once.record.pending() && !once.lazy_move_made(), "encoding a chained placement must not materialize the intermediate placement");
        assert!(twice.record.pending() && !twice.lazy_move_made(), "encoding a chained placement must not materialize the final placement");

        let _ = twice.record();
        assert!(twice.lazy_move_made() && !once.lazy_move_made());
        let cached_bytes = encode_native_body(&twice).unwrap();
        assert_eq!(uncached_bytes, cached_bytes, "chained lazy placement must encode bit-for-bit identically");
    }

    /// #28645: the queries that only read a body's record borrow it ([`Body::try_record`]) where
    /// they copied it ([`brep_record`]).
    mod borrowed_record {
        use super::*;

        fn copies() -> usize {
            RECORD_COPIES.with(std::cell::Cell::get)
        }

        /// `edge_path` before #28645, on a copy of the record.
        fn edge_path_copied(body: &Body, edge: usize) -> Result<Vec<crate::PathSeg>> {
            let record = brep_record(body)?;
            let e = record.edges.get(edge).ok_or_else(|| crate::KernelError::Invalid(format!("the body has no edge {edge}")))?;
            crate::curve_path(e.parameters(), e.interval)
        }

        /// `validity`'s record check and `largest_gap` before #28645, on a copy of the record.
        fn checks_copied(body: &Body) -> String {
            let record = brep_record(body).map_err(|e| e.to_string());
            let checked = record.as_ref().map_err(Clone::clone).and_then(|r| {
                solidcore_ops::record_check::validate_built(r).map_err(|e| format!("structure: {e}"))?;
                solidcore_ops::record_check::agreement(r).map_err(|e| format!("geometry: {e}"))
            });
            let gap = record.and_then(|r| solidcore_ops::record_check::largest_gap(&r).map_err(|e| e.to_string()));
            let gap = gap.map(|g| g.map(|g| g.gap.to_bits()));
            format!("{checked:?} {gap:?}")
        }

        fn checks(body: &Body) -> String {
            let gap = crate::largest_gap(body).map(|g| g.map(f64::to_bits));
            format!("{:?} {gap:?}", crate::validity(body).record)
        }

        fn bodies() -> Vec<Body> {
            let cube = crate::box_solid(Vec3::ZERO, Vec3::new(40., 30., 10.)).unwrap();
            let rounded = crate::fillet(&cube, &[Vec3::new(20., 0., 10.)], 2.).unwrap();
            let mut out = vec![cube, rounded, crate::sphere(Vec3::ZERO, 12.).unwrap(), crate::torus(Vec3::ZERO, 20., 4.).unwrap()];
            // Boxes with a hole somewhere in them, from a fixed seed.
            let mut seed = 28645u64;
            let mut next = || {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                (seed >> 11) as f64 / (1u64 << 53) as f64
            };
            for _ in 0..4 {
                let (l, w) = (20. + 40. * next(), 20. + 40. * next());
                let plate = crate::box_solid(Vec3::ZERO, Vec3::new(l, w, 5. + 10. * next())).unwrap();
                let at = Vec3::new(5. + (l - 10.) * next(), 5. + (w - 10.) * next(), -1.);
                let bore = crate::cylinder(at, Vec3::Z, 1. + 2. * next(), 30.).unwrap();
                out.push(crate::boolean(&plate, &bore, crate::BoolOp::Cut).unwrap().unwrap());
            }
            out
        }

        #[test]
        fn read_only_callers_answer_as_before_without_copying_the_record() {
            let mesh = crate::mesh_body(&[Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z], &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]).unwrap();
            let mut bodies = bodies();
            bodies.push(mesh);
            let (mut old, mut new, mut expected) = (0, 0, 0);
            for body in &bodies {
                // A copy per edge read and one per check; none of a mesh body, refused first.
                if !body.is_mesh() {
                    expected += body.record().edges.len() + 2;
                }
                // Every edge, and one past the last.
                for e in 0..=body.record().edges.len() {
                    let before = copies();
                    let was = format!("{:?}", edge_path_copied(body, e));
                    old += copies() - before;
                    let before = copies();
                    assert_eq!(format!("{:?}", crate::edge_path(body, e)), was, "edge {e}");
                    new += copies() - before;
                }
                let before = copies();
                let was = checks_copied(body);
                old += copies() - before;
                let before = copies();
                assert_eq!(checks(body), was);
                new += copies() - before;
            }
            assert!(expected > 50, "{expected}");
            assert_eq!((old, new), (expected, 0));
        }
    }
}
