//! The model cache: a design's evaluated timeline (every feature's result and the state after
//! it, [`SavedModel`]), saved with it so opening need not evaluate it again. Bodies use
//! SolidCraft's exact native B-rep encoding (a mesh body, its own triangles); the key ties the
//! cache to the exact document, and to the source, platform and geometry kernel that computed it
//! (docs/design-container.md).
use super::*;
use sha2::{Digest, Sha256};
use solidcraft_doc::{ModelState, SavedModel};

const FORMAT: &str = "solidcraft-model-cache/10";
const PRODUCER: &str = "solidcraft-truck-adapter/4";
const MANIFEST: &str = "cache/model.json";
const PAYLOAD: &str = "cache/bodies.bin";
/// Body records (a placed copy is one record; its part is stored once).
const MAX_RECORDS: usize = 200_000;
/// Distinct stored bodies.
const MAX_UNIQUE: usize = 100_000;
/// The smallest cap on `cache/model.json`: what it has always been at the default design file limit.
const MIN_MANIFEST: usize = 32 << 20;

/// The cap on `cache/model.json`, saving and reading: an eighth of the design file limit in force
/// (the default 256 MiB gives the 32 MiB it always was), so a design the user allows to be that
/// large keeps its model cache (#20724). Still bounded by that limit, never unbounded.
pub(super) fn max_manifest() -> usize {
    MIN_MANIFEST.max(max_design() / 8)
}

/// The build that wrote a cache (recorded; earlier builds read only their own caches). A program
/// that never set its commit (a test or an example, `crate::set_source_commit`) is a build of its
/// own for each run, so it never takes the import caches of another build.
fn build() -> String {
    static UNSET: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        use std::hash::BuildHasher as _;
        format!("unset-{:016x}", std::collections::hash_map::RandomState::new().hash_one(0_u8))
    });
    let commit = crate::source_commit_set().unwrap_or(UNSET.as_str());
    format!("{commit}/{}-{}", std::env::consts::ARCH, std::env::consts::OS)
}

/// What computed a cache: the same evaluation source (build.rs), compiled for the same platform,
/// computes the same numbers, so only caches of that source are its results. An update that left
/// that source as it was (only the interface or the commands changed) reads the caches of the
/// build before it; one that changed it (a kernel fix, the codec) evaluates the design again.
fn evaluation() -> String {
    format!("{}/{}-{}", env!("SOLIDCRAFT_EVALUATION_SOURCE"), std::env::consts::ARCH, std::env::consts::OS)
}

pub(super) fn identity() -> Value {
    identity_for_route(solidcraft_kernel::active_backend(), &solidcraft_kernel::held_kernel::route().spelling())
}

/// What a model kept for an opened design is keyed by ([`super::ImportCache::design_key`]): the
/// cache's format and producer and the kernel by name (with its route when that asks other
/// kernels), never the version, commit or source of the build that computed it, so the next
/// day's build takes it too, as a design's own saved model.
pub(super) fn kept_identity() -> Value {
    let route = solidcraft_kernel::held_kernel::route().spelling();
    let mut identity = vec![json!(FORMAT), json!(PRODUCER), json!(solidcraft_kernel::active_backend())];
    if !route.is_empty() {
        let spelled: Vec<String> = route.iter().map(|(op, k)| format!("{op}={k}")).collect();
        identity.push(json!(format!("route:{}", spelled.join(","))));
    }
    Value::Array(identity)
}

/// Keep the normal import identity unchanged and separate caches from other kernels.
#[cfg(test)]
pub(super) fn identity_for_kernel(kernel: &str) -> Value {
    identity_for_route(kernel, &std::collections::BTreeMap::new())
}

/// [`identity_for_kernel`] on a route that asks registered kernels for some operations (its
/// spelling, `docs/design/kernel-layer.md` §8: "the route enters the evaluation cache key only
/// when it isn't all-solidcore"): its bodies are those kernels', so its caches are its own. The
/// all-solidcore route (empty) keeps the identity every cache has today.
pub(super) fn identity_for_route(kernel: &str, route: &std::collections::BTreeMap<String, String>) -> Value {
    let mut identity = vec![json!(FORMAT), json!(PRODUCER), json!(env!("CARGO_PKG_VERSION")), json!(build())];
    if kernel != "solidcore" {
        identity.push(json!(kernel));
    }
    if !route.is_empty() {
        let spelled: Vec<String> = route.iter().map(|(op, k)| format!("{op}={k}")).collect();
        identity.push(json!(format!("route:{}", spelled.join(","))));
    }
    Value::Array(identity)
}

/// A 4 x 4 matrix as its 16 numbers, in storage order.
fn matrix(t: &[[f64; 4]; 4]) -> Vec<f64> {
    t.iter().flatten().copied().collect()
}

