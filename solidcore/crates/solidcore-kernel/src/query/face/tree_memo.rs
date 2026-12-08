//! Not upstream (T-5008): content-keyed memo of built trimmed surface caches across bodies.
//!
//! A boolean that runs once per surface (the shell's piecewise merge runs one per offset
//! surface) builds the trimmed surface cache of the same unchanged face again and again: each
//! run works on a new copy of the body, and the port keeps no cache between runs. Upstream
//! reuses a cache an earlier call built. This memo keeps a face's built cache under the face's
//! [`bounds_memo::face_digest`] (the same key function as the face box memo), with the face's
//! loop-use, edge-use and vertex-use handles stored by their place in the face's loops. A hit
//! maps the stored handles to the current face's handles at the same places, so a copy of the
//! body with other ids reuses it.
//!
//! A cache is kept only when its build left the face's digest as it found it (the build makes
//! missing UV trims and can raise tolerances; a face that needed that is not kept), and a hit
//! is taken only where a build would run on a face with that digest, so the hit is the cache
//! the build makes. Gated on [`Kernel::memoize_curve_caches`] and shared across kernels with
//! [`crate::kernel::SharedMemos`], as the face box memo is; clearing it changes no result, only
//! speed.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use crate::error::{EntityRef, Result, SolidError};
use crate::geom::content::{ContentId, Digest};
use crate::query::face::bounds_memo;
use crate::surface::surface_cache::p1::SurfaceCache;
use crate::surface::trim_srf_cache::TrimSrfCache;
use crate::topology::{Brep, FaceId};
use crate::Kernel;

/// Cap on kept caches; cleared on overflow so memory stays bounded.
const MOST_FACE_TREES: usize = 2048;

/// Which caller's build a kept cache stands for: the two build different caches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Site {
    /// `face_context::prepare_face_surface_cache` (the factory's cache with its tree).
    Prepared,
    /// `query::face::p2::face_cache_tree` (the tree of a fresh cache the surface keeps).
    Kept,
}

/// A kept cache, its handles replaced by their places in [`FaceKey::entities`] (0 is the
/// surface handle).
enum FaceTree {
    Prepared(SurfaceCache<u32>),
    Kept(TrimSrfCache<u32>),
}

/// Content-keyed memo of built trimmed surface caches, shared across kernels via
/// [`crate::kernel::SharedMemos`].
#[derive(Default)]
pub(crate) struct FaceTreeMemo {
    entries: HashMap<ContentId, FaceTree>,
    hits: u64,
    misses: u64,
    clears: u64,
}

impl std::fmt::Debug for FaceTreeMemo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "FaceTreeMemo({} trees [{}h/{}m], {} clears)",
            self.entries.len(),
            self.hits,
            self.misses,
            self.clears
        )
    }
}

fn lock(memo: &Mutex<FaceTreeMemo>) -> std::sync::MutexGuard<'_, FaceTreeMemo> {
    memo.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The key of a face's build and the face's entities in loop order.
pub(crate) struct FaceKey {
    key: ContentId,
    entities: Vec<EntityRef>,
}

/// The key of a build of face `f`'s cache at `site`: the face's digest, everything else the
/// build reads that the digest leaves out (the kernel's trim-building switches, the boolean and
/// editing state, the cache's state before the build in `state`), and the shape of the face's
/// loops. `None` when the memo is off, the face has no digest or an edge use has no UV trim
/// (the build would make it).
pub(crate) fn face_key(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    site: Site,
    state: &dyn std::fmt::Debug,
) -> Option<FaceKey> {
    let salt = bounds_memo::salt(k, b)?;
    let digest = bounds_memo::face_digest(b, f, salt)?;
    let mut d = Digest::new();
    d.tag(0x7EE5);
    d.hashed(&digest);
    d.hashed(&site);
    let caches = &k.caches;
    d.bool(caches.prove_lazy_trim_raise);
    d.bool(caches.hold_trim_raise.get());
    d.bool(caches.refit_raising_trims.get());
    d.bool(caches.refit_loose_trims.get());
    d.bool(caches.cover_across_sweeps.get());
    d.bool(caches.cover_spline_by_analytic.get());
    d.bool(caches.close_trim_proofs_at_largest_gap.get());
    d.bool(k.context.doing_boolean());
    d.bool(b.editing_enabled());
    d.bool(b.is_surface_owner_cleared(f));
    let _ = std::fmt::write(&mut d, format_args!("{state:?}"));

    let mut entities = vec![EntityRef::Face(f)];
    let loopuses = crate::topology::face::p4::upward_loopuses(b, f, false, None).ok()?;
    d.usize(loopuses.len());
    for lu in loopuses {
        entities.push(EntityRef::Loopuse(lu));
        let edgeuses = crate::topology::loopuse::edgeuses(b, lu, None, None).ok()?;
        d.usize(edgeuses.len());
        for eu in edgeuses {
            crate::topology::edgeuse::p1::uv_trim_curve(b, eu).ok()?.0?;
            entities.push(EntityRef::Edgeuse(eu));
            if let Some(e) = crate::topology::edgeuse::p1::edge(b, eu).ok()? {
                entities.push(EntityRef::Edge(e));
            }
        }
        let vertexuses = crate::topology::loopuse::vertexuses(b, lu, None).ok()?;
        d.usize(vertexuses.len());
        for vu in vertexuses {
            let vu = vu?;
            entities.push(EntityRef::Vertexuse(vu));
            if let Some(v) = crate::topology::vertexuse::vertex(b, vu).ok()? {
                entities.push(EntityRef::Vertex(v));
            }
        }
    }
    // (the places of the entities, not their ids: a copy with other ids has the same key)
    d.usize(entities.len());
    Some(FaceKey {
        key: d.finish(),
        entities,
    })
}

