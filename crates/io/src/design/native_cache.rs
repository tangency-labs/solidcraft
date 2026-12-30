//! The model cache: a design's evaluated timeline (every feature's result and the state after
//! it, [`SavedModel`]), saved with it so opening need not evaluate it again. Bodies use
//! SolidCraft's exact native B-rep encoding (a mesh body, its own triangles); the key ties the
//! cache to the exact document, and to the source, platform and geometry kernel that computed it
//! (docs/design-container.md).
use super::*;
use solidcraft_doc::{ModelState, SavedModel};
use solidcraft_format::container::sha256;

/// The format of a cache whose payload is packed ([`repeats`]).
const FORMAT: &str = "solidcraft-model-cache/12";
/// The same with an inclined wall in it, which no reader that ignores its direction takes.
const INCLINED_FORMAT: &str = "solidcraft-model-cache/13";
/// The two before those (0.77.0 and earlier), still read: their payload is the bodies as they are,
/// not packed. All else is the same.
const UNPACKED_FORMAT: &str = "solidcraft-model-cache/10";
const UNPACKED_INCLINED_FORMAT: &str = "solidcraft-model-cache/11";
// Only caches with drafted or separate walls need a reader that understands them. A reader
// that sees the old format could turn the difference into permanent base features. A design
// with both names both, so a reader that knows only one of them evaluates it again.
// So does one with distances that an older reader keeps but doesn't build by (`own_distances`
// lists the kinds of features that have them, which `SavedModel::reads_own_distances` compares).
fn model_format(records: &Value, packed: bool) -> String {
    let has = |key: &str| records.get(key).and_then(Value::as_u64) == Some(1);
    let version = match (packed, has("rib_growth_records")) {
        (true, false) => FORMAT,
        (true, true) => INCLINED_FORMAT,
        (false, false) => UNPACKED_FORMAT,
        (false, true) => UNPACKED_INCLINED_FORMAT,
    };
    let walls = match (has("rib_draft_records"), has("rib_new_body_records")) {
        (true, true) => "+rib-draft+rib-new-body",
        (true, false) => "+rib-draft",
        (false, true) => "+rib-new-body",
        (false, false) => "",
    };
    let distances = if records.get("own_distances").is_some() { "+own-distances" } else { "" };
    format!("{version}{walls}{distances}")
}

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