thread_local! {
    static LAST_CACHE_REFUSAL: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

pub(super) fn set_last_cache_refusal(reason: String) {
    LAST_CACHE_REFUSAL.with(|r| *r.borrow_mut() = Some(reason));
}

/// The specific reason saving the model cache was refused during the last write on this thread, if any.
pub fn take_last_cache_refusal() -> Option<String> {
    LAST_CACHE_REFUSAL.with(|r| r.borrow_mut().take())
}

thread_local! {
    static LAST_CACHE_PARTIAL: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

pub(super) fn set_last_cache_partial(note: String) {
    LAST_CACHE_PARTIAL.with(|r| *r.borrow_mut() = Some(note));
}

/// What a model cache saved around bodies that could not be stored exactly left out during the last
/// write on this thread (the bodies and features, and why), if it did (#21610).
pub fn take_last_cache_partial() -> Option<String> {
    LAST_CACHE_PARTIAL.with(|r| r.borrow_mut().take())
}

/// Counts bytes written without allocating a compressed output buffer.
struct ByteCount(usize);

impl std::io::Write for ByteCount {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 = self.0.saturating_add(buf.len());
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Exact Deflate-compressed byte length of `bytes` as [`PackageWriter`] stores `entry`.
/// Checks cancellation in 1 MiB chunks so a cancelled save does not stall here.
pub(super) fn deflated_len(bytes: &[u8], entry: &str) -> Result<usize> {
    use std::io::Write as _;
    let level = u32::try_from(part_level(entry, bytes.len()).clamp(0, 9)).unwrap_or(1);
    let mut encoder = flate2::write::DeflateEncoder::new(ByteCount(0), flate2::Compression::new(level));
    for piece in bytes.chunks(1 << 20) {
        if crate::safe_write::cancelled() {
            return Err(cancelled());
        }
        encoder.write_all(piece).map_err(invalid)?;
    }
    let counter = encoder.finish().map_err(invalid)?;
    Ok(counter.0)
}

/// Which size limit prevented keeping a model cache candidate.
enum FitError {
    Manifest(usize),
    Payload(usize),
    Expanded(usize),
    Compressed(usize),
}

/// Encode a saved model in `space` bytes (both compressed file budget and unpacked expanded
/// budget). See [`encode_model_with_budget`].
#[cfg(test)]
pub(super) fn encode_model(model: &SavedModel, document: &[u8], space: usize) -> Result<(Vec<u8>, Vec<u8>)> {
    encode_model_with_budget(model, document, space, space)
}

/// Encode a saved model within `file_space` compressed bytes on disk and `expanded_space`
/// uncompressed bytes in the reader's expanded-package budget (#18815). Identical bodies (the
/// same part placed many times) are stored once; a placed copy of a part records the part and its
/// matrix, so it shows that part's display as it did before saving. A model too big for either
/// budget keeps fewer states, then its final state only ([`SavedModel::thinned`], #3220); an
/// error when not even that fits. A body that does not survive the round-trip is no reason to
/// drop the whole cache: the states that hold it are left out (a state lists all its bodies), the
/// note of what was left out is [`take_last_cache_partial`], and an error naming the body, its
/// feature and why ([`take_last_cache_refusal`]) only when the final state holds it (#21610).
pub(super) fn encode_model_with_budget(model: &SavedModel, document: &[u8], file_space: usize, expanded_space: usize) -> Result<(Vec<u8>, Vec<u8>)> {
    if solidcraft_kernel::persistent_cache_backend().is_none() {
        return Err(invalid("model cache disabled after an explicit kernel override"));
    }
    let encoded = Encoded::of(model, document)?;
    let total = encoded.slices.iter().fold(0usize, |n, s| n.saturating_add(s.len()));
    let max_payload = max_design();
    let cap = max_manifest().min(max_payload);
    let describe = |err: &FitError| match err {
        FitError::Manifest(len) => format!("its manifest is {} MB, over the {} MB allowed", len >> 20, cap >> 20),
        FitError::Payload(len) => format!("its bodies are {} MB, over the {} MB allowed", len >> 20, max_payload >> 20),
        FitError::Expanded(raw) => {
            format!("unpacked manifest and bodies are {} MB, over the {} MB unpacked room in the file", raw >> 20, expanded_space >> 20)
        }
        FitError::Compressed(compressed) => {
            format!("compressed manifest and bodies are {} MB, over the {} MB room in the file", compressed >> 20, file_space >> 20)
        }
    };
    // Check unpacked reader limits first (manifest cap, payload part limit, and expanded-package
    // limit) so the container never fails `expanded package too large` on open, then check the
    // on-disk budget against Deflate-compressed bytes (#18815).
    let check_fits = |manifest: &[u8], payload: &[u8]| -> Result<std::result::Result<(), FitError>> {
        if manifest.len() > cap {
            return Ok(Err(FitError::Manifest(manifest.len())));
        }
        if payload.len() > max_payload {
            return Ok(Err(FitError::Payload(payload.len())));
        }
        let raw = manifest.len().saturating_add(payload.len());
        if raw > expanded_space {
            return Ok(Err(FitError::Expanded(raw)));
        }
        // Fast path: even worst-case incompressible Deflate stored blocks fit within `file_space`,
        // avoiding a duplicate compression pass on ordinary saves.
        if raw.saturating_add(raw / 1000).saturating_add(64) <= file_space {
            return Ok(Ok(()));
        }
        let compressed = deflated_len(manifest, MANIFEST)?.saturating_add(deflated_len(payload, PAYLOAD)?);
        if compressed > file_space {
            return Ok(Err(FitError::Compressed(compressed)));
        }
        Ok(Ok(()))
    };
    let next_budget = |current: usize, err: &FitError| match err {
        FitError::Manifest(len) => current.saturating_sub(len.saturating_sub(cap)).saturating_sub(1),
        FitError::Payload(len) => current.saturating_sub(len.saturating_sub(max_payload)).saturating_sub(1),
        FitError::Expanded(raw) => current.saturating_sub(raw.saturating_sub(expanded_space)).saturating_sub(1),
        FitError::Compressed(compressed) => {
            let scaled = (current as u128).saturating_mul(file_space as u128) / ((*compressed).max(1) as u128);
            usize::try_from(scaled).unwrap_or(usize::MAX).min(current.saturating_sub(1))
        }
    };
    let max_raw = expanded_space.min(max_payload.saturating_add(cap));
    let mut budget = max_raw;
    let mut why: Option<String> = None;
    // A body that did not survive the round-trip cannot be in a cache. The format keeps whole
    // states (each lists all of its bodies) and a body is no record of its own, so what can be
    // kept is the states without such a body: the cache of the model as a whole is not tried,
    // the thinning below leaves those states out, and opening evaluates their features again.
    // When the final state holds one there is nothing sound to keep: no cache, for the reason
    // the body gives, not a size budget (#21610).
    let failing = !encoded.failures.is_empty();
    if failing {
        log::info!("the model cache cannot hold {} body(ies); keeping the states without them", encoded.failures.len());
    } else if total <= expanded_space.min(max_payload) {
        let every: Vec<usize> = (0..model.bodies.len()).collect();
        if let Ok((manifest, data)) = encoded.cache(&model.records, &every, document) {
            match check_fits(&manifest, &data)? {
                Ok(()) => return Ok((manifest, data)),
                Err(err) => {
                    why = Some(describe(&err));
                    let raw = manifest.len().saturating_add(data.len());
                    budget = max_raw.min(next_budget(raw, &err));
                }
            }
        }
    } else {
        why =
            Some(format!("unpacked bodies are {} MB, over the {} MB unpacked room in the file", total >> 20, expanded_space.min(max_payload) >> 20));
    }
    // Fewer states. The bodies are encoded already: a state costs the slices it adds.
    let size = |s: &usize| encoded.slices.get(*s).map_or(0, |bytes| bytes.len());
    let pieces: Vec<Vec<(usize, usize)>> = encoded
        .bodies
        .iter()
        .map(|(s, placed)| std::iter::once(s).chain(placed.as_ref().and_then(|(part, _)| encoded.parts.get(*part))).map(|s| (*s, size(s))).collect())
        .collect();
    for _ in 0..16 {
        let Some((thin, kept, counted)) = model.thinned_without(&pieces, budget, &encoded.unusable) else { break };
        // Only the final state, which is kept whatever it costs: nothing smaller is left to try.
        // Break early only when its unpacked bytes already exceed the unpacked budget; a final
        // state larger than `file_space` uncompressed may still fit once Deflate-compressed.
        let smallest = counted > budget;
        if smallest && counted > max_raw {
            // With bodies left out the whole model was never tried: say the size too, so the
            // refusal does not blame those bodies alone.
            if why.is_none() {
                why =
                    Some(format!("its final state alone is {} MB unpacked, over the {} MB unpacked room in the file", counted >> 20, max_raw >> 20));
            }
            break;
        }
        let Ok((manifest, data)) = encoded.cache(&thin.records, &kept, document) else {
            why = Some("it could not be encoded within the record and body limits".into());
            if smallest {
                break;
            }
            budget = counted / 2;
            continue;
        };
        match check_fits(&manifest, &data)? {
            Ok(()) => {
                let features = thin.records.get("features").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
                if failing {
                    let with_state = |records: &Value| {
                        records.get("features").and_then(Value::as_array).map_or(0, |l| l.iter().filter(|f| f.get("state").is_some()).count())
                    };
                    let left_out = with_state(&model.records).saturating_sub(with_state(&thin.records));
                    let note = partial_note(&encoded.failures, left_out);
                    log::info!("the model cache is partial: {note}");
                    set_last_cache_partial(note);
                    return Ok((manifest, data));
                }
                log::info!(
                    "the model cache ({} MB) does not fit the design file: saved the states of {} of {} features ({} MB), opening evaluates the others again",
                    total >> 20,
                    features.iter().filter(|f| f.get("state").is_some()).count(),
                    features.len(),
                    manifest.len().saturating_add(data.len()) >> 20
                );
                return Ok((manifest, data));
            }
            Err(err) => {
                why = Some(describe(&err));
                if smallest {
                    break;
                }
                // What the choice did not count (the bodies' table, the slices) or compression
                // ratio took the room: choose again within less than it counted, so each try keeps less.
                budget = next_budget(counted, &err);
            }
        }
    }
    // Not a budget problem: a body the cache cannot hold is in the final state (or in every state
    // that fits), and the reason is the body's own.
    if let (true, None, Some(first)) = (failing, &why, encoded.failures.first()) {
        let refusal = match encoded.failures.len() {
            1 => first.clone(),
            n => format!("{first} ({} more bodies could not be stored exactly either)", n - 1),
        };
        log::info!("the model cache could not be saved: {refusal}");
        set_last_cache_refusal(refusal.clone());
        return Err(invalid(refusal));
    }
    let mut refusal_reason = why.unwrap_or_else(|| "not even its final state fits the design file budget".into());
    // The states without the bodies that could not be stored did not fit either: say both.
    if let Some(first) = encoded.failures.first() {
        refusal_reason = format!("{first}; and the states without such bodies do not fit either: {refusal_reason}");
    }
    log::info!("the model cache ({} MB) does not fit the design file: saved without it ({refusal_reason})", total >> 20,);
    set_last_cache_refusal(refusal_reason);
    Err(invalid("model cache size"))
}

/// What the save says of a cache kept around bodies it could not store exactly (#21610): each
/// body with its feature and the reason (as [`Encoded::of`] words it), and how many features were
/// left without a cached state, which opening evaluates again.
fn partial_note(failures: &[String], left_out: usize) -> String {
    const SHOWN: usize = 5;
    let mut named = failures.iter().take(SHOWN).map(String::as_str).collect::<Vec<_>>().join("; ");
    if failures.len() > SHOWN {
        named = format!("{named}; and {} more", failures.len() - SHOWN);
    }
    let features = if left_out == 1 { "feature" } else { "features" };
    format!("{named}; {left_out} {features} left without a cached state, which opening this design will evaluate again")
}

/// A model's bodies, each encoded once and identical ones stored once (keyed by the SHA-256 of
/// their encoding), in the order a cache of the whole model stores them: every body, then the part
/// every placed copy shows.
pub(super) struct Encoded {
    /// Each stored body's encoding (kept apart: only what a cache keeps is copied into its payload).
    slices: Vec<std::sync::Arc<[u8]>>,
    /// Each model body's slice, with the part (its index in `parts`) and the matrix of a placed copy.
    bodies: Vec<(usize, Option<(usize, [[f64; 4]; 4])>)>,
    /// Each placed part's slice.
    parts: Vec<usize>,
    /// Why each body that could not be stored exactly was refused (first seen first), naming the
    /// body, its feature and the reason. A body that has one has no slice: [`NO_SLICE`] stands
    /// in its place, and no cache keeps it (#21610).
    failures: Vec<String>,
    /// Per model body: whether it, or the part its display shows, is among the failures.
    unusable: Vec<bool>,
}

/// The slice of a body that could not be stored: none, so a cache that asked for it is refused.
const NO_SLICE: usize = usize::MAX;

/// The start of a mesh body's slice. A mesh body (an imported STL or 3MF) has no B-rep for the
/// native encoding: its slice is its triangles as they are, with its colour and paint, which is
/// all a mesh body holds. A B-rep slice starts with the native encoding's own tag.
const MESH_TAG: &[u8; 8] = b"SCMESH01";
/// Most bytes of a mesh slice's header (its counts, colour and paint).
const MAX_MESH_HEADER: usize = 16 << 20;

/// A mesh body's slice: the tag, the header's length (u32) and the header (JSON: the counts,
/// colour and paint), then each vertex as three f64, each triangle as three u32 and each fan
/// diagonal as two u32, little-endian.
fn encode_mesh_body(body: &solidcraft_kernel::Body) -> Option<Vec<u8>> {
    let (positions, triangles) = body.triangle_mesh()?;
    let normals = body.triangle_corner_normals()?;
    let diagonals = body.fan_diagonals()?;
    let header =
        serde_json::to_vec(&json!({"positions": positions.len(), "triangles": triangles.len(), "corner_normals": normals.len(), "fan_diagonals": diagonals.len(), "color": body.color(), "paint": body.paint()}))
            .ok()?;
    if header.len() > MAX_MESH_HEADER {
        return None;
    }
    let size = positions
        .len()
        .checked_mul(24)?
        .checked_add(triangles.len().checked_mul(12)?)?
        .checked_add(normals.len().checked_mul(72)?)?
        .checked_add(diagonals.len().checked_mul(8)?)?
        .checked_add(12 + header.len())?;
    let mut out = Vec::with_capacity(size);
    out.extend_from_slice(MESH_TAG);
    out.extend_from_slice(&u32::try_from(header.len()).ok()?.to_le_bytes());
    out.extend_from_slice(&header);
    for p in positions {
        for x in [p.x, p.y, p.z] {
            out.extend_from_slice(&x.to_le_bytes());
        }
    }
    for t in triangles {
        for i in t {
            out.extend_from_slice(&i.to_le_bytes());
        }
    }
    for n in normals.iter().flatten() {
        for x in [n.x, n.y, n.z] {
            out.extend_from_slice(&x.to_le_bytes());
        }
    }
    for d in diagonals {
        for i in d {
            out.extend_from_slice(&i.to_le_bytes());
        }
    }
    Some(out)
}

/// The mesh body of a slice [`encode_mesh_body`] wrote; `None` for anything else.
fn decode_mesh_body(bytes: &[u8]) -> Option<solidcraft_kernel::Body> {
    let rest = bytes.strip_prefix(MESH_TAG.as_slice())?;
    let (length, rest) = rest.split_first_chunk::<4>()?;
    let length = usize::try_from(u32::from_le_bytes(*length)).ok().filter(|n| *n <= MAX_MESH_HEADER)?;
    let (header, data) = rest.split_at_checked(length)?;
    let header: Value = serde_json::from_slice(header).ok()?;
    let count = |key: &str| header.get(key).and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok());
    let (vertices, triangles) = (count("positions")?, count("triangles")?);
    let normals = count("corner_normals").unwrap_or(0);
    if normals != 0 && normals != triangles {
        return None;
    }
    let diagonals = count("fan_diagonals").unwrap_or(0);
    if triangles > solidcraft_kernel::MAX_TRIANGLES {
        return None;
    }
    // The counts must account for every byte, so nothing is allocated for data that is not there.
    let split = vertices.checked_mul(24)?;
    let normal_start = split.checked_add(triangles.checked_mul(12)?)?;
    let diagonal_start = normal_start.checked_add(normals.checked_mul(72)?)?;
    if diagonal_start.checked_add(diagonals.checked_mul(8)?)? != data.len() {
        return None;
    }
    let (coordinates, rest) = data.split_at_checked(split)?;
    let (corners, rest) = rest.split_at_checked(triangles.checked_mul(12)?)?;
    let (shading, rest) = rest.split_at_checked(normals.checked_mul(72)?)?;
    let marked = rest.split_at_checked(diagonals.checked_mul(8)?)?.0;
    let f64_at = |c: &[u8], at: usize| c.get(at..at + 8)?.try_into().ok().map(f64::from_le_bytes);
    let u32_at = |c: &[u8], at: usize| c.get(at..at + 4)?.try_into().ok().map(u32::from_le_bytes);
    let positions: Vec<cad_values::Vec3> = coordinates
        .as_chunks::<24>()
        .0
        .iter()
        .map(|c| Some(cad_values::Vec3::new(f64_at(c, 0)?, f64_at(c, 8)?, f64_at(c, 16)?)))
        .collect::<Option<_>>()?;
    let triangles: Vec<[u32; 3]> =
        corners.as_chunks::<12>().0.iter().map(|c| Some([u32_at(c, 0)?, u32_at(c, 4)?, u32_at(c, 8)?])).collect::<Option<_>>()?;
    let normals: Vec<[cad_values::Vec3; 3]> = shading
        .as_chunks::<72>()
        .0
        .iter()
        .map(|c| {
            let n = |offset| Some(cad_values::Vec3::new(f64_at(c, offset)?, f64_at(c, offset + 8)?, f64_at(c, offset + 16)?));
            Some([n(0)?, n(24)?, n(48)?])
        })
        .collect::<Option<_>>()?;
    let diagonals: Vec<[u32; 2]> = marked.as_chunks::<8>().0.iter().map(|c| Some([u32_at(c, 0)?, u32_at(c, 4)?])).collect::<Option<_>>()?;
    let color: Option<[f32; 3]> = serde_json::from_value(header.get("color").cloned().unwrap_or(Value::Null)).ok()?;
    let paint: Option<solidcraft_kernel::Paint> = serde_json::from_value(header.get("paint").cloned().unwrap_or(Value::Null)).ok()?;
    if color.is_some_and(|c| c.iter().any(|x| !x.is_finite())) {
        return None;
    }
    Some(solidcraft_kernel::mesh_body_with_fan_diagonals(&positions, &triangles, &normals, &diagonals).ok()?.with_color(color).with_paint(paint))
}

/// A mesh body decoded is the one encoded: the same vertices, bit for bit, the same triangles,
/// fan diagonals, colour and paint.
fn same_mesh(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body) -> bool {
    let (Some((pa, ta)), Some((pb, tb))) = (a.triangle_mesh(), b.triangle_mesh()) else { return false };
    let bits = |p: &[cad_values::Vec3]| p.iter().map(|v| [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()]).collect::<Vec<_>>();
    let normals = |body: &solidcraft_kernel::Body| {
        body.triangle_corner_normals().unwrap_or_default().iter().flatten().map(|n| [n.x.to_bits(), n.y.to_bits(), n.z.to_bits()]).collect::<Vec<_>>()
    };
    ta == tb
        && bits(pa) == bits(pb)
        && normals(a) == normals(b)
        && a.fan_diagonals().unwrap_or_default() == b.fan_diagonals().unwrap_or_default()
        && a.color() == b.color()
        && a.paint() == b.paint()
}

/// A body of the cache's payload, mesh or B-rep by the slice's tag.
fn decode_cached_body(bytes: &[u8]) -> Option<solidcraft_kernel::Body> {
    if bytes.starts_with(MESH_TAG) { decode_mesh_body(bytes) } else { solidcraft_kernel::decode_native_body(bytes).ok() }
}

/// Pre-encode identity key for deduplicating identical bodies (same record/mesh, size, colour,
/// paint and encoded metadata pointers) before running native encode + round-trip decode + SHA-256.
/// Paired with [`solidcraft_kernel::Body::same`] so differences in boundary protection are never
/// collapsed.
#[derive(PartialEq, Eq, Hash)]
struct BodyEncodeKey<'a> {
    is_mesh: bool,
    record_ptr: usize,
    mesh_ptr: usize,
    size_bits: u64,
    color_bits: Option<[u32; 3]>,
    paint_bits: Option<(u32, Option<&'a str>, Vec<(usize, [u32; 3], u32, Option<&'a str>)>)>,
    splits_ptr: usize,
    face_sources_ptr: usize,
    history_ptr: usize,
}

