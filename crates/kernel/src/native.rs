//! SolidCraft native, versioned binary geometry. No STEP conversion or display meshes.
//! Exact: a decoded body is the encoded one, as the kernel that holds it stored it.
use crate::{Body, KernelError, Result, guard};

mod metadata;
mod preview;
#[cfg(test)]
mod saved_before_scx_tests;
mod wire;
pub use preview::native_preview_mesh;

/// The most bytes a stored body may have.
pub const MAX_BYTES: usize = 256 << 20;
/// The most faces or edges in one stored body.
pub const MAX_ITEMS: usize = 1_000_000;
/// The most bytes of a stored body's header (its kernel, size and metadata).
const MAX_HEADER: usize = 64 << 20;

fn invalid(detail: impl std::fmt::Display) -> KernelError {
    KernelError::Invalid(format!("native B-rep: {detail}"))
}

/// Explicit topology, spatial geometry, construction certificates and history, exactly: the
/// body as its kernel stores it, and what it carries. Failure is a cache miss at the IO
/// boundary, never a failed document save.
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
        if body.face_count() > MAX_ITEMS || body.edge_count() > MAX_ITEMS {
            return Err(invalid("native geometry budget"));
        }
        let stored = held_store(body)?;
        encode_held(body, &stored)
    })
}

/// What [`encode_native_body`] writes a body from, held weakly, so a cache of encoded bodies
/// keyed by it hits only for a body that encodes to the very same bytes (main #34714, #28222). It
/// is built here, beside the encoder, from every field the encoder reads: the body as its kernel
/// holds it (stored by [`held_store`]), its size, colour, paint, split lines, face sources,
/// history and protection ([`metadata::encode`]). A field the encoder starts to read joins it
/// here: [`encoded_identity`] names every field of [`Body`].
///
/// It holds weak references only ([`crate::body::WeakBodyIdentity`] and the history's), so it
/// keeps no body alive; while it lives no allocation it names can be reused or changed in place,
/// so a pointer it matches is the value it saw.
#[derive(Clone, Debug)]
pub struct EncodedIdentity {
    body: crate::body::WeakBodyIdentity,
    size: u64,
    /// The colour's bits: the encoder writes the sign of a zero, which `==` does not tell.
    color: Option<[u32; 3]>,
    history: Option<std::sync::Weak<crate::history::History>>,
    bucket: usize,
}

impl EncodedIdentity {
    /// Whether `body` encodes to the bytes the body this identity came from encoded to.
    #[must_use]
    pub fn matches(&self, body: &Body) -> bool {
        let history = match (&self.history, &body.history) {
            (Some(a), Some(b)) => std::ptr::eq(a.as_ptr(), std::sync::Arc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        };
        self.body.matches(body) && self.size == body.size.to_bits() && self.color == body.color.map(|c| c.map(f32::to_bits)) && history
    }

    /// Whether the body this identity came from is still alive anywhere.
    #[must_use]
    pub fn is_alive(&self) -> bool {
        self.body.is_alive()
    }

    /// A key to file the identity under: the body's [`Body::solid_id`] when it was taken.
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
        // Written: [`Body::weak_identity`] holds these (the held body by its shared scx body).
        held: _,
        mesh: _,
        paint: _,
        splits: _,
        face_sources: _,
        regularization_protected: _,
        // Written: held here, by bits or by allocation.
        color: _,
        size: _,
        history: _,
        // Never read by the encoder: worked out from the body, kept for answers or display.
        taken: _,
        mass: _,
        volume: _,
        said_volume: _,
        bounds: _,
        placed: _,
        topo: _,
        ray_tolerance: _,
        face_areas: _,
        display_of: _,
        meshes: _,
        rounds: _,
        rounds_extended: _,
        material: _,
    } = body;
    EncodedIdentity {
        body: body.weak_identity(),
        size: body.size.to_bits(),
        color: body.color.map(|c| c.map(f32::to_bits)),
        history: body.history.as_ref().map(std::sync::Arc::downgrade),
        bucket: body.solid_id(),
    }
}

/// The first eight bytes of a stored body ([`encode_held`]).
pub(crate) const HELD_MAGIC: &[u8; 8] = b"SCHELD02";

