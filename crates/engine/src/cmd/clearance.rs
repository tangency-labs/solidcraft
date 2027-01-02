//! Clearance (`inspect.clearance`): in one call, which bodies overlap and by how much, which
//! come closer than a clearance and where, and each body's nearest neighbours. Pairs are pruned
//! by bounding boxes grown by the clearance, then by the bodies' meshes (which lie within their
//! chord tolerance of the faces); distances are measured on the exact faces and edges
//! ([`solidcraft_kernel::body_distance`]) and overlaps by intersecting the bodies. The pairs
//! that are left run in parallel. A pair whose bodies have not changed or moved since a call
//! with the same settings measured it is not measured again ([`PairCache`]), nor are a body's box
//! and the nearest neighbours' distances; within one sweep, nor is a body's triangle set.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::clash_review::Found;
use solidcraft_geom::mesh_distance::{TriangleSet, box_gap};
use solidcraft_geom::prelude::*;
use solidcraft_geom::{Aabb3, Bvh, Mesh, NearestBoxes};
use solidcraft_kernel::{BodyDistance, DistanceShape, KernelFormMask};

use super::CommandSpec;
use super::interference::{BothOrders, CheckedOrder};
use super::motion::{CableJunctions, Elsewhere};
use crate::params::{bad, num, str_, string_list};
use crate::schema::clearance::{
    Clearance as ClearanceReply, ClearanceParams, IntendedPair, MAX_CLEARANCE, MAX_NEAREST, NearPair, Neighbour, Overlap, OverlapBounds,
    SavedContactSides, Unchecked,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CONTRACT: TypedContract<ClearanceParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("inspect.clearance", "Clearance", crate::checked!("inspect.clearance", check_clearance))
    .icon("interference")
    .noundo()
    .contract(&CONTRACT)
    .output(output_schema_for::<ClearanceReply>)
    .params(
    "bodies?: [names] (default: every solid body, in world placement, but those in `against`; mesh bodies are not measured); against?: [names] (only pairs with one body in `bodies` and the other here); \
     ignore_thread_engagement?: bool (default false: a threaded part of the library seated in a tapped hole of its own thread, same size and pitch on the same axis, is listed in thread_engagements: [{a: the screw, b: the tapped body, designation, engagement_length_mm}] and also stays in overlaps and near; true: it is left out of overlaps and near; a screw on the axis of a tapped hole of its size and pitch but of the other hand, such as one in a hole of a mirrored body (a body mirror makes a right-hand thread left-hand), stays in overlaps and near either way and is listed in thread_hand_mismatches: [{a: the screw, b: the tapped body, designation, screw_hand, hole_hand, overlap_length_mm}]); \
     min_volume?: mm³ (default 0.01: smaller overlaps count as contact); clearance?: mm (default 0: report pairs closer than this); \
     nearest?: n (each body of `bodies` gets its n nearest others); pairs?: [[body_a, body_b], …] (exactly these pairs, no `bodies` × `against` product: not with `bodies` or `against`; a body paired with itself is refused, a pair listed twice or in both orders is checked once); skip_within?: \"occurrence\" (pairs of bodies of one occurrence) | \
     \"component\" (pairs of bodies inside one placed component, its subcomponents included) | null; envelopes?: bool (default false: component envelopes, solid.bounding_solid with `component`, are left out unless named; true: each is checked instead of the bodies inside it, and a body named inside one means it; an envelope is never paired with a body inside it); tolerance?: mm (default 1e-6: a gap \
     below it is contact, 0); review?: bool (default false; true compares with the last saved check, assembly.clash_review.save_check, whose settings count where this call gives none: each pair of overlaps, near and intended then has review: {state: new | changed | open | to_fix | accepted, decision?: accepted | to_fix | open and reason? (what assembly.clash_review.set or assembly.intended_contact.add saved), change?: moved | value, was?: {volume_mm3?, center?, distance_mm?}, moved_mm?}, and the reply has review: {compared_with? (the saved check), counts {new, changed, open, to_fix, accepted, fixed, not_checked}, fixed: [{a, b, was, decision?, reason?, gone?: [names of the bodies the design no longer has]}], not_checked: [{a, b, why, was?, decision?, reason?}]}; changed: the volume or gap differs by more than 1 % and more than min_volume or tolerance, or the overlap moved by more than 0.1 mm as seen from one of the bodies, or the bodies against each other (not when both moved together, or one only turned about its own centre); a finding is fixed only when the pair was measured clear or a body is gone) → overlaps: [{a, b, volume_mm3, area_mm2, bbox, center}] and near (below) leave out the pairs declared intended, for the session (inspect.interference exclude_pairs with a reason) or saved in the design (assembly.intended_contact.add): those are intended?: [{a, b, reason, volume_mm3? | distance_mm?, saved?: {a, b: {body? | occurrence? | gone_body?}} (the saved contact's sides: pass each one's value, a body's name or an occurrence's id, to assembly.intended_contact.remove; absent for a pair declared for this session only), session?: true (declared for this session, whose reason is shown; removing the saved contact leaves it intended until the session ends)}]; near: [{a, b, distance_mm, from, to, overlap_mm3?: \
     a contact's shared volume below min_volume, exact?: false when measured on the meshes, or where the search for the nearest points ended while the gap was still closing}], nearest by body (the same for pairs that overlap: 0); \
     nearest: {body: [{body, distance_mm}]} (omits pairs in unchecked); unchecked: [{a, b, reason, distance_mm?, exact?}] (pairs whose overlap could not be worked out, with non-boolean minimum distance when computable and exact: false as in near; each mesh body, STL/3MF/OBJ import, is not measured and is listed as {a: name, b: null, reason: \"mesh body: not checked\"}, also when named in `bodies` or `against`; each pair with an open body (surface body or open shell) that touches or lies inside the other is listed with reason \"open body: not checked ...\" (and distance_mm when computable); the result's `bodies` counts the solid bodies only); unchecked_count (length of `unchecked`; non-zero means the check is incomplete); pairs_checked; \
     pairs_reused (of those, measured by an earlier call: neither body changed or moved since); pairs_pruned (ruled out by their boxes); pairs_tested (the pairs measured or taken from an earlier call, as pairs_checked); truncated (true when more than 200000 pairs have boxes that meet, each box grown by half the clearance: the pairs past 200000 are not measured); ms and elapsed_ms (how long it took); note?: string (when the call makes no pair, so nothing was checked: one body in `bodies` and no `against`, or fewer than two solid bodies, or `bodies`, `against`, `pairs`, `skip_within` or `envelopes` leave none). Distances are measured on the exact faces and edges, the meshes only rule pairs out",
)];

/// Overlaps below this count as contact unless the call says otherwise (mm³).
pub(super) const MIN_VOLUME: f64 = 0.01;
/// Gaps below this are contact unless the call says otherwise (mm).
pub(super) const TOLERANCE: f64 = 1e-6;
/// Most bodies one call takes.
const MAX_BODIES: usize = 20_000;
/// Most pairs whose grown boxes meet that one call measures.
const MAX_PAIRS: usize = 200_000;
/// Most pairs `pairs` lists.
const MAX_PAIR_LIST: usize = crate::schema::clearance::MAX_PAIR_LIST;
/// Maximum concurrent workers during `inspect.clearance` mesh preparation and pair checks.
/// Caps simultaneous kernel boolean workspaces so high-core machines do not spike commit memory.
const MAX_CLEARANCE_THREADS: usize = 8;
/// Default number of pairs measured per chunk before evicting finished bodies' distance shapes
/// and transient kernel forms.
const DEFAULT_CHUNK_PAIRS: usize = 64;
/// Upper target for live `DistanceShape` triangle hierarchies kept across chunks (256 MiB).
const MAX_SHAPE_CACHE_BYTES: usize = 256 << 20;
/// Lower bound when scaling the live shape working-set budget under tight memory (16 MiB).
const MIN_SHAPE_CACHE_BYTES: usize = 16 << 20;
/// Minimum host memory / commit headroom required to start or continue a clearance batch
/// (256 MiB). Below this floor, `inspect.clearance` returns a structured error rather than risking
/// an uncatchable allocation abort that terminates a headless session.
const MIN_HEADROOM_BYTES: u64 = 256 << 20;

/// Shared definition display mesh and optional rigid world placement (`None`: identity), so
/// placed occurrences never deep-clone transformed meshes into `ModelBody` caches.
type PlacedSource = (Arc<Mesh>, Option<solidcraft_doc::Mat>);

/// Borrowed view of a body's shared mesh, rigid world placement, and uninflated mesh bounds for
/// containment checks without allocating a moved mesh.
struct PlacedMeshRef<'a> {
    mesh: &'a Mesh,
    transform: Option<solidcraft_doc::Mat>,
    mesh_bounds: Aabb3,
}

/// Releases transient SMLib / solidcore-ops kernel forms created during `inspect.clearance` (and
/// `inspect.interference`) when the command finishes or exits early, preserving any forms that
/// were already cached beforehand.
pub(super) struct KernelFormGuard<'a> {
    pub(super) bodies: &'a [&'a solidcraft_doc::ModelBody],
    pub(super) initial: &'a [KernelFormMask],
}

impl Drop for KernelFormGuard<'_> {
    fn drop(&mut self) {
        for (body, &mask) in self.bodies.iter().zip(self.initial) {
            body.body.release_kernel_forms_since(mask);
        }
    }
}

/// Worker thread cap for `inspect.clearance`, scaled down when host memory headroom is tight.
pub(super) fn clearance_worker_limit(items: usize, avail_bytes: Option<u64>) -> usize {
    let cap = match avail_bytes {
        Some(avail) if avail < (2u64 << 30) => 1,
        Some(avail) if avail < (4u64 << 30) => 2,
        Some(avail) if avail < (8u64 << 30) => 4,
        _ => MAX_CLEARANCE_THREADS,
    };
    items.clamp(1, cap)
}

/// Pair chunk size for `inspect.clearance`, shrinking under tight memory so finished bodies'
/// distance hierarchies and transient kernel forms are freed sooner.
fn chunk_size_for_memory(avail_bytes: Option<u64>) -> usize {
    match avail_bytes {
        Some(avail) if avail < (2u64 << 30) => 16,
        Some(avail) if avail < (4u64 << 30) => 32,
        _ => DEFAULT_CHUNK_PAIRS,
    }
}

/// Live `DistanceShape` byte budget, scaled down to at most one eighth of available headroom.
fn shape_cache_budget(avail_bytes: Option<u64>) -> usize {
    match avail_bytes {
        Some(avail) => usize::try_from(avail / 8).unwrap_or(MAX_SHAPE_CACHE_BYTES).clamp(MIN_SHAPE_CACHE_BYTES, MAX_SHAPE_CACHE_BYTES),
        None => MAX_SHAPE_CACHE_BYTES,
    }
}

/// The check ran out of memory: nothing is wrong with what it was asked, so not [`bad`].
fn out_of_memory(why: impl Into<String>) -> crate::EngineError {
    crate::EngineError::Other(why.into())
}