impl<'a> BodyEncodeKey<'a> {
    fn of(b: &'a solidcraft_kernel::Body) -> Self {
        Self {
            is_mesh: b.is_mesh(),
            // The body's form (record, placed copy or another kernel's), no record made for it.
            record_ptr: b.solid_id(),
            mesh_ptr: b.triangle_mesh().map_or(0, |(p, _)| p.as_ptr() as usize),
            size_bits: b.size().to_bits(),
            color_bits: b.color().map(|[r, g, bl]| [r.to_bits(), g.to_bits(), bl.to_bits()]),
            paint_bits: b.paint().map(|p| {
                (
                    p.opacity.to_bits(),
                    p.name.as_deref(),
                    p.faces
                        .iter()
                        .map(|f| (f.face, [f.color[0].to_bits(), f.color[1].to_bits(), f.color[2].to_bits()], f.opacity.to_bits(), f.name.as_deref()))
                        .collect(),
                )
            }),
            splits_ptr: b.split_lines().map_or(0, |s| std::sync::Arc::as_ptr(s) as usize),
            face_sources_ptr: b.face_sources().map_or(0, |s| s.as_ptr() as usize),
            history_ptr: b.history().map_or(0, |h| std::ptr::from_ref(h).addr()),
        }
    }
}

/// A body's checked encoding with its SHA-256, or why it could not be stored exactly.
type Encoding = std::result::Result<(std::sync::Arc<[u8]>, [u8; 32]), String>;