/// What the kernel holding `body` stores it as ([`solidcraft_kernel_api::HeldBody::store`]),
/// with its name. A kernel that fails to store its body, or stores none, is a cache miss: the
/// body is left out and replayed.
fn held_store(body: &Body) -> Result<(&'static str, solidcraft_kernel_api::StoredBody)> {
    let held = body.held_body().ok_or_else(|| invalid("a body no kernel holds"))?;
    match held.store() {
        None => Err(invalid(format!("{}: the kernel does not store its bodies", held.backend()))),
        Some(Ok(stored)) => Ok((held.backend().0, stored)),
        Some(Err(e)) => Err(invalid(format!("{}: the body could not be stored in its kernel's form ({e})", held.backend()))),
    }
}

/// A body as the model cache keeps it: [`HELD_MAGIC`], the header's length (four bytes, little
/// endian), the header as JSON (the kernel's name and version, the body's measured size and its
/// metadata), then the kernel's own bytes to the end.
fn encode_held(body: &Body, (kernel, stored): &(&'static str, solidcraft_kernel_api::StoredBody)) -> Result<Vec<u8>> {
    let header = serde_json::json!({
        "kernel": kernel,
        "version": stored.version,
        "size": body.size,
        "metadata": serde_json::to_value(metadata::encode(body)?).map_err(invalid)?,
    });
    let text = serde_json::to_vec(&header).map_err(invalid)?;
    if text.len() > MAX_HEADER {
        return Err(invalid("header size"));
    }
    let length = u32::try_from(text.len()).map_err(|_| invalid("header size"))?;
    let mut out = HELD_MAGIC.to_vec();
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(&text);
    out.extend_from_slice(&stored.bytes);
    if out.len() > MAX_BYTES {
        return Err(invalid("version or size"));
    }
    Ok(out)
}

/// The body [`encode_held`] wrote, read back by the kernel that holds it: `Err` (a cache miss:
/// the design replays) when this build has no such kernel, another version of it wrote the body,
/// or the kernel or its metadata refuses it. `by_any`: a saved design's body is asked for, which
/// another version of the scx kernel may have written ([`decode_saved_body`]).
fn decode_held(bytes: &[u8], by_any: bool) -> Result<SavedBody> {
    if bytes.len() > MAX_BYTES {
        return Err(invalid("version or size"));
    }
    let rest = bytes.get(HELD_MAGIC.len()..).ok_or_else(|| invalid("header"))?;
    let (length, rest) = rest.split_first_chunk::<4>().ok_or_else(|| invalid("header"))?;
    let length = usize::try_from(u32::from_le_bytes(*length)).map_err(|_| invalid("header"))?;
    if length > MAX_HEADER {
        return Err(invalid("header size"));
    }
    let (text, input) = rest.split_at_checked(length).ok_or_else(|| invalid("header"))?;
    let header: serde_json::Value = serde_json::from_slice(text).map_err(invalid)?;
    let text = |key: &str| header.get(key).and_then(serde_json::Value::as_str).ok_or_else(|| invalid(format!("held body {key}")));
    let (kernel, version) = (text("kernel")?, text("version")?);
    let size =
        header.get("size").and_then(serde_json::Value::as_f64).filter(|s| s.is_finite() && *s >= 0.0).ok_or_else(|| invalid("runtime values"))?;
    let mut saved: wire::Metadata =
        serde_json::from_value(header.get("metadata").cloned().ok_or_else(|| invalid("held body metadata"))?).map_err(invalid)?;
    let stored = solidcraft_kernel_api::StoredBody { version: version.to_owned(), bytes: input.to_vec() };
    let mut body = if by_any && kernel == crate::scx::NAME {
        Body::held(crate::scx::queries::restore_saved(&stored).map_err(KernelError::from)?)
    } else {
        restore(kernel, &stored)?
    };
    let whole = !by_any || leave_out_poles(&mut saved, &body, version);
    check_held_metadata(&saved, body.face_count(), body.edge_count())?;
    if size > 0.0 {
        body.size = size;
    }
    metadata::apply(&mut body, saved)?;
    Ok(SavedBody { body, same_faces: true, whole, shown_wrong: false })
}

/// The last record format of scx's that builds which counted poles as edges wrote (round 41).
const POLES_WERE_EDGES: u32 = 27;

/// The number of scx's record format in what a body's header says stored it
/// (`scx <version> scx-record <format> epoch <digest>`).
fn record_format(version: &str) -> Option<u32> {
    version.split_once(" scx-record ")?.1.split(' ').next()?.parse().ok()
}

/// Builds on scx up to round 41 counted an edge collapsed to a point (a ball's pole, a cone's apex) as
/// an edge of the body, in its place among the others by id; since then it is none (behaviour decision
/// 57). Brings the history such a build (`version`) saved with `body` to today's count: the entries of
/// the body's own poles are left out, and every other entry stays with its own edge. Where the
/// history names edges of the bodies it was built from, whose poles are not known here, all of it is
/// left out rather than taken by a number that may be another edge's. Returns whether it was kept.
fn leave_out_poles(saved: &mut wire::Metadata, body: &Body, version: &str) -> bool {
    if record_format(version).is_none_or(|format| format > POLES_WERE_EDGES) {
        return true;
    }
    let Some(history) = &mut saved.history else { return true };
    let of_edge = |o: &wire::FaceOrigin| matches!(o, wire::FaceOrigin::Edge { .. });
    let names_edges = history.faces.iter().any(|f| f.origins.iter().any(of_edge))
        || history.edges.iter().flat_map(|e| &e.origins).any(|o| match o {
            wire::EdgeOrigin::Edge { .. } => true,
            wire::EdgeOrigin::Meeting { sides } => sides.iter().flatten().any(of_edge),
        });
    let Ok(brep) = body.scx() else { return true };
    let kept: Vec<bool> = brep.edges().map(|e| !matches!(e.shape(), scx_brep::EdgeShape::Collapsed)).collect();
    // Another length is damage, which `check_held_metadata` refuses.
    if history.edges.len() != kept.len() {
        return true;
    }
    if names_edges {
        saved.history = None;
        return false;
    }
    let mut kept = kept.into_iter();
    history.edges.retain(|_| kept.next().unwrap_or(true));
    true
}

/// The body `kernel` stored as `stored`, held by that kernel again: `Err` when this build has
/// no such kernel or the kernel refuses it (another version of it wrote it, say).
fn restore(kernel: &str, stored: &solidcraft_kernel_api::StoredBody) -> Result<Body> {
    use solidcraft_kernel_api::HeldKernel;
    if kernel == crate::scx::NAME {
        let held = crate::scx::ScxKernel.restore(stored).ok_or_else(|| invalid("the scx kernel stores no bodies"))?;
        return Ok(Body::held(held.map_err(KernelError::from)?));
    }
    // A kernel the composition root registered reads back what it stored.
    let active = crate::route::held_kernel::active_kernel();
    if let Some(held) =
        crate::route::held_kernel::run_with(&*active, "restore a stored body", |k| if k.backend().0 == kernel { k.restore(stored) } else { None })
    {
        return Ok(Body::held(held?));
    }
    Err(invalid(format!("a body of the kernel `{kernel}`, which this build does not have")))
}

/// A saved body's value tree as JSON, the form its metadata's records read from. A float JSON
/// cannot hold (not finite) would become null, but `solidcraft_solidcore_compat`'s reader refuses those before
/// this sees the tree, so none reaches here.
fn json_of_saved(v: &solidcraft_solidcore_compat::Value) -> serde_json::Value {
    use solidcraft_solidcore_compat::Value as V;
    match v {
        V::Null => serde_json::Value::Null,
        V::Bool(b) => (*b).into(),
        V::Negative(n) => (*n).into(),
        V::Unsigned(n) => (*n).into(),
        V::Float(x) => serde_json::Number::from_f64(*x).map_or(serde_json::Value::Null, serde_json::Value::Number),
        V::Text(t) => t.clone().into(),
        V::Array(a) => a.iter().map(json_of_saved).collect(),
        V::Object(o) => o.iter().map(|(k, v)| (k.to_owned(), json_of_saved(v))).collect::<serde_json::Map<_, _>>().into(),
    }
}

/// The metadata's references into a body of `faces` faces and `edges` edges (the restored body, or
/// for one saved before scx its own record): every face source, history entry and painted face
/// names a face (and edge) it has.
fn check_held_metadata(saved: &wire::Metadata, faces: usize, edges: usize) -> Result<()> {
    if saved.version != wire::VERSION {
        return Err(invalid("metadata version"));
    }
    if saved.face_sources.as_ref().is_some_and(|s| s.len() != faces) {
        return Err(invalid("face source count"));
    }
    if let Some(history) = &saved.history
        && (history.faces.len() != faces
            || history.edges.len() != edges
            || history.operands as usize > MAX_ITEMS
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

/// The scx body of a solid body, as an owned copy. Mesh bodies have none.
#[track_caller]
pub fn brep_record(body: &Body) -> Result<scx_brep::Brep> {
    let _span = solidcraft_profile::span("kernel", "brep_record");
    if body.mesh.is_some() {
        return Err(invalid("mesh bodies are source blobs, not B-rep"));
    }
    Ok(body.scx()?.clone())
}

/// The body as a B-rep record export reads it: the scx body it holds (another kernel's handed
/// over), shared rather than copied, with no history; refused for a mesh body as
/// [`brep_record`] refuses it.
pub fn brep_body(body: &Body) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "brep_record");
    if body.mesh.is_some() {
        return Err(invalid("mesh bodies are source blobs, not B-rep"));
    }
    Ok(body.scx_held()?.as_body())
}

/// [`brep_record`] shared with the body rather than copied: the scx body it holds.
pub fn shared_brep_record(body: &Body) -> Result<std::sync::Arc<scx_brep::Brep>> {
    let _span = solidcraft_profile::span("kernel", "brep_record");
    if body.mesh.is_some() {
        return Err(invalid("mesh bodies are source blobs, not B-rep"));
    }
    Ok(body.scx_held()?.shared().clone())
}

/// The first eight bytes of a body SolidCraft saved before scx (solidcore's form).
const SAVED_BEFORE_SCX: &[u8; 8] = b"SCBREP05";

/// A body read from a saved design ([`decode_saved_body`]).
#[derive(Clone, Debug)]
pub struct SavedBody {
    pub body: Body,
    /// Whether the body's faces are the saved ones, in the saved order, so that what the design
    /// kept beside the body by face number (its face names) is still of these faces.
    pub same_faces: bool,
    /// Whether all the record kept came with the shape: `false` when its history, and perhaps
    /// what it kept of each face, was left out because opening the shape changed its faces or edges.
    pub whole: bool,
    /// Whether the version that saved it showed it at another size than it has: it trimmed a rounded
    /// face further than once round (#42759). It is read at its right size.
    pub shown_wrong: bool,
}

/// Decode bounded untrusted data. Validate indices before topology extraction.
/// Only a caller that has checked who produced the data may treat it as evaluated geometry.
///
/// This is what every cache reads by: a body another version of the scx kernel wrote is refused,
/// for it is not what this build computes. See [`decode_saved_body`] for a saved design's own body.
pub fn decode_native_body(bytes: &[u8]) -> Result<Body> {
    decode(bytes, false).map(|read| read.body)
}

/// The body a saved design keeps, whichever version of SolidCraft wrote it, saying whether its
/// faces are still the saved ones. It is what the design was saved with, never what this build
/// computes, so no cache reads by it ([`decode_native_body`]).
///
/// One another version on scx wrote is read where scx reads its record (behaviour decision 174).
/// scx proves a surface's net again on reading: one it cannot prove is refused, never another shape.
///
/// A body saved before scx is opened by `solidcraft_solidcore_compat` ([`crate::scx::read_saved`]). Its metadata
/// (face sources, history, paint) counts the record's own faces and edges: one that does not fit
/// the record is corrupt and refused. Opening the shape may join or cut faces and edges; a body is
/// never lost for its history then: the shape is kept, and what counts the changed faces or edges
/// is left out, never matched by a guess. (Where one face or edge became one, the ids scx reports
/// would prove which: that part could be carried over; nothing does so yet.)
pub fn decode_saved_body(bytes: &[u8]) -> Result<SavedBody> {
    decode(bytes, true)
}

fn decode(bytes: &[u8], by_any: bool) -> Result<SavedBody> {
    let _span = solidcraft_profile::span("kernel", "decode_native_body");
    if bytes.starts_with(HELD_MAGIC) {
        return guard("decode native B-rep", || decode_held(bytes, by_any));
    }
    if bytes.starts_with(SAVED_BEFORE_SCX) {
        if bytes.len() > MAX_BYTES {
            return Err(invalid("version or size"));
        }
        return guard("decode native B-rep", || {
            let opened = crate::scx::read_saved(bytes)?;
            let mut body = Body::of_scx(opened.body);
            // `read_saved` above has already required `metadata` and `runtime` (solidcraft_solidcore_compat's
            // `Saved` reads both), so a record without them never opens, as before this change.
            let tree = solidcraft_solidcore_compat::decode_value(bytes, &solidcraft_solidcore_compat::Limits::FORMAT).map_err(invalid)?;
            let field = |key: &str| match &tree {
                solidcraft_solidcore_compat::Value::Object(o) => o.get(key).map(json_of_saved),
                _ => None,
            };
            let mut saved: wire::Metadata = serde_json::from_value(field("metadata").ok_or_else(|| invalid("saved metadata"))?).map_err(invalid)?;
            let solid = field("solid").ok_or_else(|| invalid("saved record"))?;
            let count = |key: &str| solid.get(key).and_then(serde_json::Value::as_array).map(Vec::len).ok_or_else(|| invalid("saved record"));
            check_held_metadata(&saved, count("faces")?, count("edges")?)?;
            let whole = opened.faces && opened.edges;
            if !whole {
                saved.history = None;
            }
            if !opened.faces {
                saved.face_sources = None;
                if let Some(paint) = &mut saved.paint {
                    paint.faces.clear();
                }
            }
            let size = field("runtime").and_then(|r| r.get("size").and_then(serde_json::Value::as_f64)).unwrap_or(0.0);
            if size.is_finite() && size > 0.0 {
                body.size = size;
            }
            metadata::apply(&mut body, saved)?;
            Ok(SavedBody { body, same_faces: opened.faces, whole, shown_wrong: opened.past_a_turn })
        });
    }
    Err(invalid("version or size"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_values::Vec3;
    use std::sync::Arc;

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
            assert!(bytes.starts_with(HELD_MAGIC));
            let decoded = decode_native_body(&bytes).unwrap();
            equal(&body, &decoded);
            let a = crate::boolean(&body, &bore, crate::BoolOp::Cut).unwrap().unwrap();
            let b = crate::boolean(&decoded, &bore, crate::BoolOp::Cut).unwrap().unwrap();
            assert!((crate::measure(&a).unwrap().volume - crate::measure(&b).unwrap().volume).abs() < 1e-7);
        }
    }

    /// A body another version on scx stored is no cache's: it is what that version computed. A saved design's
    /// own body is read all the same (behaviour decision 174), and one no version on scx stored is not.
    #[test]
    fn a_body_another_scx_stored_is_read_as_a_designs_own_and_never_as_a_caches() {
        let body = crate::box_solid(Vec3::ZERO, Vec3::new(10., 20., 30.)).unwrap();
        let bytes = encode_native_body(&body).unwrap();
        let stored_by = |who: &str| {
            let here = format!("scx {} {}", env!("CARGO_PKG_VERSION"), crate::results_key());
            let at = bytes.windows(here.len()).position(|w| w == here.as_bytes()).unwrap();
            assert!(who.len() <= here.len());
            let mut other = bytes.clone();
            other.splice(at..at + here.len(), format!("{who:<width$}", width = here.len()).into_bytes());
            other
        };
        let other = stored_by("scx 0.69.0 scx-record 27 epoch other");
        assert!(decode_native_body(&other).is_err());
        let read = decode_saved_body(&other).unwrap();
        assert!(read.same_faces && read.whole);
        equal(&body, &read.body);
        assert!(decode_saved_body(&stored_by("another kernel 1")).is_err());
        // The same scx with another reader of bodies saved before scx: that body may have come from it.
        let other_reader = crate::results_key_of(&crate::scx_epoch(), &"0".repeat(32));
        let other = stored_by(&format!("scx {} {other_reader}", env!("CARGO_PKG_VERSION")));
        assert!(decode_native_body(&other).is_err());
        assert!(decode_saved_body(&other).unwrap().same_faces);
    }

    /// A ball, as a build that counted poles as edges saved it: its history has an entry more for each
    /// pole. Read as a saved design's, each edge keeps its own entry. A history that names edges of
    /// the bodies it was built from is left out, and another count is damage still.
    #[test]
    fn a_history_saved_while_poles_were_edges_keeps_each_edges_own_entry() {
        let (old, new) = ("scx 0.69.0 scx-record 27 epoch a", "scx 0.70.0 scx-record 31 epoch a");
        let body = crate::sphere(Vec3::ZERO, 12.).unwrap();
        let entry = |n: u32| wire::EdgeHistory {
            faces: vec![0],
            origins: vec![wire::EdgeOrigin::Meeting { sides: [vec![wire::FaceOrigin::Profile { segment: n }], vec![]] }],
        };
        let face = wire::FaceHistory { origins: vec![wire::FaceOrigin::Profile { segment: 0 }], change: wire::Change::Generated };
        let collapsed: Vec<bool> = body.scx().unwrap().edges().map(|e| matches!(e.shape(), scx_brep::EdgeShape::Collapsed)).collect();
        assert_eq!((collapsed.iter().filter(|c| **c).count(), collapsed.len() - body.edge_count()), (2, 2), "the ball's two poles");
        let edges: Vec<wire::EdgeHistory> = (0_u32..).zip(&collapsed).map(|(n, _)| entry(n)).collect();
        let saved = wire::Metadata {
            version: wire::VERSION,
            color: None,
            paint: None,
            boundaries: None,
            face_sources: None,
            history: Some(wire::History { operands: 0, faces: vec![face; body.face_count()], edges }),
            preserve_boundaries: false,
        };
        let fits = |m: &wire::Metadata| check_held_metadata(m, body.face_count(), body.edge_count()).is_ok();
        assert!(!fits(&saved));
        let mut read = saved.clone();
        assert!(leave_out_poles(&mut read, &body, old) && fits(&read));
        let want: Vec<wire::EdgeHistory> = (0_u32..).zip(&collapsed).filter(|(_, c)| !**c).map(|(n, _)| entry(n)).collect();
        assert_eq!(read.history.unwrap().edges, want);
        // A build since then never counted them: a count that is off is damage.
        let mut read = saved.clone();
        assert!(leave_out_poles(&mut read, &body, new) && !fits(&read));
        let mut read = saved.clone();
        read.history.as_mut().unwrap().edges.push(entry(9));
        assert!(leave_out_poles(&mut read, &body, old) && !fits(&read));
        let mut read = saved;
        read.history.as_mut().unwrap().edges[0].origins = vec![wire::EdgeOrigin::Edge { operand: 0, edge: 3 }];
        assert!(!leave_out_poles(&mut read, &body, old) && read.history.is_none());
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

    #[test]
    fn malformed_native_geometry_is_bounded_and_never_panics() {
        let body = crate::box_solid(Vec3::ZERO, Vec3::new(10., 20., 30.)).unwrap();
        let bytes = encode_native_body(&body).unwrap();
        for n in [0, 1, 7, 8, 9, 12, bytes.len() - 1] {
            assert!(decode_native_body(&bytes[..n]).is_err());
        }
        for i in (0..bytes.len()).step_by((bytes.len() / 256).max(1)) {
            let mut bad = bytes.clone();
            bad[i] ^= 0xff;
            assert!(std::panic::catch_unwind(|| decode_native_body(&bad)).is_ok());
        }
        let mut huge = HELD_MAGIC.to_vec();
        huge.extend(u32::MAX.to_le_bytes());
        assert!(decode_native_body(&huge).is_err());
        assert!(decode_native_body(b"SCHELD01whatever").is_err());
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
}