impl FaceKey {
    /// The caller's handles of the face's entities, the surface handle first.
    ///
    /// # Errors
    ///
    /// Those of `handle_of`.
    pub(crate) fn handles<O: Copy>(
        &self,
        surface_handle: O,
        handle_of: &dyn Fn(EntityRef) -> Result<O>,
    ) -> Result<Vec<O>> {
        let mut out = Vec::with_capacity(self.entities.len() + 1);
        out.push(surface_handle);
        for &e in &self.entities {
            out.push(handle_of(e)?);
        }
        Ok(out)
    }

    /// Whether `after` (the key once the build ran) is this key: the build left the face as it
    /// found it.
    pub(crate) fn same(&self, after: Option<&FaceKey>) -> bool {
        after.is_some_and(|a| a.key == self.key)
    }
}

fn place<O: Copy + PartialEq>(handles: &[O], o: O) -> Result<u32> {
    handles
        .iter()
        .position(|h| *h == o)
        .and_then(|i| u32::try_from(i).ok())
        .ok_or_else(|| {
            SolidError::invalid_input(
                "query::face::tree_memo",
                "cache names an object outside the face",
            )
        })
}

fn handle<O: Copy>(handles: &[O], i: u32) -> Result<O> {
    handles.get(i as usize).copied().ok_or_else(|| {
        SolidError::invalid_input("query::face::tree_memo", "kept place outside the face")
    })
}

/// `read` of the entry kept under `key`, counted as a hit when it answers.
fn get<T>(k: &Kernel, key: ContentId, read: impl FnOnce(&FaceTree) -> Option<T>) -> Option<T> {
    let mut memo = lock(&k.caches.face_tree_memo);
    let found = memo.entries.get(&key).and_then(read);
    if found.is_some() {
        memo.hits = memo.hits.saturating_add(1);
    } else {
        memo.misses = memo.misses.saturating_add(1);
    }
    found
}

fn put(k: &Kernel, key: ContentId, entry: FaceTree) {
    let mut memo = lock(&k.caches.face_tree_memo);
    if memo.entries.len() >= MOST_FACE_TREES && !memo.entries.contains_key(&key) {
        memo.entries.clear();
        memo.clears = memo.clears.saturating_add(1);
    }
    memo.entries.insert(key, entry);
}

/// The kept [`Site::Prepared`] cache of `key` in the handles `handles`, its surface's owner
/// and cache slot taken from `owner` (the surface the build would have cached), as a cache
/// moved to a copied body is ([`crate::surface::surface::Surface::copy_cache_slot_of`]).
pub(crate) fn lookup_prepared<O: Copy + PartialEq>(
    k: &Kernel,
    key: &FaceKey,
    handles: &[O],
    owner: &crate::surface::surface::Surface,
) -> Option<SurfaceCache<O>> {
    let mut cache = get(k, key.key, |entry| match entry {
        FaceTree::Prepared(kept) => kept.map_handles(|i| handle(handles, i)).ok(),
        FaceTree::Kept(_) => None,
    })?;
    cache.surface_mut().adopt_owner_of(owner);
    cache.surface_mut().share_cache_slot_of(owner);
    cache.rekey_trimmed_face().ok()?;
    Some(cache)
}

/// Keeps `cache`, built at [`Site::Prepared`] under `key`, when every handle it names is one
/// of `handles`.
pub(crate) fn insert_prepared<O: Copy + PartialEq>(
    k: &Kernel,
    key: &FaceKey,
    handles: &[O],
    cache: &SurfaceCache<O>,
) {
    if let Ok(mut kept) = cache.map_handles(|o| place(handles, o)) {
        kept.surface_mut().detach_cache_slot();
        put(k, key.key, FaceTree::Prepared(kept));
    }
}

/// The kept [`Site::Kept`] cache of `key` in the handles `handles`, owner as
/// [`lookup_prepared`].
pub(crate) fn lookup_kept<O: Copy + PartialEq>(
    k: &Kernel,
    key: &FaceKey,
    handles: &[O],
    owner: &crate::surface::surface::Surface,
) -> Option<TrimSrfCache<O>> {
    let mut cache = get(k, key.key, |entry| match entry {
        FaceTree::Kept(kept) => kept.map_handles(|i| handle(handles, i)).ok(),
        FaceTree::Prepared(_) => None,
    })?;
    cache.base_mut().surface_mut().adopt_owner_of(owner);
    cache.base_mut().surface_mut().share_cache_slot_of(owner);
    cache.base_mut().rekey_trimmed_face().ok()?;
    Some(cache)
}

/// Keeps `cache`, built at [`Site::Kept`] under `key`, as [`insert_prepared`].
pub(crate) fn insert_kept<O: Copy + PartialEq>(
    k: &Kernel,
    key: &FaceKey,
    handles: &[O],
    cache: &TrimSrfCache<O>,
) {
    if let Ok(mut kept) = cache.map_handles(|o| place(handles, o)) {
        kept.base_mut().surface_mut().detach_cache_slot();
        put(k, key.key, FaceTree::Kept(kept));
    }
}

/// Diagnostic counts `(entries, hits, misses)`.
pub(crate) fn stats(k: &Kernel) -> (usize, u64, u64) {
    let memo = lock(&k.caches.face_tree_memo);
    (memo.entries.len(), memo.hits, memo.misses)
}