/// The bodies a model cache was last written with, each with its checked encoding or why it could
/// not be stored ([`Encoder`]), for the next write of a model that holds mostly the same bodies (a
/// docking host gives its design again at every change). Holding each body keeps its identity from
/// being taken by another.
#[derive(Default)]
pub struct BodyEncodings(Vec<(solidcraft_kernel::Body, Encoding)>);

/// A model's bodies being encoded, each distinct one once: every body, then the part every placed
/// copy shows. [`Encoded::of`] encodes them at once; a live design ([`super::live`]) a batch at a
/// time, reusing the encodings of the bodies it was last written with.
pub(super) struct Encoder {
    /// Every body, then the part every placed copy shows.
    bodies: Vec<solidcraft_kernel::Body>,
    /// Each model body's part (its index among the parts) and matrix, for a placed copy.
    placed: Vec<Option<(usize, [[f64; 4]; 4])>>,
    /// Each distinct body's place in `bodies`, and each body's distinct one.
    unique: Vec<usize>,
    body_to_unique: Vec<usize>,
    /// Each distinct body's encoding, once made or reused.
    encoded: Vec<Option<Encoding>>,
    /// The distinct bodies to encode, the next of them, and how many are encoded together.
    fresh: Vec<usize>,
    next: usize,
    batch: usize,
    /// The last batch encoded, each distinct body with its encoding, to be checked next.
    made: Vec<(usize, std::result::Result<Vec<u8>, String>)>,
}