/// The most text a kept model's records can take: a model with more is never kept, so a caller
/// that keeps a copy only to open faster need not make one
/// ([`solidcraft_doc::Model::final_sketches_fit`]).
pub fn max_model_records() -> usize {
    max_manifest()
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
pub(super) fn evaluation() -> String {
    format!("{}/{}-{}", crate::evaluation_source(), std::env::consts::ARCH, std::env::consts::OS)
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
    #[cfg(test)]
    tries::PACKED.with(|n| n.set(n.get() + 1));
    use std::io::Write as _;
    let level = deflate_level(entry, bytes.len());
    if deflate::in_pieces(bytes.len()) {
        return Ok(deflate::deflated(bytes, level)?.iter().fold(0, |n, piece| n.saturating_add(piece.len())));
    }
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

/// How many caches a save made up to find one that fits, and how many parts it packed only to know
/// their size, on this test's thread.
#[cfg(test)]
pub(super) mod tries {
    use std::cell::Cell;
    thread_local! {
        pub static MADE: Cell<usize> = const { Cell::new(0) };
        pub static PACKED: Cell<usize> = const { Cell::new(0) };
    }
    /// The counts since the last call.
    pub fn take() -> (usize, usize) {
        (MADE.take(), PACKED.take())
    }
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
    // The bodies count as large as they are unpacked: that is what opening the design takes.
    let check_fits = |cache: &Written| -> Result<std::result::Result<(), FitError>> {
        let (manifest, payload) = (&cache.manifest, &cache.payload);
        if manifest.len() > cap {
            return Ok(Err(FitError::Manifest(manifest.len())));
        }
        if cache.bodies_len() > max_payload {
            return Ok(Err(FitError::Payload(cache.bodies_len())));
        }
        let raw = cache.len();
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
        if let Ok(cache) = encoded.cache(&model.records, &every, document) {
            match check_fits(&cache)? {
                Ok(()) => return Ok((cache.manifest, cache.payload)),
                Err(err) => {
                    why = Some(describe(&err));
                    budget = max_raw.min(next_budget(cache.len(), &err));
                }
            }
        }
    } else {
        why =
            Some(format!("unpacked bodies are {} MB, over the {} MB unpacked room in the file", total >> 20, expanded_space.min(max_payload) >> 20));
    }
    // Fewer states. The bodies are encoded already: a state costs the slices it adds. They have the
    // payload's limit and the records the manifest's, so a choice within both fits at the first try
    // (#41291). Where the file has room for nearly all of it unpacked, the choice stays within that:
    // no part is packed only to learn its size.
    let unpacked = (file_space.saturating_sub(64) / 1001).saturating_mul(1000);
    // The bodies' table and the slices' places are not counted by the choice.
    let unpacked = unpacked.saturating_sub(model.bodies.len().saturating_mul(64).saturating_add(4096));
    if unpacked >= max_payload / 8 * 7 {
        budget = budget.min(unpacked);
    }
    let size = |s: &usize| encoded.slices.get(*s).map_or(0, |bytes| bytes.len());
    let pieces: Vec<Vec<(usize, usize)>> = encoded
        .bodies
        .iter()
        .map(|(s, placed)| std::iter::once(s).chain(placed.as_ref().and_then(|(part, _)| encoded.parts.get(*part))).map(|s| (*s, size(s))).collect())
        .collect();
    for tried in 0..TRIES {
        let Some((thin, kept, counted)) = model.thinned_within(&pieces, max_payload, budget, &encoded.unusable) else { break };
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
        let Ok(cache) = encoded.cache(&thin.records, &kept, document) else {
            why = Some("it could not be encoded within the record and body limits".into());
            if smallest {
                break;
            }
            budget = counted / 2;
            continue;
        };
        match check_fits(&cache)? {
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
                    return Ok((cache.manifest, cache.payload));
                }
                log::info!(
                    "the model cache ({} MB) does not fit the design file: saved the states of {} of {} features ({} MB), opening evaluates the others again",
                    total >> 20,
                    features.iter().filter(|f| f.get("state").is_some()).count(),
                    features.len(),
                    cache.len() >> 20
                );
                return Ok((cache.manifest, cache.payload));
            }
            Err(err) => {
                why = Some(describe(&err));
                if smallest {
                    break;
                }
                // What the choice did not count (the bodies' table, the slices) or compression
                // ratio took the room: choose again within less than it counted, so each try keeps less.
                budget = tighter(tried, counted, next_budget(counted, &err));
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

/// How often [`encode_model_with_budget`] chooses fewer states before it gives up.
const TRIES: usize = 16;

/// The budget for the next choice, after `tried` choices of which the last counted `counted` bytes
/// and did not fit: the `proposed` one, and in the second half of the tries at most half of what
/// was counted. A proposal takes the compressed size to follow the unpacked size, and it does not:
/// a state that repeats the one before it adds next to nothing to the file, so leaving it out
/// saves next to nothing. The last choice is the final state alone, which is kept at any budget.
fn tighter(tried: usize, counted: usize, proposed: usize) -> usize {
    if tried + 2 >= TRIES {
        0
    } else if tried >= TRIES / 2 {
        proposed.min(counted / 2)
    } else {
        proposed
    }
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
struct Encoded {
    /// Each stored body's encoding (kept apart: only what a cache keeps is copied into its payload).
    slices: Vec<std::sync::Arc<Vec<u8>>>,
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

impl Encoded {
    fn of(model: &SavedModel, document: &[u8]) -> Result<Self> {
        // What to encode: every body, and the part every placed copy shows.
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
        let bodies: Vec<&solidcraft_kernel::Body> = model.bodies.iter().chain(shares.iter().map(|s| s.original())).collect();
        // Deduplicate identical bodies before encoding, round-trip decoding and hashing: repeated
        // body instances (and shared display parts) then encode once instead of once per record,
        // while preserving first-seen slice order and refusal attribution byte for byte.
        let mut unique_bodies: Vec<&solidcraft_kernel::Body> = Vec::new();
        let mut unique_first_idx: Vec<usize> = Vec::new();
        let mut body_to_unique: Vec<usize> = Vec::with_capacity(bodies.len());
        {
            let mut by_key: std::collections::HashMap<BodyEncodeKey<'_>, Vec<usize>> = std::collections::HashMap::with_capacity(bodies.len());
            for (idx, &b) in bodies.iter().enumerate() {
                let bucket = by_key.entry(BodyEncodeKey::of(b)).or_default();
                let found = bucket.iter().copied().find(|&u| unique_bodies.get(u).is_some_and(|other| b.same(other)));
                let u = match found {
                    Some(existing) => existing,
                    None => {
                        let u = unique_bodies.len();
                        unique_bodies.push(b);
                        unique_first_idx.push(idx);
                        bucket.push(u);
                        u
                    }
                };
                body_to_unique.push(u);
            }
        }
        // A body the last save encoded, unchanged since ([`LastEncoded`]), takes those bytes:
        // they were checked to decode to it then.
        let kept: Vec<Option<EncodedBody>> = LastEncoded::bytes_for(&unique_bodies);
        #[cfg(test)]
        ENCODED_UNIQUE.with(|n| n.set(n.get() + kept.iter().filter(|k| k.is_none()).count()));
        let work: Vec<(&solidcraft_kernel::Body, Option<EncodedBody>)> = unique_bodies.iter().copied().zip(kept).collect();
        // A body is kept only when it decodes to itself: one the codec gave back with other
        // topology (two loose vertices more on a pattern copy cut by an extrude) would open as
        // another body. Then no state that holds it is kept (a state lists all of its bodies, so
        // it cannot be kept without one), and opening the design evaluates those again; when
        // the final state holds it, nothing is kept ([`encode_model_with_budget`]).
        let encoded = solidcraft_kernel::map_on_threads(&work, 16, |(b, kept)| {
            if let Some(encoded) = kept {
                return Ok(encoded.clone());
            }
            if b.is_mesh() {
                let Some(bytes) = encode_mesh_body(b) else {
                    return Err("mesh body could not be encoded".into());
                };
                let Some(back) = decode_mesh_body(&bytes) else {
                    return Err("mesh body could not be decoded back".into());
                };
                if !same_mesh(b, &back) {
                    return Err("mesh body differed on round-trip".into());
                }
                return Ok(EncodedBody::new(bytes));
            }
            let bytes = solidcraft_kernel::encode_native_body(b).map_err(|e| format!("native body encoding failed: {e}"))?;
            let back = solidcraft_kernel::decode_native_body(&bytes).map_err(|e| format!("native body decoding failed: {e}"))?;
            let (fa, ea, va, sa) = (b.face_count(), b.edge_count(), b.vertex_count(), b.shell_count());
            let (fb, eb, vb, sb) = (back.face_count(), back.edge_count(), back.vertex_count(), back.shell_count());
            if (fa, ea, va, sa) != (fb, eb, vb, sb) {
                return Err(format!(
                    "body differed on round-trip: decoded with {fb} faces, {eb} edges, {vb} vertices vs original {fa} faces, {ea} edges, {va} vertices"
                ));
            }
            Ok(EncodedBody::new(bytes))
        });
        LastEncoded::keep(&unique_bodies, &encoded, last_encoded_bytes());
        let mut slices = Vec::new();
        let mut by_digest = std::collections::HashMap::new();
        let mut unique_slices = Vec::with_capacity(encoded.len());
        let mut failed_unique = vec![false; encoded.len()];
        let mut failures = Vec::new();
        for (u, res) in encoded.into_iter().enumerate() {
            let detail = match res {
                Some(Ok(EncodedBody { bytes, digest })) => {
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
            let idx = unique_first_idx.get(u).copied().unwrap_or(u);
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

    /// The cache of a model with these `records`, whose bodies are these of the model's (indices
    /// here). Refused when it holds too many bodies or they are too large.
    fn cache(&self, records: &Value, bodies: &[usize], document: &[u8]) -> Result<Written> {
        #[cfg(test)]
        tries::MADE.with(|n| n.set(n.get() + 1));
        if bodies.is_empty() || bodies.len() > MAX_RECORDS {
            return Err(invalid("cached body count"));
        }
        // The slices stored, in the order first needed: the bodies', then their parts'.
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
        let stored = order.iter().map(|s| self.slices.get(*s).ok_or_else(|| invalid("cached body"))).collect::<Result<Vec<_>>>()?;
        let length = stored.iter().fold(0usize, |n, bytes| n.saturating_add(bytes.len()));
        if length > max_design() || stored.len() > MAX_UNIQUE {
            return Err(invalid("model cache size"));
        }
        let mut data = Vec::with_capacity(length);
        let mut slices = Vec::with_capacity(stored.len());
        for bytes in stored {
            slices.push(json!([data.len(), bytes.len()]));
            data.extend_from_slice(bytes);
        }
        let payload = repeats::pack(&data);
        let kernel = solidcraft_kernel::persistent_cache_kernel().ok_or_else(|| invalid("model cache disabled after an explicit kernel override"))?;
        let manifest = serde_json::to_vec(&Manifest {
            app: env!("CARGO_PKG_VERSION"),
            bodies: table,
            build: build(),
            document: digest(document),
            // A model saved while its checks still ran ([`SavedModel::is_unchecked`]) is written
            // as another build's: no build takes it as the design's model, and a window shows it
            // at once while it rebuilds the design.
            evaluation: if records.get("unchecked").and_then(Value::as_bool) == Some(true) {
                format!("{}/unchecked", evaluation())
            } else {
                evaluation()
            },
            format: &model_format(records, true),
            kernel: &kernel,
            model: records,
            payload: digest(&payload),
            producer: PRODUCER,
            shares,
            slices,
            unpacked: data.len(),
        })
        .map_err(invalid)?;
        Ok(Written { manifest, payload, unpacked: data.len() })
    }
}

/// A model cache as written: the bytes of its two entries.
struct Written {
    manifest: Vec<u8>,
    payload: Vec<u8>,
    /// How long the bodies are, unpacked.
    unpacked: usize,
}

impl Written {
    /// The most a reader holds of the bodies. Bodies without repeats are a little longer packed.
    fn bodies_len(&self) -> usize {
        self.unpacked.max(self.payload.len())
    }

    /// The most a reader holds of the cache.
    fn len(&self) -> usize {
        self.manifest.len().saturating_add(self.bodies_len())
    }
}

/// A model cache's manifest as written: the model's records are written where they are, not
/// copied into a JSON tree first (copying a large model's records took as long as writing them,
/// and a cache too big for the file is written again for each try at fewer states). The fields
/// are in the order a JSON object keeps its keys (sorted).
#[derive(serde::Serialize)]
struct Manifest<'a> {
    app: &'a str,
    bodies: Vec<Value>,
    build: String,
    document: String,
    evaluation: String,
    format: &'a str,
    kernel: &'a str,
    #[serde(serialize_with = "write_records")]
    model: &'a Value,
    payload: String,
    producer: &'a str,
    shares: Vec<usize>,
    slices: Vec<Value>,
    unpacked: usize,
}

/// Keep evaluation times available to SavedModel::thinned_without when choosing states.
/// On disk the reader still expects a numeric time, but two runs of the same feature should
/// write the same bytes (#33202). Only replace model.features[*].ms, without copying records.
/// A cache that left states out (a feature without one that did not fail) keeps the times: which
/// states it holds follows them already, and a design opened from it and saved again needs them
/// to choose the same states. Without them the features evaluated while opening, the quick ones,
/// outranked the ones taken from the file, and every other save dropped the slowest feature's
/// state.
fn write_records<S: serde::Serializer>(records: &Value, serializer: S) -> std::result::Result<S::Ok, S::Error> {
    use serde::ser::{Serialize, SerializeMap};

    struct Feature<'a>(&'a Value);
    impl Serialize for Feature<'_> {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
            let Some(fields) = self.0.as_object() else { return self.0.serialize(serializer) };
            let zero = Value::from(0.0);
            serializer.collect_map(fields.iter().map(|(key, value)| (key, if key == "ms" && value.is_number() { &zero } else { value })))
        }
    }

    struct Features<'a>(&'a [Value]);
    impl Serialize for Features<'_> {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
            serializer.collect_seq(self.0.iter().map(Feature))
        }
    }

    let Some(fields) = records.as_object() else { return records.serialize(serializer) };
    let left_out = |feature: &Value| feature.get("state").is_none() && feature.get("errored").and_then(Value::as_bool) != Some(true);
    if fields.get("features").and_then(Value::as_array).is_some_and(|features| features.iter().any(left_out)) {
        return records.serialize(serializer);
    }
    let mut map = serializer.serialize_map(Some(fields.len()))?;
    for (key, value) in fields {
        if let ("features", Value::Array(features)) = (key.as_str(), value) {
            map.serialize_entry(key, &Features(features))?;
        } else {
            map.serialize_entry(key, value)?;
        }
    }
    map.end()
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
    // As [`read_bodies`] tells them apart: only a packed payload has a length to unpack to.
    let packed = manifest.get("unpacked").is_some_and(|n| !n.is_null());
    let format = model_format(manifest.get("model")?, packed);
    if !(is("format", &format) && is("producer", PRODUCER) && is("kernel", &kernel) && is("document", &digest(document))) {
        return None;
    }
    let ours = is("evaluation", &evaluation()) && source_trusted(crate::evaluation_source(), cfg!(any(test, feature = "trust-unknown-source")));
    Some(if ours { CacheStanding::Current } else { CacheStanding::Stale })
}

/// The fitted rounds a model cache another build wrote holds, and where the bodies they were made
/// on are in its payload.
#[derive(Default)]
pub(super) struct OtherRounds {
    /// `None` where this build wrote the cache.
    rounds: Option<solidcraft_doc::saved_radii::RecordedRounds>,
    slices: Value,
    bodies: Value,
    payload: Value,
    unpacked: Value,
}

impl OtherRounds {
    /// Those of `manifest`; none where this build wrote it.
    pub(super) fn of(manifest: &Value) -> Self {
        let rounds = manifest.get("model").filter(|_| by_another_build(manifest)).map(solidcraft_doc::saved_radii::rounds_in_records);
        if rounds.is_none() {
            return Self::default();
        }
        let part = |k: &str| manifest.get(k).cloned().unwrap_or(Value::Null);
        Self { rounds, slices: part("slices"), bodies: part("bodies"), payload: part("payload"), unpacked: part("unpacked") }
    }

    /// Whether another build wrote the cache.
    pub(super) fn by_another(&self) -> bool {
        self.rounds.is_some()
    }

    /// Give `doc`'s reduced fillets the radii they have here, reading the bodies they were made on
    /// from `reader`'s payload with the checks [`decode_geometry`] has. The fillets whose saved
    /// round is not all here are returned ([`Document::keep_saved_radii`]).
    pub(super) fn keep<R: Read + Seek>(&self, reader: &mut PackageReader<R>, doc: &mut Document) -> Vec<String> {
        let Some(rounds) = &self.rounds else { return Vec::new() };
        let mut data: Option<Option<Vec<u8>>> = None;
        let mut read = std::collections::BTreeMap::new();
        let mut body = |i: usize| -> Option<solidcraft_kernel::Body> {
            let number = |v: Option<&Value>| v.and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok());
            let slice = number(self.bodies.get(i)?.get(0))?;
            let data = data.get_or_insert_with(|| read_bodies(reader, &self.payload, &self.unpacked).ok());
            let data = data.as_ref()?;
            read.entry(slice)
                .or_insert_with(|| {
                    let at = self.slices.get(slice)?;
                    let (offset, length) = (number(at.get(0))?, number(at.get(1))?);
                    decode_cached_body(data.get(offset..offset.checked_add(length)?)?)
                })
                .clone()
        };
        doc.keep_saved_radii(rounds, &mut body)
    }
}

/// Whether another build's evaluation wrote `manifest`: not one this build saved while its checks
/// still ran, which stands as another's ([`CacheStanding::Stale`]) though its sizes are ours.
pub(super) fn by_another_build(manifest: &Value) -> bool {
    let by = manifest.get("evaluation").and_then(Value::as_str).unwrap_or_default();
    by.strip_suffix("/unchecked").unwrap_or(by) != evaluation()
}

/// The native bodies the last save encoded, by [`solidcraft_kernel::EncodedIdentity`] (#28222):
/// the next save takes the bytes of a body unchanged since instead of encoding it and decoding it
/// back again. Only the last save's bodies are kept, at most [`last_encoded_bytes`] of them, and a
/// save replaces them all, so a body no longer saved is let go at the next save.
struct LastEncoded;

/// The most bytes [`LastEncoded`] keeps: a whole saved model, which is at most the design file
/// limit in force. Someone who raised the limit for a large design saves it as fast again as a
/// smaller one; the default limit keeps what it always did. A limit lowered since takes effect at
/// the next save.
fn last_encoded_bytes() -> usize {
    max_design()
}

/// A body as the cache stores it, and the SHA-256 of that: worked out once, on the thread that
/// encoded it, and shared by the save and [`LastEncoded`].
#[derive(Clone)]
struct EncodedBody {
    bytes: std::sync::Arc<Vec<u8>>,
    digest: [u8; 32],
}

impl EncodedBody {
    /// `bytes` without the room the encoder left behind them, which [`LastEncoded`] would keep too.
    fn new(mut bytes: Vec<u8>) -> Self {
        bytes.shrink_to_fit();
        Self { digest: sha256(&bytes), bytes: std::sync::Arc::new(bytes) }
    }
}

type LastEncodedMap = std::collections::HashMap<usize, Vec<(solidcraft_kernel::EncodedIdentity, EncodedBody)>>;

#[cfg(not(test))]
static LAST_ENCODED: std::sync::Mutex<Option<LastEncodedMap>> = std::sync::Mutex::new(None);

#[cfg(test)]
thread_local! {
    /// [`LAST_ENCODED`] of this test's thread: tests run side by side, and one's saves must not
    /// change what another's encode.
    static LAST_ENCODED: std::sync::Mutex<Option<LastEncodedMap>> = const { std::sync::Mutex::new(None) };
}

/// `f` on the kept bodies; `None` when their lock was poisoned (nothing is kept then).
fn with_last_encoded<R>(f: impl FnOnce(&mut Option<LastEncodedMap>) -> R) -> Option<R> {
    #[cfg(not(test))]
    return LAST_ENCODED.lock().ok().map(|mut last| f(&mut last));
    #[cfg(test)]
    return LAST_ENCODED.with(|last| last.lock().ok().map(|mut last| f(&mut last)));
}

impl LastEncoded {
    /// For each body, the bytes the last save encoded it to, when it is unchanged since.
    fn bytes_for(bodies: &[&solidcraft_kernel::Body]) -> Vec<Option<EncodedBody>> {
        with_last_encoded(|last| last.as_ref().map(|last| Self::find(last, bodies))).flatten().unwrap_or_else(|| vec![None; bodies.len()])
    }

    fn find(last: &LastEncodedMap, bodies: &[&solidcraft_kernel::Body]) -> Vec<Option<EncodedBody>> {
        bodies
            .iter()
            .map(|b| {
                if b.is_mesh() {
                    return None;
                }
                let bucket = last.get(&b.solid_id())?;
                bucket.iter().find(|(id, _)| id.matches(b)).map(|(_, encoded)| encoded.clone())
            })
            .collect()
    }

    /// Keep what this save encoded, at most `limit` bytes of it, for the next save, in place of
    /// what the last one did.
    fn keep(bodies: &[&solidcraft_kernel::Body], encoded: &[Option<std::result::Result<EncodedBody, String>>], limit: usize) {
        let mut map = LastEncodedMap::new();
        let mut total = 0usize;
        for (b, res) in bodies.iter().zip(encoded) {
            let Some(Ok(encoded)) = res else { continue };
            if b.is_mesh() || total.saturating_add(encoded.bytes.len()) > limit {
                continue;
            }
            total = total.saturating_add(encoded.bytes.len());
            let id = solidcraft_kernel::encoded_identity(b);
            map.entry(id.bucket()).or_default().push((id, encoded.clone()));
        }
        with_last_encoded(|last| *last = Some(map));
    }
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
pub fn import_store_identity() -> Option<String> {
    let kernel = solidcraft_kernel::persistent_cache_kernel()?;
    if !source_trusted(crate::evaluation_source(), cfg!(any(test, feature = "trust-unknown-source"))) {
        return None;
    }
    Some(json!([FORMAT, PRODUCER, kernel, evaluation()]).to_string())
}

#[derive(serde::Deserialize)]
struct ManifestIdentity {
    app: Option<String>,
    build: Option<String>,
    evaluation: Option<String>,
    format: Option<String>,
    kernel: Option<String>,
    producer: Option<String>,
}

/// Whether a model cache manifest stream (`cache/model.json`) matches this running build's
/// import-cache identity (format, producer, app version, build commit/target, evaluation source,
/// and persistent kernel). Deserializes only the small identity fields so large `bodies`/`model`
/// sections are skipped without allocating a full JSON tree. Returns `None` when persistent
/// kernel caching is disabled or reading hits a transient I/O error (indeterminate), and
/// `Some(false)` on confirmed corruption or mismatched identity.
pub(super) fn manifest_matches_import_build(reader: impl std::io::Read) -> Option<bool> {
    let kernel = solidcraft_kernel::persistent_cache_kernel()?;
    let manifest = match serde_json::from_reader::<_, ManifestIdentity>(std::io::BufReader::new(reader)) {
        Ok(manifest) => manifest,
        Err(e) if e.is_io() => return None,
        Err(_) => return Some(false),
    };
    Some(
        manifest.format.as_deref() == Some(FORMAT)
            && manifest.producer.as_deref() == Some(PRODUCER)
            && manifest.app.as_deref() == Some(env!("CARGO_PKG_VERSION"))
            && manifest.build.as_deref() == Some(build().as_str())
            && manifest.evaluation.as_deref() == Some(evaluation().as_str())
            && manifest.kernel.as_deref() == Some(kernel.as_str()),
    )
}

/// A build whose evaluation source could not be hashed (`"unknown"`) never trusts a cache,
/// unless `in_tests` (the `trust-unknown-source` feature is only enabled by dev-dependencies).
pub(super) fn source_trusted(source: &str, in_tests: bool) -> bool {
    source != "unknown" || in_tests
}

/// [`read_geometry_with`], a cache another build computed too, saying which it read.
pub(super) fn read_geometry_any_build<R: Read + Seek>(reader: &mut PackageReader<R>, document: &[u8]) -> Result<(SavedModel, CacheStanding)> {
    read_geometry(reader, document)
}

pub(super) fn read_geometry_with<R: Read + Seek>(reader: &mut PackageReader<R>, document: &[u8]) -> Result<SavedModel> {
    current_only(read_geometry(reader, document))
}

fn current_only(read: Result<(SavedModel, CacheStanding)>) -> Result<SavedModel> {
    match read? {
        (model, CacheStanding::Current) => Ok(model),
        (_, CacheStanding::Stale) => Err(invalid("model cache key")),
    }
}

/// The model cache and how it stands. A stale cache is decoded with every bound and check a
/// current one has: it is the same untrusted input.
fn read_geometry<R: Read + Seek>(reader: &mut PackageReader<R>, document: &[u8]) -> Result<(SavedModel, CacheStanding)> {
    let (manifest, standing) = read_manifest(reader, document)?;
    // Validate the small parametric metadata before decoding any geometry.
    #[cfg(test)]
    VALIDATED.with(|n| n.set(n.get() + 1));
    Document::from_json(std::str::from_utf8(document).map_err(invalid)?)?;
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

/// The bytes of a cache's bodies, from `reader`'s payload: `payload` and `unpacked` are the
/// manifest's fields, the digest of the entry and how long the bodies are unpacked. Without the
/// latter they are not packed ([`UNPACKED_FORMAT`]).
pub(super) fn read_bodies<R: Read + Seek>(reader: &mut PackageReader<R>, payload: &Value, unpacked: &Value) -> Result<Vec<u8>> {
    let data = reader.limited_part(PAYLOAD, max_design())?;
    if payload.as_str() != Some(digest(&data).as_str()) {
        return Err(invalid("model cache payload key"));
    }
    if unpacked.is_null() {
        return Ok(data);
    }
    // The ZIP directory counts the bodies as they are packed: count them unpacked before that.
    let length = unpacked.as_u64().and_then(|n| usize::try_from(n).ok()).filter(|n| *n <= max_design() && reader.has_room_unpacked(data.len(), *n));
    length.and_then(|length| repeats::unpack(&data, length)).ok_or_else(|| invalid("packed model cache bodies"))
}

/// What becomes of the exact geometry of the bodies a model cache holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Geometry {
    /// In memory, every body's.
    #[default]
    Loaded,
    /// Left in the cache's bytes until something reads it (`solidcraft_kernel::open_stored_body`).
    Stored,
}

/// The model `manifest` ([`read_manifest`]) describes, its bodies decoded from `reader`'s
/// payload.
pub(super) fn decode_geometry<R: Read + Seek>(reader: &mut PackageReader<R>, manifest: Value) -> Result<SavedModel> {
    decode_geometry_as(reader, manifest, Geometry::Loaded)
}

/// [`decode_geometry`], every body checked alike and its geometry kept as `geometry` says.
pub(super) fn decode_geometry_as<R: Read + Seek>(reader: &mut PackageReader<R>, mut manifest: Value, geometry: Geometry) -> Result<SavedModel> {
    let part = |k: &str| manifest.get(k).unwrap_or(&Value::Null);
    let data = std::sync::Arc::new(read_bodies(reader, part("payload"), part("unpacked"))?);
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
        if end > data.len() {
            return Err(invalid("truncated cached body"));
        }
        parts.push(offset..end);
    }
    if end != data.len() {
        return Err(invalid("trailing cached data"));
    }
    let decoded = solidcraft_kernel::map_on_threads(&parts, 16, |range| {
        let bytes = data.get(range.clone())?;
        match geometry {
            Geometry::Stored if !bytes.starts_with(MESH_TAG) => solidcraft_kernel::open_stored_body(&data, range.clone()).ok(),
            _ => decode_cached_body(bytes),
        }
    });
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

/// `model` as a design file would keep it, held in memory: each body's exact geometry in its
/// encoding until something reads it. What a design open for viewing goes back to (#36919). The
/// bodies are encoded and checked as [`encode_model_with_budget`] does; an error names one that
/// does not come back as itself.
pub fn with_stored_geometry(model: SavedModel) -> Result<SavedModel> {
    let encoded = Encoded::of(&model, b"null")?;
    if let Some(why) = encoded.failures.first() {
        return Err(invalid(why));
    }
    let stored = solidcraft_kernel::map_on_threads(&encoded.slices, 16, |bytes| {
        if bytes.starts_with(MESH_TAG) { decode_cached_body(bytes) } else { solidcraft_kernel::open_stored_body(bytes, 0..bytes.len()).ok() }
    });
    let stored = stored.into_iter().map(Option::flatten).collect::<Option<Vec<_>>>().ok_or_else(|| invalid("stored body"))?;
    let body = |slice: usize| stored.get(slice).ok_or_else(|| invalid("stored body index"));
    let shares = encoded.parts.iter().map(|part| Ok(solidcraft_kernel::DisplayShare::new(body(*part)?.clone()))).collect::<Result<Vec<_>>>()?;
    let bodies = encoded
        .bodies
        .iter()
        .map(|(slice, placed)| {
            let own = body(*slice)?.clone();
            let Some((part, matrix)) = placed else { return Ok(own) };
            Ok(own.with_display_share(shares.get(*part).ok_or_else(|| invalid("stored share index"))?, *matrix))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(SavedModel { records: model.records, bodies })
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

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::Vec3;

    /// The next save finds the bodies that fit the limit, each with the bytes and the digest it
    /// was encoded to, and the limit is the one set for design files.
    #[test]
    fn the_last_encoded_bodies_are_kept_up_to_the_design_file_limit() {
        let cube = |x: f64| solidcraft_kernel::box_solid(Vec3::new(x, 0.0, 0.0), Vec3::new(x + 1.0, 1.0, 1.0)).unwrap();
        let (a, b) = (cube(0.0), cube(5.0));
        let bodies = [&a, &b];
        let encode = |body| Some(Ok(EncodedBody::new(solidcraft_kernel::encode_native_body(body).unwrap())));
        let encoded: Vec<Option<std::result::Result<EncodedBody, String>>> = vec![encode(&a), encode(&b)];
        let sizes: Vec<usize> = encoded.iter().flatten().flatten().map(|e| e.bytes.len()).collect();
        let found = |limit| {
            LastEncoded::keep(&bodies, &encoded, limit);
            LastEncoded::bytes_for(&bodies)
        };
        let both = found(sizes[0] + sizes[1]);
        for (kept, was) in both.iter().zip(encoded.iter().flatten().flatten()) {
            let kept = kept.as_ref().expect("a body within the limit is kept");
            assert!(std::sync::Arc::ptr_eq(&kept.bytes, &was.bytes), "shared, not copied");
            assert_eq!(kept.digest, was.digest);
        }
        let one: Vec<bool> = found(sizes[0] + sizes[1] - 1).iter().map(Option::is_some).collect();
        assert_eq!(one, [true, false]);
        assert_eq!(last_encoded_bytes(), max_design());
    }

    /// 200 states of 10,000 bytes unpacked, whose file takes 10,000 bytes for the first and 10 for
    /// each more, as they repeat it. Room for 10,500 holds 51 of them. In proportion to the unpacked
    /// size, each choice would leave out ever fewer states and stop above 51 (12,000 bytes for 200
    /// gives 175 states, which take 11,740, and so on); the choices here end at one that fits.
    #[test]
    fn choosing_fewer_states_ends_at_some_that_fit() {
        let (state, room) = (10_000_usize, 10_500_usize);
        let packed = |states: usize| 10_000 + 10 * (states - 1);
        let choose = |next: &dyn Fn(usize, usize, usize) -> usize| {
            let mut budget = 200 * state;
            for tried in 0..TRIES {
                let states = (budget / state).max(1);
                if packed(states) <= room {
                    return Some(states);
                }
                let counted = states * state;
                budget = next(tried, counted, (counted * room / packed(states)).min(counted - 1));
            }
            None
        };
        assert_eq!(choose(&|_, _, proposed| proposed), None);
        assert!(choose(&tighter).is_some_and(|states| (25..=51).contains(&states)));
        // However little a state left out saves, the last choice is the final state alone.
        assert_eq!(tighter(TRIES - 2, 1 << 40, 1 << 39), 0);
    }
}