/// Refuses to start or continue a clearance batch when host memory or commit headroom has fallen
/// below [`MIN_HEADROOM_BYTES`], returning an actionable error instead of letting a subsequent
/// allocation abort the server process.
fn check_memory_headroom(avail_bytes: Option<u64>, remaining_pairs: usize, total_pairs: usize) -> Result<()> {
    if let Some(avail) = avail_bytes
        && avail < MIN_HEADROOM_BYTES
    {
        let avail_mib = avail / (1024 * 1024);
        let need_mib = MIN_HEADROOM_BYTES / (1024 * 1024);
        // Before the first pair, no choice of bodies helps: the check needs this much for any two.
        let (detail, fewer) = if total_pairs > 0 {
            (format!(" ({remaining_pairs} of {total_pairs} pairs remaining)"), ", or check fewer bodies at a time")
        } else {
            (String::new(), "")
        };
        return Err(out_of_memory(format!(
            "not enough available memory to check the bodies{detail}: {avail_mib} MiB available, at least {need_mib} MiB needed. Close designs or \
             programs you do not need, raise the memory limit if this runs in a container{fewer}"
        )));
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SkipWithin {
    Nothing,
    Occurrence,
    Component,
}

/// Reads `skip_within` (`"occurrence"`, `"component"` or `null`/absent), shared with
/// `inspect.interference`.
pub(super) fn read_skip_within(p: &Value, cmd: &str) -> Result<SkipWithin> {
    match p.get("skip_within") {
        None | Some(Value::Null) => Ok(SkipWithin::Nothing),
        Some(_) => match str_(p, "skip_within") {
            Some("occurrence") => Ok(SkipWithin::Occurrence),
            Some("component") => Ok(SkipWithin::Component),
            _ => Err(bad(cmd, "`skip_within` must be \"occurrence\", \"component\" or null")),
        },
    }
}

/// Whether `skip_within` keeps the pair of two bodies whose occurrence paths are `a` and `b`:
/// `occurrence` drops the pairs inside one occurrence, `component` those inside one placed
/// component (its subcomponents included); a body at the root is never skipped.
pub(super) fn skip_keeps_pair(skip: SkipWithin, a: &[u64], b: &[u64]) -> bool {
    match skip {
        SkipWithin::Nothing => true,
        SkipWithin::Occurrence => a.is_empty() || a != b,
        SkipWithin::Component => a.is_empty() || a.first() != b.first(),
    }
}

/// Most pairs [`PairCache`] keeps; it starts over when full.
const MAX_CACHED: usize = 2 * MAX_PAIRS;

/// Pairs measured before, by the two bodies' geometry where they stood
/// ([`solidcraft_doc::ModelBody::geometry_key`]) and the settings that shape the result
/// (clearance, smallest overlap, tolerance), and what else an earlier call worked out ([`Kept`]).
#[derive(Default)]
pub(crate) struct PairCache(HashMap<(u64, u64, [u64; 3]), PairResult>, Kept);

impl PairCache {
    /// A cache that also keeps the bodies' triangle sets ([`Kept::sets`]), for one sweep: they go
    /// with it when it ends.
    pub(crate) fn keeping_sets() -> PairCache {
        PairCache(HashMap::new(), Kept { sets: Some(HashMap::new()), ..Kept::default() })
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
        // A cache that keeps sets goes on keeping them, from empty.
        self.1 = Kept { sets: self.1.sets.as_ref().map(|_| HashMap::new()), ..Kept::default() };
    }
}

/// Most bodies' boxes, and most triangle sets, [`Kept`] keeps; each table starts over when full.
const MAX_KEPT_BOXES: usize = 4 * MAX_BODIES;

/// What `inspect.clearance` worked out besides the pairs, by geometry as [`PairCache`] keeps them.
#[derive(Default)]
struct Kept {
    /// The nearest-neighbour search's exact distances (`nearest`), by the two bodies' geometry in
    /// the order they were measured and the tolerance. Only measured distances are kept; failures
    /// and missing shapes are tried again next time.
    distances: HashMap<(u64, u64, u64), f64>,
    /// Each body's exact box over its placed mesh (or exact bounds when a face was unmeshed), and
    /// whether some face was left unmeshed.
    boxes: HashMap<u64, (Aabb3, bool)>,
    /// In a sweep's own cache only ([`PairCache::keeping_sets`]; `None` in the session's): each
    /// body's triangle set over its placed mesh, by its geometry as [`Kept::boxes`] keeps the box
    /// worked out from that same mesh. A body that stays put while another moves is indexed once
    /// per sweep, not at every position. The sets share the live shapes' budget ([`trim_sets`]).
    sets: Option<HashMap<u64, Arc<TriangleSet>>>,
}

/// Result of computing one body's clearance box: the box itself, whether any face was left
/// unmeshed, and whether the box is exact enough to keep in [`Kept::boxes`] (every face meshed,
/// or exact bounds succeeded; `false` on an outline-bounds fallback or missing mesh).
#[derive(Clone, Copy)]
struct ComputedBox {
    bbox: Aabb3,
    incomplete: bool,
    exact: bool,
}

/// Completes a body's mesh box when the mesh was empty or left any face unmeshed: uses
/// [`solidcraft_kernel::Body::exact_bounds`] when available (`exact: true`) and falls back to
/// [`solidcraft_doc::ModelBody::outline_bounds`] (`exact: false`) when exact bounds fail,
/// releasing any transient kernel forms created while computing them.
fn complete_unmeshed_box(b: &solidcraft_doc::ModelBody, mesh_box: Aabb3, initial_form: Option<KernelFormMask>) -> ComputedBox {
    let (bounds, exact) = match b.body.exact_bounds() {
        Ok(eb) => (eb, true),
        Err(_) => (b.outline_bounds(), false),
    };
    let bounds = bounds.inflated(2.0 * b.body.tolerance());
    if let Some(mask) = initial_form {
        b.body.release_kernel_forms_since(mask);
    }
    ComputedBox { bbox: mesh_box.union(&bounds), incomplete: true, exact }
}

/// Resolves each body's bounding box, `incomplete` flag and whether the box holds the whole body
/// (`ComputedBox::exact`) from `cache`, computing only missing entries via `compute_box` and
/// keeping only exact boxes.
fn resolve_boxes(
    n: usize,
    idx: &[usize],
    avail_start: Option<u64>,
    cache: &std::sync::Mutex<PairCache>,
    box_key: impl Fn(usize) -> Option<u64>,
    compute_box: impl Fn(&usize) -> ComputedBox + Sync,
) -> (Vec<Aabb3>, Vec<bool>, Vec<bool>) {
    let (mut incomplete, mut exact) = (vec![false; n], vec![false; n]);
    let mut boxes = vec![Aabb3::EMPTY; n];
    let mut kept_boxes: Vec<(usize, ComputedBox)> = Vec::new();
    let mut make: Vec<usize> = Vec::new();
    {
        let guard = cache.lock().ok();
        for &i in idx {
            match guard.as_ref().and_then(|c| c.1.boxes.get(&box_key(i)?)) {
                Some(&(bbox, incomplete)) => kept_boxes.push((i, ComputedBox { bbox, incomplete, exact: true })),
                None => make.push(i),
            }
        }
    }
    #[cfg(test)]
    tests::reuse::BOXES_MADE.with(|c| c.set(c.get() + make.len()));
    let computed: Vec<Option<ComputedBox>> = if make.len() > 1 {
        let threads = clearance_worker_limit(make.len(), avail_start);
        solidcraft_kernel::map_on_threads(&make, threads, compute_box)
    } else {
        make.iter().map(|i| Some(compute_box(i))).collect()
    };
    if let Ok(mut guard) = cache.lock() {
        for (&i, made) in make.iter().zip(&computed) {
            // Only keep an exact box (every face meshed, or exact bounds succeeded): a worker
            // failure, a missing mesh, or an outline-bounds fallback is worked out again next time.
            let (Some(made), Some(key)) = (made, box_key(i)) else { continue };
            if !made.exact {
                continue;
            }
            if guard.1.boxes.len() >= MAX_KEPT_BOXES {
                guard.1.boxes.clear();
            }
            guard.1.boxes.insert(key, (made.bbox, made.incomplete));
        }
    }
    let made = make.iter().zip(computed).filter_map(|(&i, r)| Some((i, r?)));
    for (i, computed) in kept_boxes.into_iter().chain(made) {
        if let (Some(b), Some(part), Some(whole)) = (boxes.get_mut(i), incomplete.get_mut(i), exact.get_mut(i)) {
            (*b, *part, *whole) = (computed.bbox, computed.incomplete, computed.exact);
        }
    }
    (boxes, incomplete, exact)
}

/// Each body's triangle set for `missing`, in order: from `cache` when it keeps sets and holds one
/// for the body's geometry ([`Kept::sets`]), else built by `index` on worker threads and kept
/// there. `None` for a worker that failed, `Ok(None)` for a body with no mesh, as `index` gives.
fn resolve_sets(
    missing: &[usize],
    avail: Option<u64>,
    cache: &std::sync::Mutex<PairCache>,
    set_key: impl Fn(usize) -> Option<u64>,
    index: impl Fn(&usize) -> Result<Option<TriangleSet>> + Sync,
) -> Vec<Option<Result<Option<Arc<TriangleSet>>>>> {
    let kept: Vec<Option<Arc<TriangleSet>>> = {
        let guard = cache.lock().ok();
        missing.iter().map(|&i| guard.as_ref().and_then(|c| c.1.sets.as_ref()?.get(&set_key(i)?).cloned())).collect()
    };
    let make: Vec<usize> = missing.iter().zip(&kept).filter(|(_, k)| k.is_none()).map(|(&i, _)| i).collect();
    let built: Vec<Option<Result<Option<Arc<TriangleSet>>>>> = if make.is_empty() {
        Vec::new()
    } else {
        let threads = clearance_worker_limit(make.len(), avail);
        solidcraft_kernel::map_on_threads(&make, threads, |i| index(i).map(|set| set.map(Arc::new)))
    };
    #[cfg(test)]
    tests::set_cache::SETS_MADE.with(|c| c.set(c.get() + built.iter().filter(|r| matches!(r, Some(Ok(Some(_))))).count()));
    if let Ok(mut guard) = cache.lock()
        && let Some(sets) = &mut guard.1.sets
    {
        for (&i, made) in make.iter().zip(&built) {
            let (Some(Ok(Some(set))), Some(key)) = (made, set_key(i)) else { continue };
            if sets.len() >= MAX_KEPT_BOXES {
                sets.clear();
            }
            sets.insert(key, set.clone());
        }
    }
    let mut built = built.into_iter();
    kept.into_iter().map(|k| k.map_or_else(|| built.next().flatten(), |set| Some(Ok(Some(set))))).collect()
}

/// Keeps the sets only `sets` holds within `room`, what the live shapes leave of their budget
/// ([`shape_cache_budget`]): a set a live shape holds too is counted once, with that shape. When
/// they do not fit, they all go.
fn trim_sets(sets: &mut HashMap<u64, Arc<TriangleSet>>, room: usize) {
    let alone = |set: &Arc<TriangleSet>| Arc::strong_count(set) == 1;
    let bytes = sets.values().filter(|set| alone(set)).fold(0usize, |sum, set| sum.saturating_add(set.estimated_bytes()));
    if bytes > room {
        sets.retain(|_, set| !alone(set));
    }
}

/// Measures the exact distance between two distance shapes for the nearest-neighbour search,
/// returning `Ok(None)` when either shape is missing.
fn measure_nearest_pair(shapes: &[Option<DistanceShape<'_>>], i: usize, j: usize, tolerance: f64) -> solidcraft_kernel::Result<Option<f64>> {
    let (Some(a), Some(b)) = (shapes.get(i).and_then(Option::as_ref), shapes.get(j).and_then(Option::as_ref)) else {
        return Ok(None);
    };
    Ok(solidcraft_kernel::body_distance(a, b, f64::INFINITY)?.map(|d| if d.distance < tolerance { 0.0 } else { d.distance }))
}

/// Resolves nearest-neighbour distances for `asked` from `cache`, calling `measure` only on cache
/// misses and keeping only actually measured distances (`Ok(Some(d))`). Failures, cancellations,
/// and missing shapes (`Ok(None)`) are left uncached so the next call measures them again.
fn resolve_nearest(
    asked: &[(usize, usize)],
    cache: &std::sync::Mutex<PairCache>,
    distance_key: impl Fn(usize, usize) -> Option<(u64, u64, u64)>,
    mut measure: impl FnMut(&[(usize, usize)]) -> Option<Vec<solidcraft_kernel::Result<Option<f64>>>>,
) -> Vec<solidcraft_kernel::Result<Option<f64>>> {
    let kept: Vec<Option<f64>> = {
        let guard = cache.lock().ok();
        asked.iter().map(|&(i, j)| guard.as_ref().and_then(|c| c.1.distances.get(&distance_key(i, j)?)).copied()).collect()
    };
    let pairs: Vec<(usize, usize)> = asked.iter().zip(&kept).filter(|(_, k)| k.is_none()).map(|(&pair, _)| pair).collect();
    #[cfg(test)]
    tests::reuse::NEAREST_MEASURED.with(|c| c.set(c.get() + pairs.len()));
    let Some(out) = measure(&pairs) else {
        return Vec::new();
    };
    // Only keep a measured distance: a failure, cancellation, or missing shape/mesh
    // (`Ok(None)`) is tried again next time.
    if let Ok(mut guard) = cache.lock() {
        for (&(i, j), r) in pairs.iter().zip(&out) {
            let (Ok(Some(d)), Some(key)) = (r, distance_key(i, j)) else { continue };
            if guard.1.distances.len() >= MAX_CACHED {
                guard.1.distances.clear();
            }
            guard.1.distances.insert(key, *d);
        }
    }
    let mut measured = out.into_iter();
    kept.into_iter().map(|k| k.map_or_else(|| measured.next().unwrap_or(Ok(None)), |d| Ok(Some(d)))).collect()
}

/// What one pair came to.
#[derive(Clone, Default)]
struct PairResult {
    /// Shared volume, area, box and centre.
    overlap: Option<(f64, f64, Aabb3, cad_values::Vec3)>,
    /// The shared volume's inertia tensor about that centre at unit density, where the kernel
    /// gave one.
    inertia: Option<[[f64; 3]; 3]>,
    distance: Option<BodyDistance>,
    unchecked: Option<String>,
}

impl PairResult {
    fn shares(&mut self, m: &solidcraft_kernel::MassMeasure) {
        self.overlap = Some((m.volume, m.area, m.bbox, m.centroid));
        self.inertia = m.inertia.as_deref().copied();
    }
}

/// What [`clearance`] found, for a review of it.
pub(super) struct Checked {
    pub reply: ClearanceReply,
    /// Every overlap and every pair closer than the clearance, the ones declared intended among
    /// them: the two bodies, and how they meet.
    pub found: Vec<(String, String, Found)>,
    /// For each pair asked for, what the check says of it.
    pub answers: Vec<PairAnswer>,
    /// For each two cables whose split is listed as intended, what the check says of them away from
    /// that split, and the gap it found there. `found` and `answers` are about the split itself.
    pub elsewhere: Vec<(String, String, PairAnswer, Option<Found>)>,
}

/// What a check says of one pair of bodies.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum PairAnswer {
    /// They overlap or are closer than the clearance.
    Found,
    /// Measured, or ruled out by their boxes, and neither.
    Clear,
    /// They could not be measured: why.
    Unmeasured(String),
    /// The call leaves the pair out.
    LeftOut,
}

pub(super) fn check_clearance(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.clearance";
    let reply = if super::clash_review::requested(p, cmd)? { super::clash_review::reviewed(s, p, cmd)? } else { clearance(s, p, cmd, None)?.reply };
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// The check itself. With `pairs_asked` (pairs of body names), [`Checked`] also says what it found and
/// how each of those pairs fared; without, only the reply is made.
pub(super) fn clearance(s: &Session, p: &Value, cmd: &str, pairs_asked: Option<&[[String; 2]]>) -> Result<Checked> {
    let started = web_time::Instant::now();
    let param = |k: &str, default: f64, max: f64| -> Result<f64> {
        match p.get(k) {
            None | Some(Value::Null) => Ok(default),
            Some(_) => match num(p, k) {
                Some(v) if (0.0..=max).contains(&v) => Ok(v),
                _ => Err(bad(cmd, crate::schema::clearance::up_to_message(k, max))),
            },
        }
    };
    let min_volume = param("min_volume", MIN_VOLUME, f64::MAX)?;
    let gap = param("clearance", 0.0, MAX_CLEARANCE)?;
    let tolerance = param("tolerance", TOLERANCE, 1.0)?;
    let nearest = param("nearest", 0.0, MAX_NEAREST as f64)?.floor() as usize;
    let skip = read_skip_within(p, cmd)?;

    // `pairs` lists exactly the pairs to check, so it cannot also say which bodies make them.
    let pairs_given = !p.get("pairs").is_none_or(Value::is_null);
    if pairs_given && ["bodies", "against"].into_iter().any(|k| !p.get(k).is_none_or(Value::is_null)) {
        return Err(bad(cmd, "`pairs` lists exactly the pairs to check: it cannot be combined with `bodies` or `against`"));
    }

    let use_envelopes = super::envelopes::use_envelopes(p, cmd)?;
    let ignore_engaged = super::thread_engagement::ignore_requested(p, cmd)?;
    let st = s.world_state()?;
    let envelopes = super::envelopes::Envelopes::of(s, &st);
    let (mesh_bodies, solid): (Vec<&solidcraft_doc::ModelBody>, Vec<&solidcraft_doc::ModelBody>) = st.bodies.iter().partition(|b| b.body.is_mesh());
    // Mesh bodies are not measured. A mesh body named in `bodies` or `against` is left out of the
    // pairs and listed as unchecked, rather than refused as "no solid body". With `envelopes`, a
    // body inside a component envelope is checked as that envelope.
    let solid_by_name: HashMap<&str, usize> = solid.iter().enumerate().map(|(i, b)| (b.name.as_str(), i)).collect();
    let mesh_names: HashSet<&str> = mesh_bodies.iter().map(|b| b.name.as_str()).collect();
    let named = |key: &str| -> Result<Vec<usize>> {
        let names = string_list(cmd, p, key)?;
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for n in &names {
            let n = if use_envelopes { envelopes.standing_in(n) } else { n.as_str() };
            let Some(&i) = solid_by_name.get(n) else {
                if mesh_names.contains(n) {
                    continue;
                }
                return Err(bad(cmd, format!("no solid body `{n}`")));
            };
            if seen.insert(i) {
                out.push(i);
            }
        }
        Ok(out)
    };
    let against = if p.get("against").is_none_or(Value::is_null) { None } else { Some(named("against")?) };
    // With `pairs`: the pairs as body indices, each unordered pair once; a mesh body in one is
    // left out of it and listed as unchecked.
    let mut pair_meshes: Vec<String> = Vec::new();
    let pair_set: Option<HashSet<(usize, usize)>> = if pairs_given {
        let list = match p.get("pairs") {
            Some(Value::Array(list)) if list.len() <= MAX_PAIR_LIST => list,
            Some(Value::Array(_)) => return Err(bad(cmd, format!("`pairs` must list at most {MAX_PAIR_LIST} pairs"))),
            _ => return Err(bad(cmd, "`pairs` must be a list of [body_a, body_b] pairs of body names")),
        };
        let mut set = HashSet::new();
        for (k, entry) in list.iter().enumerate() {
            let Some([Value::String(a), Value::String(b)]) = entry.as_array().map(Vec::as_slice) else {
                return Err(bad(cmd, format!("`pairs` entry {} must be [body_a, body_b]: two body names", k + 1)));
            };
            if a == b {
                return Err(bad(cmd, format!("`pairs` entry {} pairs `{a}` with itself: a body is not checked against itself", k + 1)));
            }
            let mut index: Vec<usize> = Vec::with_capacity(2);
            for n in [a, b] {
                let n = if use_envelopes { envelopes.standing_in(n) } else { n.as_str() };
                match solid_by_name.get(n) {
                    Some(&i) => index.push(i),
                    None if mesh_names.contains(n) => {
                        if !pair_meshes.iter().any(|m| m == n) {
                            pair_meshes.push(n.to_string());
                        }
                    }
                    None => return Err(bad(cmd, format!("no solid body `{n}`"))),
                }
            }
            if let (Some(&i), Some(&j)) = (index.first(), index.get(1)) {
                if i == j {
                    return Err(bad(cmd, format!("`pairs` entry {} pairs `{a}` with itself: a body is not checked against itself", k + 1)));
                }
                set.insert((i.min(j), i.max(j)));
            }
        }
        Some(set)
    } else {
        None
    };
    // Without `bodies`: every body (every body not in `against`, when it is given), the
    // envelopes left out, or with `envelopes` standing in for the bodies inside them. With
    // `pairs`: the bodies in the pairs.
    let subjects: Vec<usize> = if let Some(set) = &pair_set {
        let mut all: Vec<usize> = set.iter().flat_map(|&(i, j)| [i, j]).collect();
        all.sort_unstable();
        all.dedup();
        all
    } else if p.get("bodies").is_none_or(Value::is_null) {
        (0..solid.len())
            .filter(|i| against.as_ref().is_none_or(|a| !a.contains(i)))
            .filter(|&i| solid.get(i).is_some_and(|b| envelopes.by_default(&b.name, use_envelopes)))
            .collect()
    } else {
        named("bodies")?
    };
    if solid.len() > MAX_BODIES {
        return Err(bad(cmd, format!("at most {MAX_BODIES} bodies")));
    }
    let n = solid.len();
    let mut in_subjects = vec![false; n];
    for &i in &subjects {
        if let Some(x) = in_subjects.get_mut(i) {
            *x = true;
        }
    }
    let mut in_against = vec![false; n];
    for &i in against.iter().flatten() {
        if let Some(x) = in_against.get_mut(i) {
            *x = true;
        }
    }
    let used: Vec<bool> = (0..n).map(|i| in_subjects.get(i).copied().unwrap_or(false) || in_against.get(i).copied().unwrap_or(false)).collect();

    // The occurrence path of each body, for `skip_within`.
    let paths: HashMap<String, Vec<u64>> = s.doc.body_frames(&s.model.state()).into_iter().map(|(name, _, path, _)| (name, path)).collect();
    let path_by_body: Vec<&[u64]> = solid.iter().map(|b| paths.get(&b.name).map(Vec::as_slice).unwrap_or(&[])).collect();
    let path_of = |i: usize| path_by_body.get(i).copied().unwrap_or(&[]);
    let flag = |v: &[bool], i: usize| v.get(i).copied().unwrap_or(false);
    let allowed = |i: usize, j: usize| -> bool {
        if i == j {
            return false;
        }
        if let Some(set) = &pair_set
            && !set.contains(&(i.min(j), i.max(j)))
        {
            return false;
        }
        let paired = match &against {
            None => flag(&in_subjects, i) && flag(&in_subjects, j),
            Some(_) => (flag(&in_subjects, i) && flag(&in_against, j)) || (flag(&in_subjects, j) && flag(&in_against, i)),
        };
        if !paired {
            return false;
        }
        // An envelope around the other body is no finding.
        if let (Some(x), Some(y)) = (solid.get(i), solid.get(j))
            && envelopes.encloses(&x.name, &y.name)
        {
            return false;
        }
        skip_keeps_pair(skip, path_of(i), path_of(j))
    };

    // Snapshot pre-existing kernel forms so any SMLib / solidcore-ops forms created during this
    // call are released both between chunks and on normal or error exit.
    let initial_forms: Vec<KernelFormMask> = solid.iter().map(|b| b.body.kernel_forms_snapshot()).collect();
    let _form_guard = KernelFormGuard { bodies: &solid, initial: &initial_forms };

    // Shared definition meshes + rigid placements (never deep-cloning moved meshes into
    // `ModelBody.mesh` caches), prepared with bounded concurrency.
    let idx: Vec<usize> = (0..n).filter(|&i| flag(&used, i)).collect();
    let avail_start = solidcraft_kernel::available_memory_bytes();
    if !idx.is_empty() {
        check_memory_headroom(avail_start, 0, 0)?;
    }
    let placed_meshes: Vec<Option<PlacedSource>> = {
        let threads = clearance_worker_limit(idx.len(), avail_start);
        let made = solidcraft_kernel::map_with_local_pools(&idx, threads, |&i| {
            Ok(solid.get(i).map(|b| {
                let (m, mat) = b.mesh_in_place();
                let transform = (!solidcraft_doc::is_identity(&mat)).then_some(mat);
                (m, transform)
            }))
        });
        let mut out = vec![None; n];
        for (&i, m) in idx.iter().zip(made) {
            if let (Some(slot), Ok(m)) = (out.get_mut(i), m) {
                *slot = m;
            }
        }
        out
    };
    // Tests stand in for a mesher that leaves faces out.
    #[cfg(test)]
    let placed_meshes = unmeshed_tests::leave_out(placed_meshes, &solid);
    let compute_box = |&i: &usize| -> ComputedBox {
        let (Some(b), Some((m, transform))) = (solid.get(i), placed_meshes.get(i).and_then(Option::as_ref)) else {
            return ComputedBox { bbox: Aabb3::EMPTY, incomplete: false, exact: false };
        };
        // Over the triangles with finite corners, as a shape's set of them is. Also track
        // whether any face was left unmeshed so an incomplete or empty display mesh never
        // silently prunes a body from overlap/clearance checks.
        let mut bx = Aabb3::EMPTY;
        let mut seen_faces = vec![false; b.body.face_count()];
        for (k, t) in m.triangles.iter().enumerate() {
            let Some(p) = m.tri(t) else { continue };
            let p = match transform {
                Some(mat) => p.map(|v| solidcraft_doc::apply_point(mat, v)),
                None => p,
            };
            if !p.iter().all(|v| v.is_finite()) {
                continue;
            }
            p.into_iter().for_each(|v| bx.add(v));
            if let Some(seen) = m.tri_face.get(k).and_then(|&fi| seen_faces.get_mut(fi as usize)) {
                *seen = true;
            }
        }
        let chord = b.display_tol();
        let g = cad_values::Vec3::new(1.0, 1.0, 1.0) * if chord.is_finite() && chord > 0.0 { chord } else { 0.0 };
        let mesh_box = if bx.is_empty() { bx } else { Aabb3 { min: bx.min - g, max: bx.max + g } };
        if bx.is_empty() || seen_faces.iter().any(|&seen| !seen) {
            complete_unmeshed_box(b, mesh_box, initial_forms.get(i).copied())
        } else {
            ComputedBox { bbox: mesh_box, incomplete: false, exact: true }
        }
    };
    // A box is the body's alone, where it stands: one worked out by an earlier call is taken as
    // it was ([`Kept`]), the others are worked out here and kept when exact.
    let box_key = |i: usize| solid.get(i).and_then(|b| b.geometry_key());
    let (boxes, incomplete, exact_box) = resolve_boxes(n, &idx, avail_start, &s.clearance_cache, box_key, compute_box);
    // Tests stand in for a kernel that gives no exact box.
    #[cfg(test)]
    let (boxes, exact_box) = unmeshed_tests::outlined(boxes, exact_box, &solid);
    // A body's triangle set over the same placed mesh, for its distance shape. In a sweep, a set
    // indexed at an earlier position with the body where it stands now is taken again, by the
    // box's key ([`Kept::sets`]); the others are indexed here.
    let index = |&i: &usize| -> Result<Option<TriangleSet>> {
        let (Some(b), Some((m, mat))) = (solid.get(i), placed_meshes.get(i).and_then(Option::as_ref)) else {
            return Ok(None);
        };
        let set = TriangleSet::try_from_indexed(&m.positions, &m.triangles, &m.tri_face, mat.as_ref())
            .map_err(|_| out_of_memory(format!("not enough memory to index body `{}`; check fewer bodies at a time", b.name)))?;
        Ok(Some(set))
    };

    // Pairs whose boxes, grown by half the clearance each, meet.
    let half = cad_values::Vec3::new(1.0, 1.0, 1.0) * (gap / 2.0);
    let grown: Vec<Aabb3> = boxes.iter().map(|b| if b.is_empty() { *b } else { Aabb3 { min: b.min - half, max: b.max + half } }).collect();
    // With `pairs` the listed pairs are tested directly: sweeping every used body against the
    // others first would fill the cap with pairs nobody listed.
    let has_mesh = |i: usize| placed_meshes.get(i).is_some_and(Option::is_some);
    let (close, truncated) = match &pair_set {
        Some(set) => {
            let mut listed: Vec<(usize, usize)> = set
                .iter()
                .copied()
                .filter(|&(i, j)| match (grown.get(i), grown.get(j)) {
                    (Some(a), Some(b)) => {
                        !a.is_empty()
                            && !b.is_empty()
                            && solidcraft_geom::mesh_distance::box_gap(a, b) <= 0.0
                            && allowed(i, j)
                            && has_mesh(i)
                            && has_mesh(j)
                    }
                    _ => false,
                })
                .collect();
            listed.sort_unstable();
            let skipped = listed.len().saturating_sub(MAX_PAIRS);
            listed.truncate(MAX_PAIRS);
            (listed, skipped)
        }
        None => super::joints::overlapping_pairs(&grown, MAX_PAIRS),
    };
    let close: Vec<(usize, usize)> = close.into_iter().filter(|&(i, j)| allowed(i, j) && has_mesh(i) && has_mesh(j)).collect();
    let is_envelope: Vec<bool> = if envelopes.is_empty() { Vec::new() } else { solid.iter().map(|b| envelopes.is_envelope(&b.name)).collect() };
    let total = match &pair_set {
        Some(set) => set.iter().filter(|&&(i, j)| allowed(i, j)).count(),
        None => count_allowed_pairs(n, &in_subjects, &in_against, against.is_some(), &path_by_body, &is_envelope, skip),
    };

    // Pairs measured before come from the cache; the rest are measured in memory-bounded chunks.
    let settings = [gap.to_bits(), min_volume.to_bits(), tolerance.to_bits()];
    let cache_key = |i: usize, j: usize| Some((solid.get(i)?.geometry_key()?, solid.get(j)?.geometry_key()?, settings));
    let mut results: Vec<Option<solidcraft_kernel::Result<PairResult>>> = Vec::new();
    results
        .try_reserve_exact(close.len())
        .map_err(|_| out_of_memory("not enough memory for the results of all pairs; check fewer bodies at a time"))?;
    {
        let cache = s.clearance_cache.lock().ok();
        for &(i, j) in &close {
            let hit = cache.as_ref().and_then(|c| c.0.get(&cache_key(i, j)?)).cloned().map(Ok);
            results.push(hit);
        }
    }
    let todo: Vec<usize> = (0..close.len()).filter(|&k| results.get(k).is_some_and(Option::is_none)).collect();
    let reused = close.len() - todo.len();
    // Distance shapes are built fallibly on demand per chunk, and evicted together with transient
    // kernel forms once a body's remaining pairs finish or the live working-set budget is reached.
    let mut shapes: Vec<Option<DistanceShape<'_>>> = (0..n).map(|_| None).collect();
    let mut active_shape_bytes: usize = 0;
    let masses: Vec<super::interference::MassSlot> = (0..n).map(|_| std::sync::OnceLock::new()).collect();
    // Each body's face boxes, for the pairs answered on the B-rep ([`faces_distance`]).
    let face_boxes: Vec<FaceBoxes> = (0..n).map(|_| std::sync::OnceLock::new()).collect();
    let evict_body = |i: usize, shapes: &mut [Option<DistanceShape<'_>>], active_bytes: &mut usize| {
        if let Some(slot) = shapes.get_mut(i)
            && let Some(old) = slot.take()
        {
            *active_bytes = active_bytes.saturating_sub(old.estimated_bytes());
        }
        if let (Some(b), Some(&mask)) = (solid.get(i), initial_forms.get(i)) {
            b.body.release_kernel_forms_since(mask);
        }
    };
    let trim_shapes = |keep: &HashSet<usize>, budget: usize, shapes: &mut [Option<DistanceShape<'_>>], active_bytes: &mut usize| {
        if *active_bytes <= budget {
            return;
        }
        let mut victims: Vec<(bool, usize, usize)> =
            shapes.iter().enumerate().filter_map(|(i, slot)| slot.as_ref().map(|sh| (keep.contains(&i), sh.estimated_bytes(), i))).collect();
        // Evict bodies not needed by the next chunk first, largest hierarchies first.
        victims.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
        for (_, _, i) in victims {
            if *active_bytes <= budget {
                break;
            }
            evict_body(i, shapes, active_bytes);
        }
    };

    let mut remaining_uses = vec![0usize; n];
    for &k in &todo {
        if let Some(&(i, j)) = close.get(k) {
            if let Some(u) = remaining_uses.get_mut(i) {
                *u += 1;
            }
            if let Some(u) = remaining_uses.get_mut(j) {
                *u += 1;
            }
        }
    }

    let mut offset = 0usize;
    while offset < todo.len() {
        let avail = solidcraft_kernel::available_memory_bytes();
        check_memory_headroom(avail, todo.len() - offset, todo.len())?;
        let chunk_len = chunk_size_for_memory(avail);
        let end = (offset + chunk_len).min(todo.len());
        let chunk = todo.get(offset..end).unwrap_or(&[]);
        let threads = clearance_worker_limit(chunk.len(), avail);

        // Build missing `DistanceShape`s for this chunk's bodies (fallibly, without touching B-rep
        // records or allocating moved display meshes).
        let mut chunk_bodies: Vec<usize> = Vec::new();
        let mut chunk_seen: HashSet<usize> = HashSet::new();
        for &k in chunk {
            if let Some(&(i, j)) = close.get(k) {
                if chunk_seen.insert(i) {
                    chunk_bodies.push(i);
                }
                if chunk_seen.insert(j) {
                    chunk_bodies.push(j);
                }
            }
        }
        let missing: Vec<usize> = chunk_bodies.iter().copied().filter(|&i| shapes.get(i).is_some_and(Option::is_none)).collect();
        if !missing.is_empty() {
            let built = resolve_sets(&missing, avail, &s.clearance_cache, box_key, index);
            for (&i, item) in missing.iter().zip(built) {
                let set = item.ok_or_else(|| bad(cmd, "worker failed while indexing body for inspect.clearance"))??;
                if let (Some(slot), Some(set), Some(b), Some((m, mat))) =
                    (shapes.get_mut(i), set, solid.get(i), placed_meshes.get(i).and_then(Option::as_ref))
                {
                    let shape = DistanceShape::with_shared_triangle_set(&b.body, m, *mat, set, b.display_tol());
                    active_shape_bytes = active_shape_bytes.saturating_add(shape.estimated_bytes());
                    *slot = Some(shape);
                }
            }
        }

        let measured = solidcraft_kernel::map_with_local_pools(chunk, threads, |&k| {
            let Some(&(i, j)) = close.get(k) else { return Ok(PairResult::default()) };
            let (Some(a), Some(b)) = (shapes.get(i).and_then(Option::as_ref), shapes.get(j).and_then(Option::as_ref)) else {
                return Ok(PairResult::default());
            };
            let (Some(ba), Some(bb)) = (solid.get(i), solid.get(j)) else { return Ok(PairResult::default()) };
            let (Some((ma, ta)), Some((mb, tb))) = (placed_meshes.get(i).and_then(Option::as_ref), placed_meshes.get(j).and_then(Option::as_ref))
            else {
                return Ok(PairResult::default());
            };
            let pa = PlacedMeshRef { mesh: ma, transform: *ta, mesh_bounds: a.mesh_bounds() };
            let pb = PlacedMeshRef { mesh: mb, transform: *tb, mesh_bounds: b.mesh_bounds() };
            let incomplete_pair = flag(&incomplete, i) || flag(&incomplete, j);
            let (Some(fa), Some(fb)) = (face_boxes.get(i), face_boxes.get(j)) else { return Ok(PairResult::default()) };
            Ok(measure_pair(
                (i, &ba.body, &pa),
                a,
                (j, &bb.body, &pb),
                b,
                gap,
                min_volume,
                tolerance,
                incomplete_pair,
                (fa, fb),
                ba.is_surface() || bb.is_surface(),
                &masses,
            ))
        });
        if let Ok(mut cache) = s.clearance_cache.lock() {
            for (&k, r) in chunk.iter().zip(&measured) {
                // A pair that could not be worked out is tried again next time.
                let (Ok(r), Some(&(i, j))) = (r, close.get(k)) else { continue };
                if r.unchecked.is_some() {
                    continue;
                }
                let Some(key) = cache_key(i, j) else { continue };
                if cache.0.len() >= MAX_CACHED {
                    cache.0.clear();
                }
                cache.0.insert(key, r.clone());
            }
        }
        for (&k, r) in chunk.iter().zip(measured) {
            if let Some(slot) = results.get_mut(k) {
                *slot = Some(r);
            }
            if let Some(&(i, j)) = close.get(k) {
                if let Some(u) = remaining_uses.get_mut(i) {
                    *u = u.saturating_sub(1);
                }
                if let Some(u) = remaining_uses.get_mut(j) {
                    *u = u.saturating_sub(1);
                }
            }
        }

        // Release finished bodies immediately when `nearest == 0`, and trim live shapes to budget.
        if nearest == 0 {
            for &b in &chunk_bodies {
                if remaining_uses.get(b).copied().unwrap_or(0) == 0 {
                    evict_body(b, &mut shapes, &mut active_shape_bytes);
                }
            }
        }
        let budget = shape_cache_budget(avail);
        if active_shape_bytes > budget {
            let next_end = (end + chunk_len).min(todo.len());
            let mut keep_next: HashSet<usize> = HashSet::new();
            for &k in todo.get(end..next_end).unwrap_or(&[]) {
                if let Some(&(i, j)) = close.get(k) {
                    keep_next.insert(i);
                    keep_next.insert(j);
                }
            }
            trim_shapes(&keep_next, budget, &mut shapes, &mut active_shape_bytes);
        }
        // The sets a sweep keeps share that budget with the live shapes.
        if let Ok(mut cache) = s.clearance_cache.lock()
            && let Some(sets) = &mut cache.1.sets
        {
            trim_sets(sets, budget.saturating_sub(active_shape_bytes));
        }
        offset = end;
    }

    if nearest == 0 {
        for i in 0..n {
            evict_body(i, &mut shapes, &mut active_shape_bytes);
        }
    }
    // What becomes of the pairs asked for. "Clear" is said only of a pair both of whose boxes are
    // known and far enough apart, or that was measured.
    let place: HashMap<(usize, usize), usize> =
        if pairs_asked.is_some() { close.iter().enumerate().map(|(k, &(i, j))| ((i.min(j), i.max(j)), k)).collect() } else { HashMap::new() };
    let answer = |[a, b]: &[String; 2]| -> PairAnswer {
        let unmeasured = |why: &str| PairAnswer::Unmeasured(why.to_string());
        let (Some(&i), Some(&j)) = (solid_by_name.get(a.as_str()), solid_by_name.get(b.as_str())) else {
            return unmeasured(super::interference::MESH_NOT_CHECKED);
        };
        if !allowed(i, j) {
            return PairAnswer::LeftOut;
        }
        let Some(&k) = place.get(&(i.min(j), i.max(j))) else {
            return match (grown.get(i), grown.get(j)) {
                (Some(x), Some(y)) if has_mesh(i) && has_mesh(j) && !x.is_empty() && !y.is_empty() => {
                    if box_gap(x, y) > 0.0 {
                        // A box that is not exact can be smaller than its body.
                        let short = [i, j].into_iter().find(|&k| !flag(&exact_box, k)).and_then(|k| solid.get(k));
                        short.map_or(PairAnswer::Clear, |b| {
                            PairAnswer::Unmeasured(format!("the exact box of `{}` could not be worked out, so it may reach farther", b.name))
                        })
                    } else {
                        unmeasured("the check has more pairs than one call measures")
                    }
                }
                _ => unmeasured("a body has no shape to measure"),
            };
        };
        match results.get(k).and_then(Option::as_ref) {
            None => unmeasured("the check did not reach it"),
            Some(Err(e)) => PairAnswer::Unmeasured(e.to_string()),
            Some(Ok(PairResult { unchecked: Some(why), .. })) => unmeasured(why),
            Some(Ok(r)) if r.overlap.is_some_and(|o| o.0 >= min_volume) || r.distance.is_some_and(|d| d.distance < gap) => PairAnswer::Found,
            // The meshes stood in for the exact faces: enough to list no gap, not to call it closed.
            Some(Ok(r)) if r.distance.is_some_and(|d| !d.exact) => unmeasured("the gap could be measured on the display meshes only"),
            Some(Ok(_)) => PairAnswer::Clear,
        }
    };
    let answers: Vec<PairAnswer> = pairs_asked.unwrap_or_default().iter().map(answer).collect();
    // How each shared volume lies round its centre, for a review: the reply does not say it.
    let inertias: Vec<Option<[[f64; 3]; 3]>> =
        if pairs_asked.is_some() { results.iter().map(|r| r.as_ref()?.as_ref().ok()?.inertia).collect() } else { Vec::new() };
    let results = results.into_iter().map(|r| r.unwrap_or_else(|| Ok(PairResult::default())));

    // The mesh bodies the call was about (every one without `bodies`, else those named in
    // `bodies` or `against`) come first, so "nothing found" is not read as "no overlap".
    let mut asked: Vec<String> = Vec::new();
    for k in ["bodies", "against"] {
        asked.extend(string_list(cmd, p, k)?);
    }
    asked.extend(pair_meshes);
    let mut unchecked: Vec<Unchecked> = mesh_bodies
        .iter()
        .filter(|b| (pair_set.is_none() && p.get("bodies").is_none_or(Value::is_null)) || asked.contains(&b.name))
        .map(|b| Unchecked { a: b.name.clone(), b: None, reason: super::interference::MESH_NOT_CHECKED.to_string(), distance_mm: None, exact: None })
        .collect();
    let names: Vec<&str> = solid.iter().map(|b| b.name.as_str()).collect();
    let ctx = PairContext { names: &names, subjects: &subjects, boxes: &boxes, allowed: &allowed, gap, min_volume, nearest };
    let mut nearest_oom: Option<crate::EngineError> = None;
    // The nearest-neighbour search's distances: one measured by an earlier call, the two bodies
    // where they stood then and the same tolerance, is taken as it was ([`Kept`]); the others are
    // measured here and kept.
    let distance_key = |i: usize, j: usize| Some((solid.get(i)?.geometry_key()?, solid.get(j)?.geometry_key()?, tolerance.to_bits()));
    let kept_cache = &s.clearance_cache;
    let summary = collect_pair_results(&ctx, &close, results, &mut unchecked, |asked| {
        if nearest_oom.is_some() {
            return Vec::new();
        }
        resolve_nearest(asked, kept_cache, distance_key, |pairs| {
            let mut out: Vec<solidcraft_kernel::Result<Option<f64>>> = Vec::new();
            if out.try_reserve_exact(pairs.len()).is_err() {
                nearest_oom = Some(out_of_memory("not enough memory to find the nearest bodies; check fewer bodies at a time"));
                return None;
            }
            let mut pos = 0usize;
            while pos < pairs.len() {
                let avail = solidcraft_kernel::available_memory_bytes();
                if let Err(err) = check_memory_headroom(avail, pairs.len() - pos, pairs.len()) {
                    nearest_oom = Some(err);
                    return None;
                }
                let chunk_len = chunk_size_for_memory(avail);
                let end = (pos + chunk_len).min(pairs.len());
                let chunk = pairs.get(pos..end).unwrap_or(&[]);
                let mut missing: Vec<usize> = Vec::new();
                let mut seen: HashSet<usize> = HashSet::new();
                for &(i, j) in chunk {
                    for b in [i, j] {
                        if shapes.get(b).is_some_and(Option::is_none) && seen.insert(b) {
                            missing.push(b);
                        }
                    }
                }
                if !missing.is_empty() {
                    let built = resolve_sets(&missing, avail, kept_cache, box_key, index);
                    for (&i, item) in missing.iter().zip(built) {
                        let set = match item {
                            Some(Ok(set)) => set,
                            Some(Err(err)) => {
                                nearest_oom = Some(err);
                                return None;
                            }
                            None => {
                                nearest_oom = Some(bad(cmd, "worker failed while indexing body for inspect.clearance"));
                                return None;
                            }
                        };
                        if let (Some(slot), Some(set), Some(b), Some((m, mat))) =
                            (shapes.get_mut(i), set, solid.get(i), placed_meshes.get(i).and_then(Option::as_ref))
                        {
                            let shape = DistanceShape::with_shared_triangle_set(&b.body, m, *mat, set, b.display_tol());
                            active_shape_bytes = active_shape_bytes.saturating_add(shape.estimated_bytes());
                            *slot = Some(shape);
                        }
                    }
                }
                let threads = clearance_worker_limit(chunk.len(), avail);
                out.extend(solidcraft_kernel::map_with_local_pools(chunk, threads, |&(i, j)| {
                    if flag(&incomplete, i) || flag(&incomplete, j) {
                        // A mesh that left faces out cannot tell how near the bodies are: measured on
                        // every face of both B-reps.
                        let (Some(x), Some(y)) = (solid.get(i), solid.get(j)) else { return Ok(None) };
                        let (fx, fy): (Vec<usize>, Vec<usize>) = ((0..x.body.face_count()).collect(), (0..y.body.face_count()).collect());
                        if fx.is_empty() || fy.is_empty() {
                            return Ok(None);
                        }
                        let d = solidcraft_kernel::faces_closest(&x.body, &fx, &y.body, &fy)?;
                        return Ok(d.map(|d| if d.distance < tolerance { 0.0 } else { d.distance }));
                    }
                    measure_nearest_pair(&shapes, i, j, tolerance)
                }));
                let budget = shape_cache_budget(avail);
                if active_shape_bytes > budget {
                    let next_end = (end + chunk_len).min(pairs.len());
                    let mut keep_next: HashSet<usize> = HashSet::new();
                    for &(i, j) in pairs.get(end..next_end).unwrap_or(&[]) {
                        keep_next.insert(i);
                        keep_next.insert(j);
                    }
                    trim_shapes(&keep_next, budget, &mut shapes, &mut active_shape_bytes);
                }
                if let Ok(mut cache) = kept_cache.lock()
                    && let Some(sets) = &mut cache.1.sets
                {
                    trim_sets(sets, budget.saturating_sub(active_shape_bytes));
                }
                pos = end;
            }
            Some(out)
        })
    });
    if let Some(err) = nearest_oom {
        return Err(err);
    }

    // A threaded part in a tapped hole of its own thread is told apart (and left out when asked);
    // one in a tapped hole of its size but of the other hand stays, with the hand as the reason.
    let engaged = super::thread_engagement::ThreadIndex::new(&st);
    let mut thread_engagements = Vec::new();
    let overlaps = engaged.sift(summary.overlaps, |o| (o.a.as_str(), o.b.as_str()), ignore_engaged, &mut thread_engagements);
    let near = engaged.sift(summary.near, |n| (n.a.as_str(), n.b.as_str()), ignore_engaged, &mut thread_engagements);
    let thread_hand_mismatches =
        engaged.hand_mismatches(overlaps.iter().map(|o| (o.a.as_str(), o.b.as_str())).chain(near.iter().map(|n| (n.a.as_str(), n.b.as_str()))));
    let found: Vec<(String, String, Found)> = if pairs_asked.is_some() {
        let inertia = |o: &Overlap| {
            let (i, j) = (*solid_by_name.get(o.a.as_str())?, *solid_by_name.get(o.b.as_str())?);
            inertias.get(*place.get(&(i.min(j), i.max(j)))?).copied().flatten()
        };
        let overlaps = overlaps.iter().map(|o| (o.a.clone(), o.b.clone(), Found::overlap(o.volume_mm3, o.center, inertia(o))));
        overlaps.chain(near.iter().map(|n| (n.a.clone(), n.b.clone(), Found::Gap(n.distance_mm)))).collect()
    } else {
        Vec::new()
    };
    // Pairs declared intended, for the session or saved in the design (#32248), or cable bodies
    // meeting right at their shared branch split anchor (#32650), are listed apart.
    // A review names the contact that is the pair's decision.
    let (declared, reviewed) = (super::interference::Declared::new(s), pairs_asked.is_some());
    let cable_junctions = CableJunctions::new(s, &st);
    let mut intended = Vec::new();
    // A split says nothing about the rest of the two cables (#44956): where they come near each
    // other again is measured away from it.
    let (mut near_elsewhere, mut unread_elsewhere) = (Vec::new(), Vec::new());
    let mut elsewhere = Vec::new();
    let mut check_elsewhere = |a: &str, b: &str| {
        let (Some(&i), Some(&j)) = (solid_by_name.get(a), solid_by_name.get(b)) else { return };
        let (Some(x), Some(y)) = (solid.get(i), solid.get(j)) else { return };
        let mut say = |answer: PairAnswer, value: Option<Found>| {
            if reviewed {
                elsewhere.push((a.to_string(), b.to_string(), answer, value));
            }
        };
        if gap <= 0.0 {
            say(PairAnswer::Clear, None);
            return;
        }
        match cable_junctions.elsewhere((a, &x.body), (b, &y.body), gap) {
            Elsewhere::Clear => say(PairAnswer::Clear, None),
            Elsewhere::Near(d) => {
                let distance_mm = if d.distance < tolerance { 0.0 } else { d.distance };
                say(PairAnswer::Found, Some(Found::Gap(distance_mm)));
                near_elsewhere.push(NearPair {
                    a: a.to_string(),
                    b: b.to_string(),
                    distance_mm,
                    from: d.from.into(),
                    to: d.to.into(),
                    overlap_mm3: None,
                    exact: (!d.exact).then_some(false),
                });
            }
            Elsewhere::Unknown(reason) => {
                say(PairAnswer::Unmeasured(reason.clone()), None);
                unread_elsewhere.push(Unchecked { a: a.to_string(), b: Some(b.to_string()), reason, distance_mm: None, exact: None });
            }
        }
    };
    let overlaps: Vec<_> = overlaps
        .into_iter()
        .filter(|o| {
            if let Some(d) = declared.declaration(&o.a, &o.b, reviewed) {
                let (reason, saved, session) = (d.reason.to_string(), d.saved.map(SavedContactSides::of), d.session);
                intended.push(IntendedPair {
                    a: o.a.clone(),
                    b: o.b.clone(),
                    reason,
                    volume_mm3: Some(o.volume_mm3),
                    distance_mm: None,
                    saved,
                    session,
                });
                return false;
            }
            if !declared.has_undone_decision(&o.a, &o.b)
                && let Some(reason) = cable_junctions.why_overlap(&o.a, &o.b, o.bbox.min, o.bbox.max)
            {
                check_elsewhere(&o.a, &o.b);
                intended.push(IntendedPair {
                    a: o.a.clone(),
                    b: o.b.clone(),
                    reason,
                    volume_mm3: Some(o.volume_mm3),
                    distance_mm: None,
                    saved: None,
                    session: false,
                });
                return false;
            }
            true
        })
        .collect();
    let mut near: Vec<_> = near
        .into_iter()
        .filter(|n| {
            if let Some(d) = declared.declaration(&n.a, &n.b, reviewed) {
                let (reason, saved, session) = (d.reason.to_string(), d.saved.map(SavedContactSides::of), d.session);
                intended.push(IntendedPair {
                    a: n.a.clone(),
                    b: n.b.clone(),
                    reason,
                    volume_mm3: None,
                    distance_mm: Some(n.distance_mm),
                    saved,
                    session,
                });
                return false;
            }
            if !declared.has_undone_decision(&n.a, &n.b)
                && let Some(reason) = cable_junctions.why_near(&n.a, &n.b, n.from, n.to, n.distance_mm)
            {
                check_elsewhere(&n.a, &n.b);
                intended.push(IntendedPair {
                    a: n.a.clone(),
                    b: n.b.clone(),
                    reason,
                    volume_mm3: None,
                    distance_mm: Some(n.distance_mm),
                    saved: None,
                    session: false,
                });
                return false;
            }
            true
        })
        .collect();
    if !near_elsewhere.is_empty() {
        near.append(&mut near_elsewhere);
        near.sort_by(|x, y| x.distance_mm.total_cmp(&y.distance_mm));
    }
    unchecked.append(&mut unread_elsewhere);
    let unchecked_count = unchecked.len();
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    // One body and nothing to check it against: empty lists must not read as "clear" (#26389).
    let alone = pair_set.is_none() && against.is_none() && subjects.len() == 1 && !p.get("bodies").is_none_or(Value::is_null);
    // Any other call that left no pair to check says so as well: its empty lists are no more "clear".
    let note = if alone {
        Some("one body in `bodies` and no `against` makes no pair, so nothing was checked for overlap or clearance: name a second body, or give the others in `against`".to_string())
    } else if total == 0 {
        Some(
            "no pair of solid bodies was left to check, so nothing was checked for overlap or clearance: fewer than two solid bodies are in play, or `bodies`, `against`, `pairs`, `skip_within` or `envelopes` leave none; empty `overlaps` and `near` do not mean the bodies are clear"
                .to_string(),
        )
    } else {
        None
    };
    let reply = ClearanceReply {
        overlaps: overlaps.into_iter().map(Into::into).collect(),
        near: near.into_iter().map(Into::into).collect(),
        intended: intended.into_iter().map(Into::into).collect(),
        thread_engagements,
        thread_hand_mismatches,
        nearest: summary.nearest,
        unchecked,
        unchecked_count,
        bodies: subjects.len(),
        pairs_checked: close.len(),
        pairs_reused: reused,
        // Pairs left out for want of room are `truncated`, not pruned.
        pairs_pruned: total.saturating_sub(close.len() + if pair_set.is_some() { truncated } else { 0 }),
        pairs_tested: close.len(),
        truncated: truncated > 0,
        ms,
        elapsed_ms: ms,
        note,
        review: None,
        param_warnings: Vec::new(),
    };
    Ok(Checked { reply, found, answers, elsewhere })
}

struct PairContext<'a> {
    names: &'a [&'a str],
    subjects: &'a [usize],
    boxes: &'a [Aabb3],
    allowed: &'a dyn Fn(usize, usize) -> bool,
    gap: f64,
    min_volume: f64,
    nearest: usize,
}

struct PairSummary {
    overlaps: Vec<Overlap>,
    near: Vec<NearPair>,
    nearest: BTreeMap<String, Vec<Neighbour>>,
}

/// Turns measured close pairs into `overlaps`, `near`, `unchecked` and (when asked) `nearest`.
/// Pairs whose measurement failed (`Err` or `r.unchecked`) are excluded from `nearest` so
/// `body_distance` cannot fall back to reporting an unchecked collision as `0.0` mm contact.
fn collect_pair_results(
    ctx: &PairContext<'_>,
    close: &[(usize, usize)],
    results: impl IntoIterator<Item = solidcraft_kernel::Result<PairResult>>,
    unchecked: &mut Vec<Unchecked>,
    mut measure_distance: impl FnMut(&[(usize, usize)]) -> Vec<solidcraft_kernel::Result<Option<f64>>>,
) -> PairSummary {
    let mut known: HashMap<(usize, usize), f64> = HashMap::new();
    let mut unchecked_pairs: HashSet<(usize, usize)> = HashSet::new();
    let track_nearest = ctx.nearest > 0;
    let (mut overlaps, mut near) = (Vec::new(), Vec::new());
    let name = |i: usize| ctx.names.get(i).copied().unwrap_or("");
    let pair = |i: usize, j: usize, reason: String, distance: Option<BodyDistance>| Unchecked {
        a: name(i).to_string(),
        b: Some(name(j).to_string()),
        reason,
        distance_mm: distance.map(|d| d.distance),
        exact: distance.and_then(|d| (!d.exact).then_some(false)),
    };
    let key = |i: usize, j: usize| (i.min(j), i.max(j));
    for (&(i, j), r) in close.iter().zip(results) {
        let r = match r {
            Ok(r) => r,
            Err(e) => {
                unchecked.push(pair(i, j, e.to_string(), None));
                if track_nearest {
                    unchecked_pairs.insert(key(i, j));
                }
                continue;
            }
        };
        if let Some(reason) = r.unchecked {
            unchecked.push(pair(i, j, reason, r.distance));
            if track_nearest {
                unchecked_pairs.insert(key(i, j));
            }
            continue;
        }
        if let Some((volume, area, bbox, center)) = r.overlap
            && volume >= ctx.min_volume
        {
            overlaps.push(Overlap {
                a: name(i).to_string(),
                b: name(j).to_string(),
                volume_mm3: volume,
                area_mm2: area,
                bbox: OverlapBounds { min: bbox.min.into(), max: bbox.max.into() },
                center: center.into(),
            });
            if track_nearest {
                known.insert(key(i, j), 0.0);
            }
            continue;
        }
        let Some(d) = r.distance else { continue };
        if track_nearest {
            known.insert(key(i, j), d.distance);
        }
        if d.distance < ctx.gap {
            near.push(NearPair {
                a: name(i).to_string(),
                b: name(j).to_string(),
                distance_mm: d.distance,
                from: d.from.into(),
                to: d.to.into(),
                overlap_mm3: r.overlap.filter(|o| o.0 > 0.0).map(|o| o.0),
                exact: (!d.exact).then_some(false),
            });
        }
    }
    near.sort_by(|x, y| x.distance_mm.total_cmp(&y.distance_mm));

    let mut nearest_out = BTreeMap::new();
    if ctx.nearest > 0 {
        let nearest_allowed = |i: usize, j: usize| (ctx.allowed)(i, j) && !unchecked_pairs.contains(&key(i, j));
        let lists = nearest_lists(ctx.subjects, ctx.names.len(), ctx.nearest, ctx.boxes, &nearest_allowed, &mut known, &mut measure_distance);
        for (i, list) in lists {
            let rows = list.iter().map(|&(j, d)| Neighbour { body: name(j).to_string(), distance_mm: d }).collect();
            nearest_out.insert(name(i).to_string(), rows);
        }
    }
    PairSummary { overlaps, near, nearest: nearest_out }
}

/// One pair: its overlap when the meshes meet or one holds the other, otherwise its distance
/// when it may be closer than `gap`. `incomplete_pair`: a body's display mesh left faces out, so
/// the meshes alone cannot rule an overlap out, and the distance is measured on the exact faces
/// alone ([`faces_distance`], with the two bodies' `faces` boxes).
#[allow(clippy::too_many_arguments)]
fn measure_pair(
    (ia, ka, pa): (usize, &solidcraft_kernel::Body, &PlacedMeshRef<'_>),
    a: &DistanceShape,
    (ib, kb, pb): (usize, &solidcraft_kernel::Body, &PlacedMeshRef<'_>),
    b: &DistanceShape,
    gap: f64,
    min_volume: f64,
    tolerance: f64,
    incomplete_pair: bool,
    faces: (&FaceBoxes, &FaceBoxes),
    open_pair: bool,
    masses: &[super::interference::MassSlot],
) -> PairResult {
    let mut out = PairResult::default();
    let slack = 2.0 * (a.chord() + b.chord());
    let mesh = a.mesh_closest(b, gap + slack);
    let holds = |outer: &PlacedMeshRef<'_>, inner: &PlacedMeshRef<'_>| {
        let (ob, ib) = (outer.mesh_bounds, inner.mesh_bounds);
        let nested = ob.min.x <= ib.min.x
            && ob.min.y <= ib.min.y
            && ob.min.z <= ib.min.z
            && ib.max.x <= ob.max.x
            && ib.max.y <= ob.max.y
            && ib.max.z <= ob.max.z;
        if !nested {
            return false;
        }
        let Some(&p) = inner.mesh.positions.first() else { return false };
        let world_p = match inner.transform {
            Some(m) => solidcraft_doc::apply_point(&m, p),
            None => p,
        };
        let local_p = match outer.transform {
            Some(m) => {
                let Some(inv) = solidcraft_doc::mat_inverse(&m) else { return false };
                solidcraft_doc::apply_point(&inv, world_p)
            }
            None => world_p,
        };
        outer.mesh.contains(local_p)
    };
    let touching = mesh.is_some_and(|m| m.distance <= slack);
    let may_overlap = touching || holds(pa, pb) || holds(pb, pa) || (incomplete_pair && !solidcraft_kernel::apart(ka, kb).unwrap_or(false));
    if may_overlap && open_pair {
        // An open body (surface body, open shell) encloses no volume: the intersection boolean
        // measures none, and an empty result would read as clear. Reported, with the distance
        // unless the pair is only nested (a boundary distance misleads for a sheet inside material).
        out.unchecked = Some(super::interference::OPEN_BODY_NOT_CHECKED.to_string());
        if touching && let Ok(Some(mut d)) = solidcraft_kernel::body_distance(a, b, f64::INFINITY) {
            if d.distance < tolerance {
                d.distance = 0.0;
            }
            out.distance = Some(d);
        }
        return out;
    }
    if may_overlap {
        intersect_pair((ia, ka, a), (ib, kb, b), min_volume, tolerance, incomplete_pair, masses, &mut out);
        if out.unchecked.is_some() {
            return out;
        }
        if out.overlap.is_some_and(|o| o.0 >= min_volume) {
            return out;
        }
        if out.overlap.is_some_and(|o| o.0 > 0.0) {
            // Contact with a sliver of shared volume.
            let at = out.overlap.map(|o| o.3).unwrap_or_default();
            out.distance = Some(BodyDistance { distance: 0.0, from: at, to: at, exact: true, unproved: 0.0 });
            return out;
        }
    }
    if incomplete_pair {
        // The meshes miss faces: whatever they cover, every face of both bodies is checked on
        // the B-rep.
        if solidcraft_kernel::watch::current().is_some_and(|w| w.cancelled()) {
            out.unchecked = Some("cancelled".into());
            return out;
        }
        match faces_distance((ka, faces.0), (kb, faces.1), gap) {
            Ok(Some(mut d)) => {
                if d.distance < tolerance {
                    d.distance = 0.0;
                }
                out.distance = Some(d);
            }
            Ok(None) => {}
            Err(e) => out.unchecked = Some(format!("mesh incomplete: clearance could not be verified on unmeshed faces: {e}")),
        }
        return out;
    }
    let Some(mesh) = mesh else {
        return out;
    };
    // `mesh` is the nearest pair `body_distance(a, b, gap)` would look for first (same limit,
    // `gap` is finite): measured from it, the meshes are not walked again.
    match solidcraft_kernel::body_distance_from_mesh(a, b, mesh) {
        Ok(mut d) => {
            if d.distance < tolerance {
                d.distance = 0.0;
            }
            out.distance = Some(d);
        }
        Err(e) => out.unchecked = Some(e.to_string()),
    }
    out
}

/// Each face's kernel box ([`solidcraft_kernel::Body::face_boxes`], which holds the face), grown by
/// twice the body's tolerance, in face order; `None` for a face the kernel boxes empty or not at
/// all. The outer `None`: the kernel could not box the body's faces. Worked out once a body, when
/// a pair first needs it.
type FaceBoxes = std::sync::OnceLock<Option<Vec<Option<Aabb3>>>>;

fn boxes_of_faces<'a>(k: &solidcraft_kernel::Body, slot: &'a FaceBoxes) -> Option<&'a [Option<Aabb3>]> {
    let boxes = slot.get_or_init(|| {
        let grow = 2.0 * k.tolerance();
        let all = k.face_boxes()?;
        Some(all.into_iter().map(|x| (!x.is_empty() && x.min.is_finite() && x.max.is_finite()).then(|| x.inflated(grow))).collect())
    });
    boxes.as_deref()
}

/// The distance between B-rep bodies `a` and `b` when it is within `gap`, from their exact faces
/// alone, never a mesh. The faces of each body whose boxes ([`FaceBoxes`]) come within `gap` of a
/// face box of the other body are measured against each other on the trimmed faces, in one
/// [`solidcraft_kernel::faces_closest`]: every pair of faces within `gap` of each other is among
/// them (a face further than `gap` from a box that holds the other face is further than `gap` from
/// that face), so the minimum over them is the bodies' distance whenever it is within `gap`. A
/// face the kernel cannot box is taken. `None` when no face comes within `gap`, and for a `gap` of
/// 0 (no distance is reported then).
fn faces_distance(
    (a, boxes_a): (&solidcraft_kernel::Body, &FaceBoxes),
    (b, boxes_b): (&solidcraft_kernel::Body, &FaceBoxes),
    gap: f64,
) -> std::result::Result<Option<BodyDistance>, String> {
    if gap.is_nan() || gap <= 0.0 {
        return Ok(None);
    }
    let unboxed = "the kernel could not box the faces";
    let of_a = boxes_of_faces(a, boxes_a).ok_or(unboxed)?;
    let of_b = boxes_of_faces(b, boxes_b).ok_or(unboxed)?;
    let near = |x: &Option<Aabb3>, y: &Option<Aabb3>| match (x, y) {
        (Some(x), Some(y)) => box_gap(x, y) <= gap,
        _ => true,
    };
    // A face is taken when some face of the other body comes within `gap` of it; the box of all
    // the other body's faces rules most out first.
    let taken = |mine: &[Option<Aabb3>], theirs: &[Option<Aabb3>]| -> Vec<usize> {
        let all = theirs.iter().try_fold(Aabb3::EMPTY, |held, y| y.as_ref().map(|y| held.union(y)));
        mine.iter()
            .enumerate()
            .filter(|&(_, x)| all.is_none_or(|all| near(x, &Some(all))) && theirs.iter().any(|y| near(x, y)))
            .map(|(f, _)| f)
            .collect()
    };
    let (faces_a, faces_b) = (taken(of_a, of_b), taken(of_b, of_a));
    if faces_a.is_empty() || faces_b.is_empty() {
        return Ok(None);
    }
    let d = solidcraft_kernel::faces_closest(a, &faces_a, b, &faces_b).map_err(|e| e.to_string())?.ok_or("no exact faces to measure")?;
    Ok((d.distance <= gap).then_some(d))
}

/// Runs the exact intersection boolean for one pair under `Validation::EachStep`, retrying in
/// reversed operand order when the first order fails or misreads (a shared part bigger than the
/// smaller body or outside both boxes), checking certified disjointness (`interiors_disjoint`), retrying in
/// recentered and rigidly rotated local frames on kernel failure (verifying empty local-frame
/// results via `overlap_witness`), and falling back to a sanity-checked `Validation::Off`
/// measurement when SMLib's check alone refused the temporary overlap solid while both operands
/// passed; verifies an empty boolean result against exact interior point witnesses so a real
/// overlap is never silently reported as clear; and attaches a non-boolean fallback distance
/// when a pair still lands in `unchecked`.
fn intersect_pair(
    a: (usize, &solidcraft_kernel::Body, &DistanceShape),
    b: (usize, &solidcraft_kernel::Body, &DistanceShape),
    min_volume: f64,
    tolerance: f64,
    incomplete_pair: bool,
    masses: &[super::interference::MassSlot],
    out: &mut PairResult,
) {
    intersect_pair_with(run_intersect, a, b, min_volume, tolerance, incomplete_pair, masses, out);
}

/// [`intersect_pair`], with the two direct operand orders run by `run_direct` (tests inject a
/// boolean that misreads one order).
#[allow(clippy::too_many_arguments)]
fn intersect_pair_with(
    run_direct: impl Fn(&solidcraft_kernel::Body, &solidcraft_kernel::Body) -> solidcraft_kernel::Result<Option<solidcraft_kernel::Body>>,
    (ia, ka, a): (usize, &solidcraft_kernel::Body, &DistanceShape),
    (ib, kb, b): (usize, &solidcraft_kernel::Body, &DistanceShape),
    min_volume: f64,
    tolerance: f64,
    incomplete_pair: bool,
    masses: &[super::interference::MassSlot],
    out: &mut PairResult,
) {
    let at = shared_center(a, b, ka, kb);
    let is_cancelled = || solidcraft_kernel::watch::current().is_some_and(|w| w.cancelled());
    if is_cancelled() {
        out.unchecked = Some("cancelled".into());
        return;
    }
    let fallback_distance = |out: &mut PairResult| {
        if is_cancelled() {
            return;
        }
        if let Ok(Some(mut d)) = solidcraft_kernel::body_distance(a, b, f64::INFINITY) {
            if d.distance < tolerance {
                d.distance = 0.0;
            }
            if !incomplete_pair || (d.distance == 0.0 && d.exact) {
                out.distance = Some(d);
            }
        }
    };
    // Why a measured shared part cannot be this pair's (the boolean misread it).
    let misread = |m: &solidcraft_kernel::MassMeasure| {
        (m.volume > 0.0).then(|| super::interference::impossible_overlap_cached(m, (ia, ka), (ib, kb), masses)).flatten()
    };
    let record_overlap = |m: solidcraft_kernel::MassMeasure, out: &mut PairResult| {
        if let Some(why) = misread(&m) {
            if !is_cancelled() && solidcraft_kernel::interiors_disjoint(ka, kb) == Some(true) {
                return;
            }
            out.unchecked = Some(why);
            fallback_distance(out);
            return;
        }
        out.shares(&m);
    };
    let verify_empty = |out: &mut PairResult| {
        if is_cancelled() {
            out.unchecked = Some("cancelled".into());
            return;
        }
        match solidcraft_kernel::overlap_witness(a, b) {
            Ok(None) => {}
            Err(e) => {
                out.unchecked = Some(e.to_string());
                fallback_distance(out);
            }
            Ok(Some(witness)) => {
                // Exact point classification proved interior overlap despite the empty boolean:
                // retry shifted directly to the witness point (both operand orders) before
                // recording the pair as unchecked.
                let recovered = if is_cancelled() {
                    None
                } else if let Some(m) = intersect_shifted_overlap(ka, kb, witness, false) {
                    Some(m)
                } else if !is_cancelled() {
                    intersect_shifted_overlap(ka, kb, witness, true)
                } else {
                    None
                };
                if let Some(m) = recovered {
                    record_overlap(m, out);
                } else {
                    out.unchecked = Some(format!(
                        "overlap at [{:.3}, {:.3}, {:.3}] could not be intersected by the boolean kernel",
                        witness.x, witness.y, witness.z
                    ));
                    fallback_distance(out);
                }
            }
        }
    };

    // A pair whose shared part can't be worked out is reported, not passed as clear. SMLib's
    // check of the shared part runs here: a part it refuses is reported unless a sanity-checked
    // measurement-only fallback recovers a valid overlap when both operands passed SMLib's check.
    // A part bigger than the smaller body or outside both boxes (a misread) is not the end either:
    // the other order and the re-framed retries may read the pair right.
    let checked = |swapped: bool| {
        let (x, y) = if swapped { (kb, ka) } else { (ka, kb) };
        match run_direct(x, y) {
            Ok(None) => CheckedOrder::Empty,
            Ok(Some(o)) => match measure_near_origin(&o, at) {
                Ok(m) => match misread(&m) {
                    Some(why) => CheckedOrder::Misread(why),
                    None => CheckedOrder::Overlap(m),
                },
                Err(e) => CheckedOrder::Unmeasured(e.to_string()),
            },
            Err(e) => CheckedOrder::Failed(e),
        }
    };
    // `misread` checks every part with a volume (a re-framed part always has one): after a
    // misread, only a part without one is no answer.
    let unsettled = match super::interference::run_both_orders(checked, |m| m.volume > 0.0, is_cancelled) {
        BothOrders::Empty => return verify_empty(out),
        BothOrders::Overlap(m) => {
            out.shares(&m);
            return;
        }
        BothOrders::Unmeasured(why) => {
            out.unchecked = Some(why);
            fallback_distance(out);
            return;
        }
        BothOrders::Cancelled(why) => {
            out.unchecked = Some(why);
            return;
        }
        BothOrders::Unsettled(u) => u,
    };
    if is_cancelled() {
        out.unchecked = Some(unsettled.reason());
        return;
    }
    if solidcraft_kernel::interiors_disjoint(ka, kb) == Some(true) {
        return;
    }
    match retry_reframed_intersect(ka, kb, at, &is_cancelled) {
        ReframedIntersect::Overlap(m) => {
            record_overlap(m, out);
            return;
        }
        ReframedIntersect::Empty if unsettled.misread.is_none() => {
            verify_empty(out);
            return;
        }
        // After a misread, an empty answer is one opinion against another: the pair stays
        // unchecked unless the measurement-only fallback below recovers it.
        ReframedIntersect::Empty => {}
        ReframedIntersect::Cancelled => {
            out.unchecked = Some(unsettled.reason());
            return;
        }
        ReframedIntersect::Failed => {}
    }
    match super::interference::fallback_unchecked_overlap(
        ka,
        kb,
        (unsettled.errs.0.as_ref(), unsettled.errs.1.as_ref()),
        |o| measure_near_origin(o, at),
        |v| v > 0.0 && v >= min_volume,
        is_cancelled,
    ) {
        super::interference::UncheckedFallback::Measured(m) => {
            out.shares(&m);
        }
        super::interference::UncheckedFallback::Cancelled => {
            out.unchecked = Some(unsettled.reason());
        }
        super::interference::UncheckedFallback::NotRecovered => {
            out.unchecked = Some(unsettled.reason());
            fallback_distance(out);
        }
    }
}

fn run_intersect(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body) -> solidcraft_kernel::Result<Option<solidcraft_kernel::Body>> {
    solidcraft_kernel::validating(solidcraft_kernel::Validation::EachStep, || solidcraft_kernel::boolean(a, b, solidcraft_kernel::BoolOp::Intersect))
        .0
}

/// Outcome of retrying a failed intersection in recentered and/or rigidly rotated local frames.
#[derive(Debug)]
pub(super) enum ReframedIntersect {
    /// A rigid local-frame intersection succeeded and returned empty (no shared solid).
    Empty,
    /// A rigid local-frame intersection succeeded with a positive-volume overlap mapped back to
    /// world space.
    Overlap(solidcraft_kernel::MassMeasure),
    /// Cancelled before or during the retry.
    Cancelled,
    /// Every rigid local frame failed.
    Failed,
}

/// Bit-exact proper rotation matrices in SO(3) (column-major, zero floating-point rounding):
/// 180° about Z, +120° cyclic axis permutation `(x, y, z) -> (z, x, y)`, and its inverse
/// `(x, y, z) -> (y, z, x)`.
const ROT_Z_180: [[f64; 4]; 4] = [[-1.0, 0.0, 0.0, 0.0], [0.0, -1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
const CYCLIC_FWD: [[f64; 4]; 4] = [[0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
const CYCLIC_INV: [[f64; 4]; 4] = [[0.0, 0.0, 1.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
const SKEW_AXIS: cad_values::Vec3 = cad_values::Vec3::new(1.0, 2.0, 3.0);
const SKEW_ANGLE_RAD: f64 = 0.73;

/// Retries a failed intersection in rigid local frames around `at`:
/// 1. Translated by `-at` to the origin (when placed away from it), in both operand orders.
/// 2. Bit-exact SO(3) axis rotations (180° Z and cyclic axis permutations) around the local origin.
/// 3. One non-axis-aligned rigid rotation around the local origin to break cardinal-axis and seam
///    degeneracies.
///
/// Returns [`ReframedIntersect::Empty`] when a validated local-frame intersection succeeds empty
/// (which `inspect.clearance` still verifies via `overlap_witness` before clearing), and
/// [`ReframedIntersect::Overlap`] when a validated positive-volume solid is recovered and mapped
/// back to world space.
pub(super) fn retry_reframed_intersect(
    ka: &solidcraft_kernel::Body,
    kb: &solidcraft_kernel::Body,
    at: cad_values::Vec3,
    is_cancelled: &impl Fn() -> bool,
) -> ReframedIntersect {
    if is_cancelled() {
        return ReframedIntersect::Cancelled;
    }
    if !at.is_finite() {
        return ReframedIntersect::Failed;
    }
    let far = at.x.abs().max(at.y.abs()).max(at.z.abs()) > 1.0;
    let shift = if far { at } else { cad_values::Vec3::ZERO };
    let shifted_pair = if far {
        let Ok(ta) = solidcraft_kernel::transform(ka, -shift, cad_values::Vec3::ZERO, cad_values::Vec3::Z, 0.0) else {
            return ReframedIntersect::Failed;
        };
        let Ok(tb) = solidcraft_kernel::transform(kb, -shift, cad_values::Vec3::ZERO, cad_values::Vec3::Z, 0.0) else {
            return ReframedIntersect::Failed;
        };
        match run_local_pair(&ta, &tb, shift, Ok, is_cancelled) {
            ReframedIntersect::Failed => Some((ta, tb)),
            done => return done,
        }
    } else {
        None
    };
    let (base_a, base_b) = match shifted_pair.as_ref() {
        Some((ta, tb)) => (ta, tb),
        None => (ka, kb),
    };

    for (fwd, inv) in [(ROT_Z_180, ROT_Z_180), (CYCLIC_FWD, CYCLIC_INV), (CYCLIC_INV, CYCLIC_FWD)] {
        if is_cancelled() {
            return ReframedIntersect::Cancelled;
        }
        let (Ok(ra), Ok(rb)) = (solidcraft_kernel::transform_matrix(base_a, fwd), solidcraft_kernel::transform_matrix(base_b, fwd)) else {
            continue;
        };
        match run_local_pair(&ra, &rb, shift, |o| solidcraft_kernel::transform_matrix(&o, inv), is_cancelled) {
            ReframedIntersect::Failed => {}
            done => return done,
        }
    }

    if is_cancelled() {
        return ReframedIntersect::Cancelled;
    }
    let (Ok(ra), Ok(rb)) = (
        solidcraft_kernel::transform(base_a, cad_values::Vec3::ZERO, cad_values::Vec3::ZERO, SKEW_AXIS, SKEW_ANGLE_RAD),
        solidcraft_kernel::transform(base_b, cad_values::Vec3::ZERO, cad_values::Vec3::ZERO, SKEW_AXIS, SKEW_ANGLE_RAD),
    ) else {
        return ReframedIntersect::Failed;
    };
    run_local_pair(
        &ra,
        &rb,
        shift,
        |o| solidcraft_kernel::transform(&o, cad_values::Vec3::ZERO, cad_values::Vec3::ZERO, SKEW_AXIS, -SKEW_ANGLE_RAD),
        is_cancelled,
    )
}

/// Runs `run_intersect` in both operand orders on a rigid local-frame pair `(a, b)`, unrotating
/// any resulting solid via `unrotate` and shifting its measured centroid and bounds back by
/// `shift`.
fn run_local_pair(
    a: &solidcraft_kernel::Body,
    b: &solidcraft_kernel::Body,
    shift: cad_values::Vec3,
    unrotate: impl Fn(solidcraft_kernel::Body) -> solidcraft_kernel::Result<solidcraft_kernel::Body>,
    is_cancelled: &impl Fn() -> bool,
) -> ReframedIntersect {
    for (first, second) in [(a, b), (b, a)] {
        if is_cancelled() {
            return ReframedIntersect::Cancelled;
        }
        match run_intersect(first, second) {
            Ok(None) => return ReframedIntersect::Empty,
            Ok(Some(overlap)) => {
                if is_cancelled() {
                    return ReframedIntersect::Cancelled;
                }
                let Ok(unrotated) = unrotate(overlap) else {
                    continue;
                };
                let Ok(mut m) = solidcraft_kernel::measure_mass(&unrotated) else {
                    continue;
                };
                if !m.volume.is_finite() || m.volume <= 0.0 {
                    continue;
                }
                m.centroid += shift;
                m.bbox = Aabb3 { min: m.bbox.min + shift, max: m.bbox.max + shift };
                return ReframedIntersect::Overlap(m);
            }
            Err(_) => {}
        }
    }
    ReframedIntersect::Failed
}

/// Intersects `ka` and `kb` translated by `-at` (so a proven overlap witness sits at the origin)
/// and translates the measured overlap box and centroid back by `+at`.
fn intersect_shifted_overlap(
    ka: &solidcraft_kernel::Body,
    kb: &solidcraft_kernel::Body,
    at: cad_values::Vec3,
    swap: bool,
) -> Option<solidcraft_kernel::MassMeasure> {
    if !at.is_finite() {
        return None;
    }
    let ta = solidcraft_kernel::transform(ka, -at, cad_values::Vec3::ZERO, cad_values::Vec3::Z, 0.0).ok()?;
    let tb = solidcraft_kernel::transform(kb, -at, cad_values::Vec3::ZERO, cad_values::Vec3::Z, 0.0).ok()?;
    let (first, second) = if swap { (&tb, &ta) } else { (&ta, &tb) };
    let overlap = run_intersect(first, second).ok()??;
    let mut m = solidcraft_kernel::measure_mass(&overlap).ok()?;
    if !m.volume.is_finite() || m.volume <= 0.0 {
        return None;
    }
    m.centroid += at;
    m.bbox = Aabb3 { min: m.bbox.min + at, max: m.bbox.max + at };
    Some(m)
}

/// Center of the shared region of `a` and `b`, falling back to their exact bounding boxes when a
/// display mesh is empty or incomplete.
fn shared_center(a: &DistanceShape, b: &DistanceShape, ka: &solidcraft_kernel::Body, kb: &solidcraft_kernel::Body) -> cad_values::Vec3 {
    let region = shared_region(a, b);
    if !region.is_empty() {
        return region.center();
    }
    if let (Ok(ea), Ok(eb)) = (ka.exact_bounds(), kb.exact_bounds()) {
        let exact = ea.intersection(&eb);
        if !exact.is_empty() {
            return exact.center();
        }
    }
    cad_values::Vec3::ZERO
}

/// The box where two bodies may share volume: where their boxes meet, grown by a margin.
fn shared_region(a: &DistanceShape, b: &DistanceShape) -> Aabb3 {
    let (x, y) = (a.bounds(), b.bounds());
    let min = x.min.max(y.min);
    let max = x.max.min(y.max);
    if x.is_empty() || y.is_empty() || !(min.x <= max.x && min.y <= max.y && min.z <= max.z) {
        return Aabb3::EMPTY;
    }
    let grow = 1.0 + 0.05 * min.dist(max);
    let g = cad_values::Vec3::new(grow, grow, grow);
    Aabb3 { min: min - g, max: max + g }
}

/// [`solidcraft_kernel::measure_mass`] of `body` moved by `-at` and back: far from the origin, the
/// centre of a thin part loses its precision (its moments are large numbers that nearly cancel).
fn measure_near_origin(body: &solidcraft_kernel::Body, at: cad_values::Vec3) -> solidcraft_kernel::Result<solidcraft_kernel::MassMeasure> {
    let moved = solidcraft_kernel::transform(body, -at, cad_values::Vec3::ZERO, cad_values::Vec3::Z, 0.0)?;
    let mut m = solidcraft_kernel::measure_mass(&moved)?;
    m.centroid += at;
    m.bbox = Aabb3 { min: m.bbox.min + at, max: m.bbox.max + at };
    Ok(m)
}

/// Each subject's `count` nearest bodies, nearest first: pairs are measured in the order of their
/// boxes' gaps (a lower bound of their distance), in rounds, until the boxes of the next ones
/// are farther apart than the last neighbour kept. `known` holds distances already measured.
///
/// A subject's candidates are the bodies of `0..n` that `allowed` (a pure test) lets pair with it
/// at a finite box gap, met in the order of (box gap, body). They are met one at a time from a
/// [`Bvh`] of the boxes ([`Candidates`]), rather than listed and sorted in full for every subject,
/// and a subject's measured neighbours are read from the bodies it has a distance to (`met`)
/// rather than by looking every candidate up in `known`: the same pairs, in the same order.
fn nearest_lists(
    subjects: &[usize],
    n: usize,
    count: usize,
    boxes: &[Aabb3],
    allowed: &dyn Fn(usize, usize) -> bool,
    known: &mut HashMap<(usize, usize), f64>,
    mut measure: impl FnMut(&[(usize, usize)]) -> Vec<solidcraft_kernel::Result<Option<f64>>>,
) -> BTreeMap<usize, Vec<(usize, f64)>> {
    let key = |i: usize, j: usize| (i.min(j), i.max(j));
    let gap_of = |i: usize, j: usize| match (boxes.get(i), boxes.get(j)) {
        (Some(a), Some(b)) => box_gap(a, b),
        _ => f64::INFINITY,
    };
    // The hierarchy leaves out boxes that are not finite, and orders gaps exactly only for a
    // finite target ([`solidcraft_geom::NearestBoxes`]): with such a box, the full sorted list.
    let finite = |b: &Aabb3| [b.min, b.max].iter().all(|p| p.is_finite());
    let tree = if boxes.iter().all(|b| b.is_empty() || finite(b)) { Bvh::try_new(boxes.get(..n).unwrap_or(boxes)).ok() } else { None };
    // Each subject's candidates, by box gap.
    let start = |i: usize| match &tree {
        Some(t) => Candidates::Tree(t.nearest_boxes(boxes, boxes.get(i).copied().unwrap_or(Aabb3::EMPTY))),
        None => {
            #[cfg(test)]
            tests::LISTED.with(|c| c.set(c.get() + n));
            let mut c: Vec<(f64, usize)> = (0..n).filter(|&j| allowed(i, j)).map(|j| (gap_of(i, j), j)).filter(|(g, _)| g.is_finite()).collect();
            c.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
            Candidates::List(c, 0)
        }
    };
    let mut order: BTreeMap<usize, Candidates> = subjects.iter().map(|&i| (i, start(i))).collect();
    // The bodies each body has a distance to in `known` (only its `key` form is ever looked up).
    let mut met: HashMap<usize, Vec<usize>> = HashMap::new();
    let add_met = |met: &mut HashMap<usize, Vec<usize>>, (a, b): (usize, usize)| {
        met.entry(a).or_default().push(b);
        if a != b {
            met.entry(b).or_default().push(a);
        }
    };
    for &k in known.keys() {
        if k.0 <= k.1 {
            add_met(&mut met, k);
        }
    }
    let mut failed: HashSet<(usize, usize)> = HashSet::new();
    // The measured candidates of `i`, nearest first: those of the bodies it has a distance to that
    // pass the candidates' test.
    let measured = |known: &HashMap<(usize, usize), f64>, met: &HashMap<usize, Vec<usize>>, i: usize| -> Vec<(usize, f64)> {
        let mut l: Vec<(usize, f64)> = Vec::new();
        for &j in met.get(&i).into_iter().flatten() {
            #[cfg(test)]
            tests::SCANNED.with(|c| c.set(c.get() + 1));
            if j < n
                && allowed(i, j)
                && gap_of(i, j).is_finite()
                && let Some(&d) = known.get(&key(i, j))
            {
                l.push((j, d));
            }
        }
        l.sort_by(|x, y| x.1.total_cmp(&y.1).then(x.0.cmp(&y.0)));
        l
    };
    // Each round measures, for every subject not settled yet, the next `count` candidates.
    for _ in 0..n.max(1) {
        let mut todo: Vec<(usize, usize)> = Vec::new();
        let mut todo_set: HashSet<(usize, usize)> = HashSet::new();
        for (&i, c) in order.iter_mut() {
            let have = measured(known, &met, i);
            // Candidates whose boxes are farther apart than the `count`-th neighbour measured are
            // left for a later round.
            let bound = count.checked_sub(1).and_then(|k| have.get(k)).map_or(f64::INFINITY, |x| x.1);
            let mut added = 0;
            while added < count
                && let Some(j) = c.next_within(bound, i, allowed)
            {
                let k = key(i, j);
                if !known.contains_key(&k) && !failed.contains(&k) && todo_set.insert(k) {
                    todo.push(k);
                    added += 1;
                }
            }
        }
        if todo.is_empty() {
            break;
        }
        for (k, r) in todo.iter().zip(measure(&todo)) {
            match r {
                Ok(Some(d)) => {
                    if known.insert(*k, d).is_none() {
                        add_met(&mut met, *k);
                    }
                }
                _ => {
                    failed.insert(*k);
                }
            }
        }
    }
    order.keys().map(|&i| (i, measured(known, &met, i).into_iter().take(count).collect())).collect()
}

/// One subject's candidates, met in the order of the full list of them sorted by (box gap, body):
/// from a best-first walk of the boxes' [`Bvh`], or that list itself when some box is not finite.
enum Candidates<'a> {
    Tree(NearestBoxes<'a>),
    /// The list, and the next in it.
    List(Vec<(f64, usize)>, usize),
}

impl Candidates<'_> {
    /// The next candidate of `subject`, unless its box gap is more than `bound`: then `None`, and
    /// it is still next.
    fn next_within(&mut self, bound: f64, subject: usize, allowed: &dyn Fn(usize, usize) -> bool) -> Option<usize> {
        match self {
            Candidates::Tree(walk) => loop {
                let (_, j) = walk.next_within(bound)?;
                #[cfg(test)]
                tests::LISTED.with(|c| c.set(c.get() + 1));
                if allowed(subject, j as usize) {
                    return Some(j as usize);
                }
            },
            Candidates::List(list, next) => {
                let &(g, j) = list.get(*next)?;
                if g > bound {
                    return None;
                }
                *next += 1;
                Some(j)
            }
        }
    }
}

/// Counts of participating bodies partitioned by subject/against membership, for exact algebraic
/// pair counting without `O(N^2)` enumeration.
#[derive(Clone, Copy, Default)]
struct RoleCounts {
    s_only: usize,
    a_only: usize,
    both: usize,
}

impl RoleCounts {
    fn add(&mut self, in_subject: bool, in_against: bool) {
        match (in_subject, in_against) {
            (true, false) => self.s_only += 1,
            (false, true) => self.a_only += 1,
            (true, true) => self.both += 1,
            (false, false) => {}
        }
    }

    fn merge(self, other: Self) -> Self {
        Self { s_only: self.s_only + other.s_only, a_only: self.a_only + other.a_only, both: self.both + other.both }
    }

    fn paired(self, has_against: bool) -> usize {
        if !has_against {
            let s = self.s_only + self.both;
            s * s.saturating_sub(1) / 2
        } else {
            let s = self.s_only + self.both;
            let a = self.a_only + self.both;
            s * a - self.both * (self.both + 1) / 2
        }
    }

    fn cross(self, other: Self, has_against: bool) -> usize {
        if !has_against {
            (self.s_only + self.both) * (other.s_only + other.both)
        } else {
            self.s_only * (other.a_only + other.both)
                + self.a_only * (other.s_only + other.both)
                + self.both * (other.s_only + other.a_only + other.both)
        }
    }
}

/// Exact count of unordered pairs `(i, j)` (`0 <= i < j < n`) satisfying `allowed(i, j)`,
/// computed algebraically in `O(N * depth)` instead of `O(N^2)` enumeration.
fn count_allowed_pairs(
    n: usize,
    in_subjects: &[bool],
    in_against: &[bool],
    has_against: bool,
    path_by_body: &[&[u64]],
    is_envelope: &[bool],
    skip: SkipWithin,
) -> usize {
    let has_env = is_envelope.iter().any(|&e| e);
    let mut all = RoleCounts::default();
    let mut by_occ: HashMap<&[u64], RoleCounts> = HashMap::new();
    let mut by_comp: HashMap<u64, RoleCounts> = HashMap::new();
    let mut env_at: HashMap<&[u64], RoleCounts> = HashMap::new();
    let mut non_env_at: HashMap<&[u64], RoleCounts> = HashMap::new();

    for i in 0..n {
        let s = in_subjects.get(i).copied().unwrap_or(false);
        let a = in_against.get(i).copied().unwrap_or(false);
        let active = if has_against { s || a } else { s };
        if !active {
            continue;
        }
        all.add(s, a);
        let path = path_by_body.get(i).copied().unwrap_or(&[]);
        match skip {
            SkipWithin::Nothing => {}
            SkipWithin::Occurrence => {
                if !path.is_empty() {
                    by_occ.entry(path).or_default().add(s, a);
                }
            }
            SkipWithin::Component => {
                if let Some(&first) = path.first() {
                    by_comp.entry(first).or_default().add(s, a);
                }
            }
        }
        if has_env {
            if is_envelope.get(i).copied().unwrap_or(false) {
                env_at.entry(path).or_default().add(s, a);
            } else {
                non_env_at.entry(path).or_default().add(s, a);
            }
        }
    }

    let mut total = all.paired(has_against);
    match skip {
        SkipWithin::Nothing => {}
        SkipWithin::Occurrence => {
            for counts in by_occ.values() {
                total -= counts.paired(has_against);
            }
        }
        SkipWithin::Component => {
            for counts in by_comp.values() {
                total -= counts.paired(has_against);
            }
        }
    }

    if env_at.is_empty() {
        return total;
    }

    // Subtract pairs `{e, b}` that passed `paired` and `skip` yet are excluded because an
    // envelope `e` encloses `b` (`path(b).starts_with(path(e))`).
    // 1. Same-path pairs (`path(e) == path(b)`): still active only for root (`&[]`) or when
    //    `skip == SkipWithin::Nothing`; otherwise already subtracted by `skip`.
    for (&path, &envs) in &env_at {
        if path.is_empty() || skip == SkipWithin::Nothing {
            total -= envs.paired(has_against);
            if let Some(&non_envs) = non_env_at.get(path) {
                total -= envs.cross(non_envs, has_against);
            }
        }
    }
    // 2. Strict-prefix pairs (`path(e)` is a proper prefix of `path(b)`):
    //    - Under `SkipWithin::Component`, non-empty prefixes share `path[0]` and were already
    //      subtracted by `skip`; only root envelopes (`&[]`) remain active.
    //    - Under `SkipWithin::Nothing` or `SkipWithin::Occurrence`, every proper prefix
    //      `&path[..len]` (`0 <= len < path.len()`) is still active (`path(e) != path(b)`).
    let subtract_prefixes = |path: &[u64], counts: RoleCounts, total: &mut usize| {
        if path.is_empty() {
            return;
        }
        let max_prefix_len = match skip {
            SkipWithin::Component => 1,
            SkipWithin::Nothing | SkipWithin::Occurrence => path.len(),
        };
        for len in 0..max_prefix_len {
            if let Some(&envs) = env_at.get(&path[..len]) {
                *total -= envs.cross(counts, has_against);
            }
        }
    };
    for (&path, &envs) in &env_at {
        let combined = match non_env_at.get(path) {
            Some(&non_envs) => envs.merge(non_envs),
            None => envs,
        };
        subtract_prefixes(path, combined, &mut total);
    }
    for (&path, &non_envs) in &non_env_at {
        if !env_at.contains_key(path) {
            subtract_prefixes(path, non_envs, &mut total);
        }
    }

    total
}

#[cfg(test)]
#[path = "clearance_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "clearance_unmeshed_tests.rs"]
pub(super) mod unmeshed_tests;