impl Encoder {
    /// The bodies of `model` to encode, `batch` at a time ([`Self::step`]), those `reuse` holds
    /// taken from it. One is the same body only when its key and the kernel's own comparison say
    /// so, as for duplicates.
    pub(super) fn new(model: &SavedModel, reuse: &BodyEncodings, batch: usize) -> Self {
        let mut shares: Vec<solidcraft_kernel::DisplayShare> = Vec::new();
        let mut share_index = std::collections::HashMap::new();
        let mut placed = Vec::with_capacity(model.bodies.len());
        for b in &model.bodies {
            placed.push(b.display_share().map(|(share, t)| {
                let part = *share_index.entry(share.id()).or_insert_with(|| {
                    shares.push(share.clone());
                    shares.len() - 1
                });
                (part, t)
            }));
        }
        let bodies: Vec<solidcraft_kernel::Body> = model.bodies.iter().cloned().chain(shares.iter().map(|s| s.original().clone())).collect();
        // Deduplicate identical bodies before encoding, round-trip decoding and hashing: repeated
        // body instances (and shared display parts) then encode once instead of once per record,
        // while preserving first-seen slice order and refusal attribution byte for byte.
        let mut unique: Vec<usize> = Vec::new();
        let mut body_to_unique: Vec<usize> = Vec::with_capacity(bodies.len());
        {
            let mut by_key: std::collections::HashMap<BodyEncodeKey<'_>, Vec<usize>> = std::collections::HashMap::with_capacity(bodies.len());
            for (idx, b) in bodies.iter().enumerate() {
                let bucket = by_key.entry(BodyEncodeKey::of(b)).or_default();
                let found = bucket.iter().copied().find(|&u| unique.get(u).and_then(|&i| bodies.get(i)).is_some_and(|other| b.same(other)));
                let u = match found {
                    Some(existing) => existing,
                    None => {
                        let u = unique.len();
                        unique.push(idx);
                        bucket.push(u);
                        u
                    }
                };
                body_to_unique.push(u);
            }
        }
        let encoded: Vec<Option<Encoding>> = {
            let mut by_key: std::collections::HashMap<BodyEncodeKey<'_>, Vec<usize>> = std::collections::HashMap::with_capacity(reuse.0.len());
            for (i, (b, _)) in reuse.0.iter().enumerate() {
                by_key.entry(BodyEncodeKey::of(b)).or_default().push(i);
            }
            unique
                .iter()
                .map(|&i| {
                    let b = bodies.get(i)?;
                    let kept =
                        by_key.get(&BodyEncodeKey::of(b))?.iter().copied().find(|&k| reuse.0.get(k).is_some_and(|(other, _)| b.same(other)))?;
                    reuse.0.get(kept).map(|(_, encoding)| encoding.clone())
                })
                .collect()
        };
        let fresh = encoded.iter().enumerate().filter(|(_, e)| e.is_none()).map(|(u, _)| u).collect();
        Encoder { bodies, placed, unique, body_to_unique, encoded, fresh, next: 0, batch: batch.max(1), made: Vec::new() }
    }

    /// Encode the next batch of distinct bodies, then (the next step) check them by decoding each
    /// back: `true` while more is left.
    pub(super) fn step(&mut self) -> bool {
        let body = |u: usize| self.unique.get(u).and_then(|&i| self.bodies.get(i));
        if self.made.is_empty() {
            let end = self.next.saturating_add(self.batch).min(self.fresh.len());
            let batch: Vec<(usize, &solidcraft_kernel::Body)> =
                self.fresh.get(self.next..end).unwrap_or_default().iter().filter_map(|&u| Some((u, body(u)?))).collect();
            #[cfg(test)]
            ENCODED_UNIQUE.with(|n| n.set(n.get() + batch.len()));
            let made = solidcraft_kernel::map_on_threads(&batch, 16, |(_, b)| encode_body(b));
            self.made =
                batch.iter().zip(made).map(|(&(u, _), made)| (u, made.unwrap_or_else(|| Err("body encoding worker failed".into())))).collect();
            self.next = end;
            return !self.made.is_empty() || self.next < self.fresh.len();
        }
        let made = std::mem::take(&mut self.made);
        let checks: Vec<(usize, &solidcraft_kernel::Body, std::result::Result<Vec<u8>, String>)> =
            made.into_iter().filter_map(|(u, bytes)| Some((u, body(u)?, bytes))).collect();
        let checked = solidcraft_kernel::map_on_threads(&checks, 16, |(_, b, bytes)| checked(b, bytes));
        let results: Vec<(usize, Encoding)> = checks
            .iter()
            .zip(checked)
            .map(|((u, _, _), checked)| (*u, checked.unwrap_or_else(|| Err("body encoding worker failed".into()))))
            .collect();
        for (u, encoding) in results {
            if let Some(slot) = self.encoded.get_mut(u) {
                *slot = Some(encoding);
            }
        }
        self.next < self.fresh.len()
    }

    /// `previous` with the bodies this encoder encoded so far: what a write cancelled midway
    /// leaves the next one.
    pub(super) fn into_encodings(self, previous: BodyEncodings) -> BodyEncodings {
        let mut kept = previous.0;
        for &u in self.fresh.get(..self.next).unwrap_or_default() {
            if let (Some(body), Some(Some(encoding))) = (self.unique.get(u).and_then(|&i| self.bodies.get(i)), self.encoded.get(u)) {
                kept.push((body.clone(), encoding.clone()));
            }
        }
        BodyEncodings(kept)
    }

    /// The bodies encoded ([`Self::step`] to its end), each identical encoding stored once (by
    /// its SHA-256); `keep` takes every distinct body with its encoding for the next write.
    /// `document` names a failing body's feature.
    pub(super) fn finish(self, model: &SavedModel, document: &[u8], keep: Option<&mut BodyEncodings>) -> Result<Encoded> {
        let Encoder { bodies, placed, unique, body_to_unique, encoded, .. } = self;
        if let Some(keep) = keep {
            *keep = BodyEncodings(unique.iter().zip(&encoded).filter_map(|(&i, e)| Some((bodies.get(i)?.clone(), e.clone()?))).collect());
        }
        let mut slices = Vec::new();
        let mut by_digest = std::collections::HashMap::new();
        let mut unique_slices = Vec::with_capacity(encoded.len());
        let mut failed_unique = vec![false; encoded.len()];
        let mut failures = Vec::new();
        for (u, res) in encoded.into_iter().enumerate() {
            let detail = match res {
                Some(Ok((bytes, digest))) => {
                    let next = slices.len();
                    let i = *by_digest.entry(digest).or_insert(next);
                    if i == next {
                        slices.push(bytes);
                    }
                    unique_slices.push(i);
                    continue;
                }
                Some(Err(d)) => d,
                None => "body encoding worker failed".to_string(),
            };
            let idx = unique.get(u).copied().unwrap_or(u);
            let body_index = if idx < model.bodies.len() {
                Some(idx)
            } else {
                let share_idx = idx - model.bodies.len();
                placed.iter().position(|p| p.as_ref().map(|(part, _)| *part == share_idx).unwrap_or(false))
            };
            let (body_name, feature_id) = body_index
                .and_then(|bi| {
                    let model_bodies = model.records.get("model_bodies")?.as_array()?;
                    for entry in model_bodies {
                        if entry.get("body").and_then(Value::as_u64) == Some(bi as u64) {
                            let name = entry.get("name").and_then(Value::as_str).map(String::from);
                            let feat = entry.get("feature").and_then(Value::as_u64);
                            return Some((name, feat));
                        }
                    }
                    None
                })
                .unwrap_or((None, None));
            let body_name = body_name.filter(|s| !s.is_empty());
            let feature_name = feature_id
                .and_then(|fid| {
                    let doc_val = serde_json::from_slice::<Value>(document).ok()?;
                    let features = doc_val.get("features")?.as_array()?;
                    for f in features {
                        if f.get("id").and_then(Value::as_u64) == Some(fid) {
                            return f.get("name").and_then(Value::as_str).map(String::from);
                        }
                    }
                    None
                })
                .filter(|s| !s.is_empty());
            let refusal = match (&body_name, &feature_name) {
                (Some(b), Some(f)) => format!("body '{b}' in feature '{f}' could not be stored exactly: {detail}"),
                (Some(b), None) => format!("body '{b}' could not be stored exactly: {detail}"),
                (None, Some(f)) => format!("a body in feature '{f}' could not be stored exactly: {detail}"),
                (None, None) => format!("a body could not be stored exactly: {detail}"),
            };
            log::info!("the model cache cannot hold a body: {refusal}");
            failures.push(refusal);
            if let Some(failed) = failed_unique.get_mut(u) {
                *failed = true;
            }
            unique_slices.push(NO_SLICE);
        }
        let index: Vec<usize> = body_to_unique.iter().filter_map(|&u| unique_slices.get(u).copied()).collect();
        let (body_slices, part_slices) = index.split_at_checked(model.bodies.len()).ok_or_else(|| invalid("cached body count"))?;
        // A body is unusable when its own encoding failed, or the part its display shows did.
        let mut unusable = vec![false; model.bodies.len()];
        for (at, _) in body_to_unique.iter().enumerate().filter(|(_, u)| failed_unique.get(**u) == Some(&true)) {
            match at.checked_sub(model.bodies.len()) {
                None => {
                    if let Some(flag) = unusable.get_mut(at) {
                        *flag = true;
                    }
                }
                Some(part) => {
                    for (b, shown) in placed.iter().enumerate() {
                        if shown.as_ref().is_some_and(|(p, _)| *p == part)
                            && let Some(flag) = unusable.get_mut(b)
                        {
                            *flag = true;
                        }
                    }
                }
            }
        }
        Ok(Encoded { slices, bodies: body_slices.iter().copied().zip(placed).collect(), parts: part_slices.to_vec(), failures, unusable })
    }
}

/// A body's encoding ([`checked`] says whether it can be kept).
fn encode_body(b: &solidcraft_kernel::Body) -> std::result::Result<Vec<u8>, String> {
    if b.is_mesh() {
        encode_mesh_body(b).ok_or_else(|| "mesh body could not be encoded".to_owned())
    } else {
        solidcraft_kernel::encode_native_body(b).map_err(|e| format!("native body encoding failed: {e}"))
    }
}

/// `b`'s encoding `bytes` ([`encode_body`]) with its SHA-256, kept only when it decodes to itself:
/// one the codec gave back with other topology (two loose vertices more on a pattern copy cut by
/// an extrude) would open as another body. Then no state that holds it is kept (a state lists all
/// of its bodies, so it cannot be kept without one), and opening the design evaluates those again;
/// when the final state holds it, nothing is kept ([`encode_model_with_budget`]).
fn checked(b: &solidcraft_kernel::Body, bytes: &std::result::Result<Vec<u8>, String>) -> Encoding {
    let bytes = bytes.as_ref().map_err(Clone::clone)?;
    if b.is_mesh() {
        let Some(back) = decode_mesh_body(bytes) else {
            return Err("mesh body could not be decoded back".into());
        };
        if !same_mesh(b, &back) {
            return Err("mesh body differed on round-trip".into());
        }
    } else {
        let back = solidcraft_kernel::decode_native_body(bytes).map_err(|e| format!("native body decoding failed: {e}"))?;
        let (fa, ea, va, sa) = (b.face_count(), b.edge_count(), b.vertex_count(), b.shell_count());
        let (fb, eb, vb, sb) = (back.face_count(), back.edge_count(), back.vertex_count(), back.shell_count());
        if (fa, ea, va, sa) != (fb, eb, vb, sb) {
            return Err(format!(
                "body differed on round-trip: decoded with {fb} faces, {eb} edges, {vb} vertices vs original {fa} faces, {ea} edges, {va} vertices"
            ));
        }
    }
    let digest = Sha256::digest(bytes).into();
    Ok((bytes.as_slice().into(), digest))
}

/// Where a cache of some of a model's bodies puts them: the slices it stores in the order first
/// needed (the bodies', then their parts'), each with its offset and length in the payload, the
/// bodies' table and the slice of each placed part.
pub(super) struct Layout {
    pub(super) order: Vec<usize>,
    table: Vec<Value>,
    shares: Vec<usize>,
    slices: Vec<Value>,
}

impl Encoded {
    /// [`Encoder`] run at once over `model`'s bodies.
    fn of(model: &SavedModel, document: &[u8]) -> Result<Self> {
        let mut encoder = Encoder::new(model, &BodyEncodings::default(), usize::MAX);
        while encoder.step() {}
        encoder.finish(model, document, None)
    }

    /// Whether any body could not be stored exactly.
    pub(super) fn failure(&self) -> Option<&str> {
        self.failures.first().map(String::as_str)
    }

    /// The stored slice `s`.
    pub(super) fn slice(&self, s: usize) -> Option<&[u8]> {
        self.slices.get(s).map(|bytes| &bytes[..])
    }

    /// Where a cache of these of the model's `bodies` (indices here) puts them. Refused when it
    /// holds too many bodies or its payload is too large.
    pub(super) fn layout(&self, bodies: &[usize]) -> Result<Layout> {
        if bodies.is_empty() || bodies.len() > MAX_RECORDS {
            return Err(invalid("cached body count"));
        }
        let mut order = Vec::new();
        let mut renumbered = vec![None; self.slices.len()];
        let mut slice = |s: usize| -> Result<usize> {
            let n = renumbered.get_mut(s).ok_or_else(|| invalid("cached body"))?;
            Ok(*n.get_or_insert_with(|| {
                order.push(s);
                order.len() - 1
            }))
        };
        let mut parts = Vec::new();
        let mut part_index = vec![None; self.parts.len()];
        let mut table = Vec::with_capacity(bodies.len());
        for &b in bodies {
            let (s, placed) = self.bodies.get(b).ok_or_else(|| invalid("cached body"))?;
            let s = slice(*s)?;
            table.push(match placed {
                Some((part, t)) => {
                    let p = *part_index.get_mut(*part).ok_or_else(|| invalid("display share"))?.get_or_insert_with(|| {
                        parts.push(*part);
                        parts.len() - 1
                    });
                    json!([s, p, matrix(t)])
                }
                None => json!([s]),
            });
        }
        let shares = parts.iter().map(|p| slice(*self.parts.get(*p).ok_or_else(|| invalid("display share"))?)).collect::<Result<Vec<_>>>()?;
        let mut length = 0usize;
        let mut slices = Vec::with_capacity(order.len());
        for s in &order {
            let bytes = self.slice(*s).ok_or_else(|| invalid("cached body"))?;
            slices.push(json!([length, bytes.len()]));
            length = length.saturating_add(bytes.len());
        }
        if length > max_design() || order.len() > MAX_UNIQUE {
            return Err(invalid("model cache size"));
        }
        Ok(Layout { order, table, shares, slices })
    }

    /// The cache of a model with these `records`, whose bodies are these of the model's (indices
    /// here): its manifest and payload ([`Self::layout`]).
    fn cache(&self, records: &Value, bodies: &[usize], document: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
        let layout = self.layout(bodies)?;
        let mut data = Vec::new();
        for s in &layout.order {
            data.extend_from_slice(self.slice(*s).ok_or_else(|| invalid("cached body"))?);
        }
        let manifest = serde_json::to_vec(&layout.manifest(records, digest(document), digest(&data))?).map_err(invalid)?;
        Ok((manifest, data))
    }
}

impl Layout {
    /// The manifest of a cache laid out so, of a model with these `records`, for the document and
    /// payload of these digests.
    pub(super) fn manifest(self, records: &Value, document: String, payload: String) -> Result<Manifest<'_>> {
        let kernel = solidcraft_kernel::persistent_cache_kernel().ok_or_else(|| invalid("model cache disabled after an explicit kernel override"))?;
        Ok(Manifest {
            app: env!("CARGO_PKG_VERSION"),
            bodies: self.table,
            build: build(),
            document,
            // A model saved while its checks still ran ([`SavedModel::is_unchecked`]) is written
            // as another build's: no build takes it as the design's model, and a window shows it
            // at once while it rebuilds the design.
            evaluation: if records.get("unchecked").and_then(Value::as_bool) == Some(true) {
                format!("{}/unchecked", evaluation())
            } else {
                evaluation()
            },
            format: FORMAT,
            kernel,
            model: Some(records),
            payload,
            producer: PRODUCER,
            shares: self.shares,
            slices: self.slices,
        })
    }
}

/// A model cache's manifest as written: the model's records are written where they are, not
/// copied into a JSON tree first (copying a large model's records took as long as writing them,
/// and a cache too big for the file is written again for each try at fewer states). The fields
/// are in the order a JSON object keeps its keys (sorted), so the manifest is the one a tree
/// wrote, byte for byte.
#[derive(serde::Serialize)]
pub(super) struct Manifest<'a> {
    app: &'a str,
    bodies: Vec<Value>,
    build: String,
    document: String,
    evaluation: String,
    format: &'a str,
    kernel: String,
    /// `None` leaves the records for the writer to put in (a live design writes them a piece at a
    /// time, [`super::live`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) model: Option<&'a Value>,
    payload: String,
    producer: &'a str,
    shares: Vec<usize>,
    slices: Vec<Value>,
}

/// The final state of the model a design keeps, when this build's evaluation source computed it
/// for exactly this document. Any failure is a miss, never a document error.
pub fn read_design_geometry(bytes: &[u8]) -> Option<std::sync::Arc<ModelState>> {
    if bytes.len() > max_design() || !is_design_container(bytes) {
        return None;
    }
    DesignContainerReader::new(Cursor::new(bytes)).ok()?.geometry()?.final_state().ok()
}

/// How a model cache stands to this build, for its document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheStanding {
    /// This build's evaluation source and platform computed it: it is this document's model.
    Current,
    /// Another evaluation source or platform computed it (an earlier or later version, or the
    /// same version on another operating system): the same format, producer and kernel, for
    /// exactly this document, but not this build's result. Only ever shown while this build
    /// evaluates the design ([`crate::DesignFile::stale`]); never adopted as the model.
    Stale,
}

/// How `manifest` stands to this build for `document`: `None` when it is not a model cache of
/// this format, producer and kernel for exactly `document`. The application version and commit
/// that wrote it are not asked: another version of the same evaluation source computed the
/// same model.
fn standing(manifest: &Value, document: &[u8]) -> Option<CacheStanding> {
    let kernel = solidcraft_kernel::persistent_cache_kernel()?;
    let is = |key: &str, value: &str| manifest.get(key).and_then(Value::as_str) == Some(value);
    if !(is("format", FORMAT) && is("producer", PRODUCER) && is("kernel", &kernel) && is("document", &digest(document))) {
        return None;
    }
    let ours =
        is("evaluation", &evaluation()) && source_trusted(env!("SOLIDCRAFT_EVALUATION_SOURCE"), cfg!(any(test, feature = "trust-unknown-source")));
    Some(if ours { CacheStanding::Current } else { CacheStanding::Stale })
}

#[cfg(test)]
thread_local! {
    /// How often reading a model cache validated its document (tests count it).
    pub(super) static VALIDATED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many unique bodies `Encoded::of` sent through native/mesh encoding (tests count it).
    pub(super) static ENCODED_UNIQUE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Who computes the converted STEP imports this build keeps ([`super::ImportCache`]'s
/// [`solidcraft_kernel::ImportStore`]): the model cache's key, but the document. `None` when this
/// build trusts no cache (its source could not be hashed) or its kernel keeps none.
pub(super) fn import_store_identity() -> Option<String> {
    let kernel = solidcraft_kernel::persistent_cache_kernel()?;
    if !source_trusted(env!("SOLIDCRAFT_EVALUATION_SOURCE"), cfg!(any(test, feature = "trust-unknown-source"))) {
        return None;
    }
    Some(json!([FORMAT, PRODUCER, kernel, evaluation()]).to_string())
}

/// A build whose evaluation source could not be hashed (`"unknown"`) never trusts a cache,
/// unless `in_tests` (the `trust-unknown-source` feature is only enabled by dev-dependencies).
pub(super) fn source_trusted(source: &str, in_tests: bool) -> bool {
    source != "unknown" || in_tests
}

/// [`read_geometry_with`], a cache another build computed too, saying which it read.
pub(super) fn read_geometry_any_build<R: Read + Seek>(reader: &mut PackageReader<R>, document: &[u8]) -> Result<(SavedModel, CacheStanding)> {
    read_geometry(reader, document, true)
}

pub(super) fn read_geometry_with<R: Read + Seek>(reader: &mut PackageReader<R>, document: &[u8]) -> Result<SavedModel> {
    current_only(read_geometry(reader, document, true))
}

fn current_only(read: Result<(SavedModel, CacheStanding)>) -> Result<SavedModel> {
    match read? {
        (model, CacheStanding::Current) => Ok(model),
        (_, CacheStanding::Stale) => Err(invalid("model cache key")),
    }
}

/// [`read_geometry_with`] for a reader whose document is read next: reading it runs the same
/// migrations and validation and fails the open when they fail, so validating it here as well
/// parsed and validated a large design twice (the model is dropped with the failed open).
/// It reads a stale cache too ([`CacheStanding::Stale`]), and says which it read.
pub(super) fn read_geometry_before_document<R: Read + Seek>(reader: &mut PackageReader<R>, document: &[u8]) -> Result<(SavedModel, CacheStanding)> {
    read_geometry(reader, document, false)
}

/// The model cache and how it stands. A stale cache is decoded with every bound and check a
/// current one has: it is the same untrusted input.
fn read_geometry<R: Read + Seek>(reader: &mut PackageReader<R>, document: &[u8], validate: bool) -> Result<(SavedModel, CacheStanding)> {
    let (manifest, standing) = read_manifest(reader, document)?;
    // Validate the small parametric metadata before decoding any geometry.
    if validate {
        #[cfg(test)]
        VALIDATED.with(|n| n.set(n.get() + 1));
        Document::from_json(std::str::from_utf8(document).map_err(invalid)?)?;
    }
    Ok((decode_geometry(reader, manifest)?, standing))
}

/// The model cache's manifest and how it stands for `document`, its bodies not read yet
/// ([`decode_geometry`]).
pub(super) fn read_manifest<R: Read + Seek>(reader: &mut PackageReader<R>, document: &[u8]) -> Result<(Value, CacheStanding)> {
    let container: Value = serde_json::from_slice(&reader.limited_part("container.json", 4096)?).map_err(invalid)?;
    if container.get("format").and_then(Value::as_str) != Some(VERSION) {
        return Err(invalid("container version"));
    }
    let manifest: Value = serde_json::from_slice(&reader.limited_part(MANIFEST, max_manifest())?).map_err(invalid)?;
    let standing = standing(&manifest, document).ok_or_else(|| invalid("model cache key"))?;
    Ok((manifest, standing))
}

/// The model `manifest` ([`read_manifest`]) describes, its bodies decoded from `reader`'s
/// payload.
pub(super) fn decode_geometry<R: Read + Seek>(reader: &mut PackageReader<R>, mut manifest: Value) -> Result<SavedModel> {
    let data = reader.limited_part(PAYLOAD, max_design())?;
    if manifest.get("payload").and_then(Value::as_str) != Some(digest(&data).as_str()) {
        return Err(invalid("model cache payload key"));
    }
    let count = |v: Option<&Value>| v.and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()).ok_or_else(|| invalid("model cache number"));
    let slices = manifest
        .get("slices")
        .and_then(Value::as_array)
        .filter(|b| !b.is_empty() && b.len() <= MAX_UNIQUE)
        .ok_or_else(|| invalid("cached bodies"))?;
    let mut end = 0usize;
    let mut parts = Vec::with_capacity(slices.len());
    for s in slices {
        let (offset, length) = (count(s.get(0))?, count(s.get(1))?);
        if offset != end {
            return Err(invalid("overlapping cached bodies"));
        }
        end = end.checked_add(length).ok_or_else(|| invalid("cached body length"))?;
        parts.push(data.get(offset..end).ok_or_else(|| invalid("truncated cached body"))?);
    }
    if end != data.len() {
        return Err(invalid("trailing cached data"));
    }
    let decoded = solidcraft_kernel::map_on_threads(&parts, 16, |bytes| decode_cached_body(bytes));
    let unique = decoded.into_iter().map(Option::flatten).collect::<Option<Vec<_>>>().ok_or_else(|| invalid("cached body"))?;
    let body = |v: Option<&Value>| unique.get(count(v)?).ok_or_else(|| invalid("cached body index"));
    let shares = manifest
        .get("shares")
        .and_then(Value::as_array)
        .filter(|s| s.len() <= MAX_UNIQUE)
        .ok_or_else(|| invalid("cached shares"))?
        .iter()
        .map(|i| Ok(solidcraft_kernel::DisplayShare::new(body(Some(i))?.clone())))
        .collect::<Result<Vec<_>>>()?;
    let table = manifest
        .get("bodies")
        .and_then(Value::as_array)
        .filter(|s| !s.is_empty() && s.len() <= MAX_RECORDS)
        .ok_or_else(|| invalid("cached body table"))?;
    let mut bodies = Vec::with_capacity(table.len());
    for entry in table {
        let mut b = body(entry.get(0))?.clone();
        if let Some(share) = entry.get(1) {
            let s = shares.get(count(Some(share))?).ok_or_else(|| invalid("cached share index"))?;
            let numbers: Vec<f64> = serde_json::from_value(entry.get(2).cloned().unwrap_or(Value::Null)).map_err(invalid)?;
            b = b.with_display_share(s, matrix_of(&numbers)?);
        }
        bodies.push(b);
    }
    let records = manifest.get_mut("model").map(Value::take).ok_or_else(|| invalid("cached model"))?;
    if solidcraft_kernel::persistent_cache_backend().is_none() {
        return Err(invalid("model cache disabled after an explicit kernel override"));
    }
    Ok(SavedModel { records, bodies })
}

/// A 4 x 4 matrix from its 16 numbers in storage order, finite.
fn matrix_of(numbers: &[f64]) -> Result<[[f64; 4]; 4]> {
    if numbers.len() != 16 || numbers.iter().any(|x| !x.is_finite() || x.abs() > 1e12) {
        return Err(invalid("cached matrix"));
    }
    let mut t = [[0.0; 4]; 4];
    for (slot, x) in t.iter_mut().flatten().zip(numbers) {
        *slot = *x;
    }
    Ok(t)
}

pub(super) fn geometry_preview(document: &[u8], model: &SavedModel) -> Result<DesignPreview> {
    let doc = Document::from_json(std::str::from_utf8(document).map_err(invalid)?)?;
    let world = solidcraft_doc::world_state(&doc, &*model.final_state()?)?;
    let mut preview = DesignPreview::default();
    let mut triangles = 0usize;
    let mut display_bytes = 0usize;
    let faces: usize = world.bodies.iter().map(|b| b.body.face_count()).sum();
    let detail = if faces > 20_000 {
        1
    } else if faces > 4_000 {
        4
    } else {
        8
    };
    let mut work = 1_000_000usize;
    for entry in &world.bodies {
        // A mesh body is drawn with its own triangles; a B-rep body with a coarse mesh of it.
        let made;
        let (positions, faces) = match entry.body.triangle_mesh() {
            Some(own) => own,
            None => {
                made = solidcraft_kernel::native_preview_mesh(&entry.body, detail, &mut work).map_err(invalid)?;
                (made.positions.as_slice(), made.triangles.as_slice())
            }
        };
        triangles = triangles.saturating_add(faces.len());
        display_bytes = display_bytes.saturating_add(positions.len().saturating_mul(24)).saturating_add(faces.len().saturating_mul(84));
        if triangles > 1_000_000 || display_bytes > 128 << 20 {
            return Err(invalid("regenerated display budget"));
        }
        let displayed = MeshData {
            name: entry.name.clone(),
            positions: positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect(),
            triangles: faces.iter().flatten().copied().collect(),
            color: entry.body.color(),
            corner_normals: entry.body.triangle_corner_normals().unwrap_or_default().iter().flatten().flat_map(|n| [n.x, n.y, n.z]).collect(),
            fan_diagonals: Default::default(),
        };
        validate_mesh(&displayed)?;
        preview.meshes.push(displayed);
    }
    Ok(preview)
}

pub(super) const ENTRIES: [&str; 2] = [MANIFEST, PAYLOAD];
