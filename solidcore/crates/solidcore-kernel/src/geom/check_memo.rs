//! Not upstream: the incremental check, from yack learnings. A body made by an operation
//! keeps most of its input's faces, edges and vertices as they were, and a design's
//! features each make the next one's input, so a check after each step met the same
//! geometry again and tested it again: on a body of 4400 faces it ran the same 45,000
//! vertex use solves per check, with about 16 vertex uses new each time (T-1208).
//!
//! The geometric tests of a face, an edge or a vertex read only its neighbourhood: a
//! face its surface, loops, trims, edges and vertices; an edge its curve, vertices, uses
//! and the surfaces of the faces round it; a vertex its point and the faces and edges at
//! it. Each such neighbourhood has a content digest ([`crate::geom::content`]): what it
//! is, not which entities it is made of, so the same neighbourhood in a later body,
//! built anew by the operation in between, has the same digest. A check that finds a
//! body valid with no report at all keeps every digest of it as clean; a later check
//! skips the geometric tests of the entities whose digests are clean, since they would
//! pass again. Its structural tests (links, owners, counts) and the body-wide tests
//! still run every time.
//! The face geometry key uses the vertex positions, tolerances and UV points.
//! Seam classification and the tolerance pass also read the vertex-to-face gap
//! slots, so they use the key that includes them. Measuring a gap can move it to
//! a sibling use of the same vertex and face without changing the geometry.
//! A face lacking trims uses the full key for both checks: giving it a trim can
//! clear a gap before the tolerance pass reads it. Its geometry key is that full key under a
//! tag of its own, so a check whose tolerance pass found the face clean while its walk did not
//! keeps the face's tolerance key alone.
//!
//! A digest is taken under everything else the tests read: the check scope and the kernel's
//! inputs. The check level is not in the digest but in the key kept for it ([`at_level`]): a
//! check at a level runs every test a check at a lower level runs, with the same predicate
//! (each test is gated by `level >= its level`,
//! [`check_brep`](crate::topology::brep::validation::check_brep)'s levels are 0 to 2, and the
//! `SM_LEVEL_GIVEN` branches, level 4, never run in it), so a pass with no report at all at a
//! level is one at every lower level too, and its digests are kept as clean at each of them:
//! a body checked at level 2 after one feature is clean for the level-0 check that proves it
//! a solid in the next. An entity whose geometry has no digest (a curve or surface holding
//! other surfaces or volumes, a blend's definition) is never clean. The memo is off with
//! [`Kernel::memoize_curve_caches`], which gives the check's full, uncached verify mode
//! ([`crate::topology::brep::validation::check_brep_full`]).
//!
//! The clean digests are a set of facts about content, not about a kernel: each names a
//! neighbourhood, under the salt of the kernel inputs it was tested with, that passed. So
//! kernels may share one set ([`crate::kernel::SharedMemos`]): a check on one kernel then
//! skips what a check on another found clean, as it skips what its own kernel found clean.
//! An application that runs features on one pool of kernels and checks their bodies on
//! another (each body on whichever kernel is free) shares it, or each check meets only the
//! digests its own kernel happened to see.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use crate::geom::content::{Content, ContentId, Digest};
use crate::topology::{Brep, EdgeId, FaceId, LoopId, VertexId};
use crate::Kernel;

/// The most clean digests a set keeps (16 bytes each); past it the set starts again.
const MOST_CLEAN: usize = 1 << 20;

/// The clean digests, shared by every kernel that holds the same [`CleanDigests`].
pub type CleanDigests = Arc<Mutex<HashSet<ContentId>>>;

/// The 3D loop-walk orientations, shared by every kernel that holds the same [`WalkMemo`].
pub type WalkMemo = Arc<Mutex<HashMap<ContentId, u8>>>;

/// The clean digests a kernel reads and keeps (its own, or a set it shares with other
/// kernels: [`CheckMemo::share_clean`]), and the digests of the body its check is running on.
#[derive(Default)]
pub struct CheckMemo {
    clean: CleanDigests,
    current: Option<Stars>,
    last_clean: [usize; 3],
    update_skips: usize,
    /// The orientations the 3D walk of a face loop found (upstream's `SmOrientType` codes), by
    /// the digest of what it reads ([`crate::topology::face::p3`]'s `loop_walk_key`).
    walks: WalkMemo,
}

impl std::fmt::Debug for CheckMemo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CheckMemo({} clean)", self.len())
    }
}

/// The set `clean` holds, locked; a panic elsewhere while it was held left only whole
/// digests in it (each insert is one), so the set is read on.
fn lock(clean: &CleanDigests) -> std::sync::MutexGuard<'_, HashSet<ContentId>> {
    clean.lock().unwrap_or_else(PoisonError::into_inner)
}

impl CheckMemo {
    /// The clean digests the memo keeps.
    #[must_use]
    pub fn len(&self) -> usize {
        lock(&self.clean).len()
    }

    /// The clean digests this memo reads and keeps, to hand to another kernel's memo
    /// ([`CheckMemo::share_clean`]).
    #[must_use]
    pub fn clean_digests(&self) -> CleanDigests {
        Arc::clone(&self.clean)
    }

    /// The 3D loop-walk orientations this memo reads and keeps, to hand to another kernel's memo
    /// ([`CheckMemo::share_walks`]).
    #[must_use]
    pub fn walk_memo(&self) -> WalkMemo {
        Arc::clone(&self.walks)
    }

    /// A memo reading and keeping the clean digests in `clean` and loop walks in `walks`, with
    /// no check running.
    #[must_use]
    pub fn sharing(clean: &CleanDigests, walks: &WalkMemo) -> Self {
        CheckMemo {
            clean: Arc::clone(clean),
            walks: Arc::clone(walks),
            ..CheckMemo::default()
        }
    }

    /// Reads and keeps the clean digests in `clean` from now on, a set other kernels may
    /// share. A digest is a fact about content under the kernel inputs in its salt, true on
    /// any kernel, so a hit from another kernel's check skips only tests that would pass.
    pub fn share_clean(&mut self, clean: &CleanDigests) {
        self.clean = Arc::clone(clean);
    }

    /// Reads and keeps the 3D loop-walk orientations in `walks` from now on, a map other kernels
    /// and beside workers may share.
    pub fn share_walks(&mut self, walks: &WalkMemo) {
        self.walks = Arc::clone(walks);
    }

    /// How many face, edge and vertex geometry keys the last check found clean at its start.
    #[must_use]
    pub fn last_clean(&self) -> [usize; 3] {
        self.last_clean
    }

    /// How many edge use pairs the tolerance updates after booleans skipped as found clean before
    /// ([`crate::topology::brep::validation::update_tolerances_after_boolean`]), all told.
    #[must_use]
    pub fn update_skips(&self) -> usize {
        self.update_skips
    }

    /// Whether it keeps none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        lock(&self.clean).is_empty()
    }
}

/// The digests of one body's faces, edges and vertices, and which of them were clean when
/// its check began.
#[derive(Default)]
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct Stars {
    /// The level of the check the digests are for (0 to 2): the level their keys are read at.
    level: u8,
    faces: HashMap<FaceId, FaceDigests>,
    edges: HashMap<EdgeId, ContentId>,
    vertices: HashMap<VertexId, ContentId>,
    loops: HashMap<LoopId, FaceId>,
    lacked_trims: HashSet<FaceId>,
    clean_faces: HashSet<FaceId>,
    clean_face_tolerances: HashSet<FaceId>,
    clean_edges: HashSet<EdgeId>,
    clean_vertices: HashSet<VertexId>,
    clean_pointer_faces: HashSet<FaceId>,
    clean_pointer_edges: HashSet<EdgeId>,
    dirty_faces: HashSet<FaceId>,
    dirty_face_tolerances: HashSet<FaceId>,
    dirty_edges: HashSet<EdgeId>,
    dirty_vertices: HashSet<VertexId>,
    dirty_pointer_faces: HashSet<FaceId>,
    dirty_pointer_edges: HashSet<EdgeId>,
    completed_pointer_faces: bool,
    completed_pointer_edges: bool,
    completed_tolerances: bool,
    completed_walk: bool,
}

impl Stars {
    /// The digests of `b`'s entities under `salt` (what else the tests read), for a check at
    /// `level`. `trims_present` tells whether the validator can use the geometry key alone.
    /// An entity whose neighbourhood has no digest, or that a broken link leaves unreadable,
    /// has none.
    pub(crate) fn of(
        b: &Brep,
        salt: ContentId,
        level: u8,
        trims_present: impl Fn(FaceId) -> bool,
    ) -> Self {
        let mut out = Self {
            level,
            ..Self::default()
        };
        let salt = body_salt(b, salt);
        let parts = Parts::of(b);
        for f in b.face_list().iter().copied() {
            let has_trims = trims_present(f);
            if !has_trims {
                out.lacked_trims.insert(f);
            }
            if let Some(mut d) = face_digest(b, f, salt, &parts) {
                if !has_trims {
                    d.geometry = lacking_trims_geometry(d.tolerances);
                }
                out.faces.insert(f, d);
            }
            if let Ok(face) = b.face(f) {
                for &l in &face.loops {
                    out.loops.insert(l, f);
                }
            }
        }
        for e in b.edge_list().iter().copied() {
            if let Some(d) = edge_digest(b, e, salt, &parts) {
                out.edges.insert(e, d);
            }
        }
        for v in b.vertex_list().iter().copied() {
            if let Some(d) = vertex_digest(b, v, salt, &parts) {
                out.vertices.insert(v, d);
            }
        }
        out
    }

    /// The digests of a subset of `b`'s entities under `salt`, for a local check at `level`
    /// ([`crate::topology::brep::validation::check_brep_local`]). Only hashes entities in
    /// `faces`, `edges`, and `vertices` (and their immediate neighbours via [`Parts::of_subset`]).
    pub(crate) fn of_subset(
        b: &Brep,
        salt: ContentId,
        level: u8,
        faces: &[FaceId],
        edges: &[EdgeId],
        vertices: &[VertexId],
        trims_present: impl Fn(FaceId) -> bool,
    ) -> Self {
        let mut out = Self {
            level,
            ..Self::default()
        };
        let salt = body_salt(b, salt);
        let parts = Parts::of_subset(b, faces, edges, vertices);
        for &f in faces {
            let has_trims = trims_present(f);
            if !has_trims {
                out.lacked_trims.insert(f);
            }
            if let Some(mut d) = face_digest(b, f, salt, &parts) {
                if !has_trims {
                    d.geometry = lacking_trims_geometry(d.tolerances);
                }
                out.faces.insert(f, d);
            }
            if let Ok(face) = b.face(f) {
                for &l in &face.loops {
                    out.loops.insert(l, f);
                }
            }
        }
        for &e in edges {
            if let Some(d) = edge_digest(b, e, salt, &parts) {
                out.edges.insert(e, d);
            }
        }
        for &v in vertices {
            if let Some(d) = vertex_digest(b, v, salt, &parts) {
                out.vertices.insert(v, d);
            }
        }
        out
    }

    /// Marks which entities `clean` names at this check's level.
    fn mark(&mut self, clean: &HashSet<ContentId>) {
        let level = self.level;
        for (&f, d) in &self.faces {
            if clean.contains(&at_level(d.tolerances, level)) {
                self.clean_face_tolerances.insert(f);
            }
            if clean.contains(&at_level(d.geometry, level)) {
                self.clean_faces.insert(f);
                self.clean_pointer_faces.insert(f);
            } else if clean.contains(&at_pointers(d.geometry, level)) {
                self.clean_pointer_faces.insert(f);
            }
        }
        for (&e, &d) in &self.edges {
            if clean.contains(&at_level(d, level)) {
                self.clean_edges.insert(e);
                self.clean_pointer_edges.insert(e);
            } else if clean.contains(&at_pointers(d, level)) {
                self.clean_pointer_edges.insert(e);
            }
        }
        self.clean_vertices = self
            .vertices
            .iter()
            .filter(|(_, &d)| clean.contains(&at_level(d, level)))
            .map(|(&v, _)| v)
            .collect();
    }

    /// The keys a pass of this check keeps: each digest at this check's level and at every
    /// lower one (see the module documentation).
    fn all(&self) -> impl Iterator<Item = ContentId> + '_ {
        self.faces
            .values()
            .flat_map(|d| [d.geometry, d.tolerances])
            .chain(self.edges.values().copied())
            .chain(self.vertices.values().copied())
            .flat_map(move |d| (0..=self.level).map(move |l| at_level(d, l)))
    }

    /// Per-entity clean keys from a check that found failures on other entities: only entities
    /// whose tests ran to completion without any report or failure are kept.
    fn partial_clean_into(&self, ref_state: &Stars, out: &mut Vec<ContentId>) {
        let levels = 0..=self.level;
        if ref_state.completed_walk && ref_state.completed_tolerances {
            for (&f, d) in &self.faces {
                let tol_clean = !ref_state.dirty_face_tolerances.contains(&f);
                let geo_clean = !ref_state.dirty_faces.contains(&f)
                    && (!ref_state.lacked_trims.contains(&f) || tol_clean);
                if geo_clean {
                    for l in levels.clone() {
                        out.push(at_level(d.geometry, l));
                    }
                }
                if tol_clean {
                    for l in levels.clone() {
                        out.push(at_level(d.tolerances, l));
                    }
                }
            }
            for (&e, &d) in &self.edges {
                if !ref_state.dirty_edges.contains(&e) {
                    for l in levels.clone() {
                        out.push(at_level(d, l));
                    }
                }
            }
            for (&v, &d) in &self.vertices {
                if !ref_state.dirty_vertices.contains(&v) {
                    for l in levels.clone() {
                        out.push(at_level(d, l));
                    }
                }
            }
        }
        if ref_state.completed_pointer_faces {
            for (&f, d) in &self.faces {
                if !ref_state.dirty_pointer_faces.contains(&f)
                    && !ref_state.lacked_trims.contains(&f)
                {
                    for l in levels.clone() {
                        out.push(at_pointers(d.geometry, l));
                    }
                }
            }
        }
        if ref_state.completed_pointer_edges {
            for (&e, &d) in &self.edges {
                if !ref_state.dirty_pointer_edges.contains(&e) {
                    for l in levels.clone() {
                        out.push(at_pointers(d, l));
                    }
                }
            }
        }
    }
}

/// What every digest of one check is taken under: the scope and the kernel's inputs
/// (tolerances, context scalars, fixes and the blend net tolerance); the level is in the key
/// ([`at_level`]). `None` when the memo is off.
pub(crate) fn salt(k: &Kernel, stitched: bool) -> Option<ContentId> {
    let kernel = crate::curve::curve::p5::CurveMemoKey::of_kernel(k)?;
    let mut d = Digest::new();
    d.tag(0x5A18);
    d.bool(stitched);
    // the kernel inputs are plain numbers and flags; their derived form writes every one
    kernel.write_debug(k, &mut d);
    d.f64(k.blend_net_tolerance.get());
    Some(d.finish())
}

/// The most loop orientations [`CheckMemo`] keeps from the 3D walk; past it the map starts
/// again. Sized above a single large imported body's loop count so the cache does not thrash
/// mid-body.
const MOST_WALKS: usize = 65_536;

/// Not upstream: the orientation code the 3D walk of a face loop keyed `key` found before, if
/// kept.
pub(crate) fn loop_walk(k: &Kernel, key: ContentId) -> Option<u8> {
    let walks = Arc::clone(&k.check_memo.borrow().walks);
    let guard = walks.lock().unwrap_or_else(PoisonError::into_inner);
    guard.get(&key).copied()
}

/// Not upstream: keeps the orientation code the 3D walk of a face loop keyed `key` found.
pub(crate) fn keep_loop_walk(k: &Kernel, key: ContentId, found: u8) {
    let walks = Arc::clone(&k.check_memo.borrow().walks);
    let mut guard = walks.lock().unwrap_or_else(PoisonError::into_inner);
    if guard.len() >= MOST_WALKS {
        guard.clear();
    }
    guard.insert(key, found);
}

/// The geometry key of a face lacking trims: its tolerance key `tolerances` (the full key, see
/// the module documentation) under a tag of its own, so that keeping the tolerance key (the
/// tolerance pass found the face clean) does not keep the geometry key (the walk may not have).
fn lacking_trims_geometry(tolerances: ContentId) -> ContentId {
    let mut d = Digest::new();
    d.tag(0x1AC7);
    d.hashed(&tolerances);
    d.finish()
}

/// The clean-set key of neighbourhood digest `d` for a check at `level`.
fn at_level(d: ContentId, level: u8) -> ContentId {
    let mut out = Digest::new();
    out.tag(0x1E7E);
    out.hashed(&d);
    out.hashed(&level);
    out.finish()
}

/// The clean-set key of neighbourhood digest `d` for pointer-pass checks (`check_face` /
/// `edge_geometry`) alone, distinct from [`at_level`] so a pointer-only pass never skips
/// `AssertValid` tests.
fn at_pointers(d: ContentId, level: u8) -> ContentId {
    let mut out = Digest::new();
    out.tag(0x701A);
    out.hashed(&d);
    out.hashed(&level);
    out.finish()
}

/// `salt` with what the tests read of the body as a whole: its tolerance (the floor of
/// the vertex gap tests and the limit of the tolerance a check may grow) and whether it is
/// only validated (which decides whether a trim the check builds may raise its edge's
/// tolerance, `edgeuse::p1::set_uv_trim_curve`).
///
/// Whether editing is enabled is not in it: no test reads it. Where a check meets it, it
/// picks a cache's path (a face's trim tree implanted or made standalone, a modified face's
/// trim cache kept or made again), which answers as the other does. So a body checked clean
/// with editing on is clean with it off, and the other way round: a removal checks its
/// result with editing on and the blend after it checks the same body with editing off.
fn body_salt(b: &Brep, salt: ContentId) -> ContentId {
    let mut d = Digest::new();
    d.tag(0xB0D7);
    d.hashed(&salt);
    d.f64(b.tolerance());
    d.bool(b.validate_only());
    d.finish()
}

/// Starts the check of a body whose digests are `stars`: which of them are clean is read
/// from the kernel's memo, for [`face_clean`], [`edge_clean`] and [`vertex_clean`].
pub(crate) fn begin(k: &Kernel, mut stars: Stars) {
    let mut memo = k.check_memo.borrow_mut();
    stars.mark(&lock(&memo.clean));
    memo.last_clean = [
        stars.clean_faces.len(),
        stars.clean_edges.len(),
        stars.clean_vertices.len(),
    ];
    memo.current = Some(stars);
}

/// Starts a read-only local check scope (`check_brep_local`): reads `clean` to skip entities
/// already proved clean by a prior full `check_brep`, without altering `last_clean` or
/// inserting into `clean` on exit (since `check_brep_local` does not run `ValidatePointers`).
/// Returns `true` if installed (`false` if a check scope is already active).
pub(crate) fn begin_local_readonly(k: &Kernel, mut stars: Stars) -> bool {
    let mut memo = k.check_memo.borrow_mut();
    if memo.current.is_some() {
        return false;
    }
    stars.mark(&lock(&memo.clean));
    memo.current = Some(stars);
    true
}

/// Ends a read-only local check scope begun by [`begin_local_readonly`].
pub(crate) fn end_local_readonly(k: &Kernel) {
    k.check_memo.borrow_mut().current = None;
}

/// Ends the check begun by [`begin`]. When the body was found valid with no report at all
/// (`passed`), its digests as the check began on it and those of `after` (its digests as the
/// check left it, `None` when the check wrote nothing to it, so they are the same) are kept as
/// clean: each describes everything the skipped tests read, and the check passed
/// both. The first is the one the next operation's body usually shares: the gaps its kept
/// entities cached are the ones the operation cached, not the ones a check filled in.
pub(crate) fn end(k: &Kernel, passed: bool, allow_partial: bool, after: Option<&Stars>) {
    let mut memo = k.check_memo.borrow_mut();
    let before = memo.current.take();
    if passed {
        let mut ids: Vec<ContentId> = after.into_iter().flat_map(Stars::all).collect();
        if let Some(before) = &before {
            ids.extend(before.all());
        }
        let mut clean = lock(&memo.clean);
        if clean.len() + ids.len() > MOST_CLEAN {
            clean.clear();
        }
        clean.extend(ids);
    } else if allow_partial {
        if let Some(before) = &before {
            let mut ids = Vec::new();
            before.partial_clean_into(before, &mut ids);
            if let Some(after) = after {
                after.partial_clean_into(before, &mut ids);
            }
            if !ids.is_empty() {
                let mut clean = lock(&memo.clean);
                if clean.len() + ids.len() > MOST_CLEAN {
                    clean.clear();
                }
                clean.extend(ids);
            }
        }
    }
}

/// Whether face `f` passed `ValidatePointers::check_face` (or a full check) on a body before.
pub(crate) fn pointers_face_clean(k: &Kernel, f: FaceId) -> bool {
    k.check_memo
        .borrow()
        .current
        .as_ref()
        .is_some_and(|s| s.clean_pointer_faces.contains(&f))
}

/// Whether edge `e` passed `ValidatePointers::edge_geometry` (or a full check) on a body before.
pub(crate) fn pointers_edge_clean(k: &Kernel, e: EdgeId) -> bool {
    k.check_memo
        .borrow()
        .current
        .as_ref()
        .is_some_and(|s| s.clean_pointer_edges.contains(&e))
}

pub(crate) fn mark_pointer_face_dirty(k: &Kernel, f: FaceId) {
    if let Some(s) = k.check_memo.borrow_mut().current.as_mut() {
        s.dirty_pointer_faces.insert(f);
        s.dirty_faces.insert(f);
    }
}

pub(crate) fn mark_pointer_edge_dirty(k: &Kernel, e: EdgeId) {
    if let Some(s) = k.check_memo.borrow_mut().current.as_mut() {
        s.dirty_pointer_edges.insert(e);
        s.dirty_edges.insert(e);
    }
}

pub(crate) fn mark_pointer_faces_completed(k: &Kernel) {
    if let Some(s) = k.check_memo.borrow_mut().current.as_mut() {
        s.completed_pointer_faces = true;
    }
}

pub(crate) fn mark_pointer_edges_completed(k: &Kernel) {
    if let Some(s) = k.check_memo.borrow_mut().current.as_mut() {
        s.completed_pointer_edges = true;
    }
}

pub(crate) fn mark_face_geometry_dirty(k: &Kernel, f: FaceId) {
    if let Some(s) = k.check_memo.borrow_mut().current.as_mut() {
        s.dirty_faces.insert(f);
    }
}

pub(crate) fn mark_face_tolerances_dirty(k: &Kernel, f: FaceId) {
    if let Some(s) = k.check_memo.borrow_mut().current.as_mut() {
        s.dirty_face_tolerances.insert(f);
    }
}

pub(crate) fn mark_edge_dirty(k: &Kernel, e: EdgeId) {
    if let Some(s) = k.check_memo.borrow_mut().current.as_mut() {
        s.dirty_edges.insert(e);
    }
}

pub(crate) fn mark_vertex_dirty(k: &Kernel, v: VertexId) {
    if let Some(s) = k.check_memo.borrow_mut().current.as_mut() {
        s.dirty_vertices.insert(v);
    }
}

pub(crate) fn mark_tolerances_completed(k: &Kernel) {
    if let Some(s) = k.check_memo.borrow_mut().current.as_mut() {
        s.completed_tolerances = true;
    }
}

pub(crate) fn mark_walk_completed(k: &Kernel) {
    if let Some(s) = k.check_memo.borrow_mut().current.as_mut() {
        s.completed_walk = true;
    }
}

/// Whether the tests using face `f`'s geometry key passed on a body before.
pub(crate) fn face_clean(k: &Kernel, f: FaceId) -> bool {
    k.check_memo
        .borrow()
        .current
        .as_ref()
        .is_some_and(|s| s.clean_faces.contains(&f))
}

/// Whether a previous clean body check recorded this face's gap-sensitive key.
pub(crate) fn face_tolerances_clean(k: &Kernel, f: FaceId) -> bool {
    k.check_memo
        .borrow()
        .current
        .as_ref()
        .is_some_and(|s| s.clean_face_tolerances.contains(&f))
}

/// Not upstream: which of `faces` the tolerance pass of a check of `b` at `level` would skip
/// ([`face_tolerances_clean`]). Reads those faces' digests before the check so callers can
/// omit gap precomputation on a hit. `stitched` selects the stitch check scope.
pub(crate) fn clean_faces_before_check(
    k: &Kernel,
    b: &Brep,
    faces: &[FaceId],
    level: u8,
    stitched: bool,
) -> HashSet<FaceId> {
    let Some(salt) = salt(k, stitched) else {
        return HashSet::new();
    };
    let salt = body_salt(b, salt);
    let parts = Parts::default();
    let memo = k.check_memo.borrow();
    let clean = lock(&memo.clean);
    faces
        .iter()
        .copied()
        .filter(|&f| {
            face_digest(b, f, salt, &parts)
                .is_some_and(|d| clean.contains(&at_level(d.tolerances, level)))
        })
        .collect()
}

/// Whether loop `l`'s geometric tests passed on a body before: its face's did.
pub(crate) fn loop_clean(k: &Kernel, l: LoopId) -> bool {
    let memo = k.check_memo.borrow();
    memo.current
        .as_ref()
        .and_then(|s| s.loops.get(&l).map(|f| s.clean_faces.contains(f)))
        .unwrap_or(false)
}

/// Whether edge `e`'s geometric tests passed on a body before.
pub(crate) fn edge_clean(k: &Kernel, e: EdgeId) -> bool {
    k.check_memo
        .borrow()
        .current
        .as_ref()
        .is_some_and(|s| s.clean_edges.contains(&e))
}

/// Whether vertex `v`'s geometric tests passed on a body before.
pub(crate) fn vertex_clean(k: &Kernel, v: VertexId) -> bool {
    k.check_memo
        .borrow()
        .current
        .as_ref()
        .is_some_and(|s| s.clean_vertices.contains(&v))
}

struct FaceDigests {
    geometry: ContentId,
    tolerances: ContentId,
}

/// The geometry digest of face `f`'s neighbourhood: its surface, tolerance and parameter
/// domain, and for each loop and edge use, the use's sense and trim, its edge's curve, interval
/// and tolerance, and the vertex it starts at. The tolerance key also names the
/// vertex-to-face gap slots read by the tolerance pass and by seam classification,
/// which enables large-gap processing.
fn face_digest(b: &Brep, f: FaceId, salt: ContentId, parts: &Parts) -> Option<FaceDigests> {
    use crate::topology::edgeuse::p1 as eu1;
    let mut d = Digest::new();
    d.tag(0xF);
    d.hashed(&salt);
    let mut gaps = Digest::new();
    gaps.tag(0xF6);
    let mut vertex = |vu, d: &mut Digest| {
        let v = crate::topology::vertexuse::vertex(b, vu).ok()??;
        let part = parts.vertex_digests(b, v)?;
        d.hashed(&part.geometry);
        gaps.hashed(&part.with_face_gaps);
        Some(())
    };
    // the surface, tolerance, domain and rectangular-trim flag ([`surface_id`])
    parts.surface(b, f, &mut d)?;
    let fu = crate::topology::face::p2::upward_faceuse(b, f).ok()??;
    let loopuses = eu1::faceuse_loopuses(b, fu, false, None).ok()?;
    d.usize(loopuses.len());
    for lu in loopuses {
        d.hashed(&b.loopuse(lu).ok()?.orientation);
        let edgeuses = eu1::loopuse_edgeuses(b, lu).ok()?;
        d.usize(edgeuses.len());
        if edgeuses.is_empty() {
            // a vertex loop
            for vu in crate::topology::loopuse::vertexuses(b, lu, None).ok()? {
                vertex(vu?, &mut d)?;
            }
        }
        for eu in edgeuses {
            d.hashed(&eu1::orientation(b, eu).ok()?);
            parts.trim(b, eu, &mut d)?;
            let e = eu1::edge(b, eu).ok()??;
            parts.edge(b, e, &mut d)?;
            let vu = eu1::vertexuse(b, eu).ok()??;
            vertex(vu, &mut d)?;
        }
    }
    let geometry = d.finish();
    gaps.hashed(&geometry);
    Some(FaceDigests {
        geometry,
        tolerances: gaps.finish(),
    })
}

/// The digest of edge `e`'s neighbourhood, as far as its tests read: its curve, interval,
/// tolerance and vertices, and use by use round it, the use's sense, loop membership, radial
/// and mate, trim, and its face use's sense and face's surface (with the face's tolerance and
/// domain). Not the rest of the faces' boundaries, which no edge test reads (the curve, trim,
/// gap, binormal and radial tests read each face at the edge, through the use's own trim), so
/// a hole cut into a face leaves the face's other edges clean.
fn edge_digest(b: &Brep, e: EdgeId, salt: ContentId, parts: &Parts) -> Option<ContentId> {
    use crate::topology::edgeuse::p1 as eu1;
    let mut d = Digest::new();
    d.tag(0xE);
    d.hashed(&salt);
    parts.edge(b, e, &mut d)?;
    let edge = b.edge(e).ok()?;
    for v in edge.vertices {
        parts.vertex(b, v, &mut d)?;
    }
    d.bool(edge.vertices[0] == edge.vertices[1]);
    let uses = &edge.edgeuses;
    d.usize(uses.len());
    let place =
        |x: Option<crate::topology::EdgeuseId>| x.and_then(|x| uses.iter().position(|&u| u == x));
    for &eu in uses {
        d.hashed(&eu1::orientation(b, eu).ok()?);
        d.bool(eu1::is_loop_edgeuse(b, eu).ok()?);
        d.hashed(&place(eu1::radial(b, eu).ok()?));
        d.hashed(&place(eu1::mate(b, eu).ok()?));
        parts.trim(b, eu, &mut d)?;
        // the binormal's face normal takes the face use's sense
        match eu1::faceuse(b, eu).ok()? {
            Some(fu) => d.hashed(&b.faceuse(fu).ok()?.orientation),
            None => d.bool(false),
        }
        match eu1::face(b, eu).ok()? {
            Some(f) => {
                d.bool(true);
                parts.surface(b, f, &mut d)?;
            }
            None => d.bool(false),
        }
    }
    Some(d.finish())
}

/// The digest of vertex `v`'s neighbourhood, as far as its tests read: its point and
/// tolerance (with its uses' UV points and cached gaps) and, use by use, the kind of the
/// use's owner, which of the vertex's faces it is on and that face's surface, and the edge
/// uses the gap and sector tests read at the vertex: the use's own edge use, its clockwise
/// neighbour (the one ending at the vertex), their mates and the mates' clockwise
/// neighbours, each with its sense, trim and edge geometry. Not the rest of the faces' or
/// edges' boundaries, which no vertex test reads, so an edit elsewhere on a face leaves its
/// other vertices clean.
fn vertex_digest(b: &Brep, v: VertexId, salt: ContentId, parts: &Parts) -> Option<ContentId> {
    use crate::topology::edgeuse::p1 as eu1;
    use crate::topology::{vertexuse as tvu, VertexuseOwner};
    let mut d = Digest::new();
    d.tag(0x77);
    d.hashed(&salt);
    parts.vertex(b, v, &mut d)?;
    let mut ring = Ring::default();
    let uses = &b.vertex(v).ok()?.vertexuses;
    d.usize(uses.len());
    for &vu in uses {
        let owner = b.vertexuse(vu).ok()?.owner;
        d.tag(match owner {
            VertexuseOwner::Edgeuse(_) => 1,
            VertexuseOwner::Loopuse(_) => 2,
            VertexuseOwner::Shell(_) => 3,
            VertexuseOwner::Unknown => 4,
        });
        match tvu::faceuse(b, vu).ok()? {
            Some(fu) => ring.face(b, parts, b.faceuse(fu).ok()?.face?, &mut d)?,
            None => d.bool(false),
        }
        let eu = tvu::edgeuse(b, vu).ok()?;
        let cw = match eu {
            Some(eu) => b.edgeuse(eu).ok()?.cw,
            None => None,
        };
        let mate = |x: Option<crate::topology::EdgeuseId>| match x {
            Some(x) => eu1::mate(b, x).ok(),
            None => Some(None),
        };
        let cw_of = |x: Option<crate::topology::EdgeuseId>| match x {
            Some(x) => b.edgeuse(x).ok().map(|r| r.cw),
            None => Some(None),
        };
        let eu_mate = mate(eu)?;
        let cw_mate = mate(cw)?;
        for x in [eu, cw, eu_mate, cw_mate, cw_of(eu_mate)?, cw_of(cw_mate)?] {
            ring.edgeuse(b, parts, x, &mut d)?;
        }
    }
    Some(d.finish())
}

/// The faces and edge uses a vertex digest has met, numbered in the order it met them:
/// the digest writes each one's number, so it says which uses share a face or are the same
/// edge use, and writes each one's content the first time.
#[derive(Default)]
struct Ring {
    faces: Vec<FaceId>,
    edgeuses: Vec<crate::topology::EdgeuseId>,
}

impl Ring {
    /// Writes face `f`'s number and, the first time, its surface digest.
    fn face(&mut self, b: &Brep, parts: &Parts, f: FaceId, d: &mut Digest) -> Option<()> {
        if let Some(i) = self.faces.iter().position(|&x| x == f) {
            d.usize(i);
            return Some(());
        }
        d.usize(self.faces.len());
        self.faces.push(f);
        parts.surface(b, f, d)
    }

    /// Writes edge use `x`'s number and, the first time, its sense, loop membership, trim,
    /// edge geometry and face; `false` for none.
    fn edgeuse(
        &mut self,
        b: &Brep,
        parts: &Parts,
        x: Option<crate::topology::EdgeuseId>,
        d: &mut Digest,
    ) -> Option<()> {
        use crate::topology::edgeuse::p1 as eu1;
        let Some(x) = x else {
            d.bool(false);
            return Some(());
        };
        d.bool(true);
        if let Some(i) = self.edgeuses.iter().position(|&y| y == x) {
            d.usize(i);
            return Some(());
        }
        d.usize(self.edgeuses.len());
        self.edgeuses.push(x);
        d.hashed(&eu1::orientation(b, x).ok()?);
        d.bool(eu1::is_loop_edgeuse(b, x).ok()?);
        parts.trim(b, x, d)?;
        match eu1::edge(b, x).ok()? {
            Some(e) => parts.edge(b, e, d)?,
            None => d.bool(false),
        }
        match eu1::face(b, x).ok()? {
            Some(f) => self.face(b, parts, f, d)?,
            None => d.bool(false),
        }
        Some(())
    }
}

/// The digests of each edge's geometry ([`edge_geometry`]) and each vertex's data
/// ([`vertex_digests`]), taken once per [`Stars::of`]: a face, an edge and a vertex digest
/// each write an edge's or a vertex's digest where they wrote its content. `None` for one
/// whose content has none.
#[derive(Default)]
struct Parts {
    edges: HashMap<EdgeId, Option<ContentId>>,
    vertices: HashMap<VertexId, Option<VertexDigests>>,
    surfaces: HashMap<FaceId, Option<ContentId>>,
    trims: HashMap<crate::topology::EdgeuseId, Option<ContentId>>,
}

impl Parts {
    fn of(b: &Brep) -> Self {
        let edges = b
            .edge_list()
            .iter()
            .map(|&e| (e, edge_geometry_id(b, e)))
            .collect();
        let vertices = b
            .vertex_list()
            .iter()
            .map(|&v| (v, vertex_digests(b, v)))
            .collect();
        let surfaces = b
            .face_list()
            .iter()
            .map(|&f| (f, surface_id(b, f)))
            .collect();
        let trims = b
            .edge_list()
            .iter()
            .filter_map(|&e| b.edge(e).ok())
            .flat_map(|edge| edge.edgeuses.iter().copied())
            .map(|eu| (eu, trim_id(b, eu)))
            .collect();
        Self {
            edges,
            vertices,
            surfaces,
            trims,
        }
    }

    fn of_subset(
        b: &Brep,
        face_list: &[FaceId],
        edge_list: &[EdgeId],
        vertex_list: &[VertexId],
    ) -> Self {
        let edges = edge_list
            .iter()
            .map(|&e| (e, edge_geometry_id(b, e)))
            .collect();
        let vertices = vertex_list
            .iter()
            .map(|&v| (v, vertex_digests(b, v)))
            .collect();
        let surfaces = face_list.iter().map(|&f| (f, surface_id(b, f))).collect();
        let trims = edge_list
            .iter()
            .filter_map(|&e| b.edge(e).ok())
            .flat_map(|edge| edge.edgeuses.iter().copied())
            .map(|eu| (eu, trim_id(b, eu)))
            .collect();
        Self {
            edges,
            vertices,
            surfaces,
            trims,
        }
    }
    fn trim(&self, b: &Brep, eu: crate::topology::EdgeuseId, d: &mut Digest) -> Option<()> {
        let id = match self.trims.get(&eu) {
            Some(id) => (*id)?,
            None => trim_id(b, eu)?,
        };
        d.hashed(&id);
        Some(())
    }

    /// Writes face `f`'s surface digest; `None` when it has none.
    fn surface(&self, b: &Brep, f: FaceId, d: &mut Digest) -> Option<()> {
        let id = match self.surfaces.get(&f) {
            Some(id) => (*id)?,
            None => surface_id(b, f)?,
        };
        d.hashed(&id);
        Some(())
    }

    /// Writes edge `e`'s geometry digest; `None` when it has none.
    fn edge(&self, b: &Brep, e: EdgeId, d: &mut Digest) -> Option<()> {
        let id = match self.edges.get(&e) {
            Some(id) => (*id)?,
            None => edge_geometry_id(b, e)?,
        };
        d.hashed(&id);
        Some(())
    }

    /// Writes the vertex digest for checks that use cached face gaps.
    fn vertex(&self, b: &Brep, v: VertexId, d: &mut Digest) -> Option<()> {
        let part = self.vertex_digests(b, v)?;
        d.hashed(&part.with_face_gaps);
        Some(())
    }

    fn vertex_digests(&self, b: &Brep, v: VertexId) -> Option<VertexDigests> {
        match self.vertices.get(&v) {
            Some(part) => *part,
            None => vertex_digests(b, v),
        }
    }
}

pub(crate) fn edge_geometry_id(b: &Brep, e: EdgeId) -> Option<ContentId> {
    let mut d = Digest::new();
    d.tag(0xE6);
    edge_geometry(b, e, &mut d)?;
    Some(d.finish())
}

/// Edge use `eu`'s UV trim and whether it holds the trim itself (or reads its mate's).
fn trim_id(b: &Brep, eu: crate::topology::EdgeuseId) -> Option<ContentId> {
    let mut d = Digest::new();
    d.tag(0x7A);
    let (trim, holder) = crate::topology::edgeuse::p1::uv_trim_curve(b, eu).ok()?;
    trim.content(&mut d)?;
    d.bool(holder == Some(eu));
    Some(d.finish())
}

/// Face `f`'s surface, tolerance, parameter domain and whether its domain is its trim.
pub(crate) fn surface_id(b: &Brep, f: FaceId) -> Option<ContentId> {
    let mut d = Digest::new();
    d.tag(0x5F);
    let face = b.face(f).ok()?;
    face.surface.as_ref()?.content(&mut d)?;
    d.f64(crate::topology::face::p2::tolerance(b, f).ok()?);
    face.uv_domain.content(&mut d)?;
    d.hashed(&face.rectangular_trim);
    Some(d.finish())
}

/// Writes edge `e`'s curve, interval and tolerance, and the gaps cached on its uses.
fn edge_geometry(b: &Brep, e: EdgeId, d: &mut Digest) -> Option<()> {
    let edge = b.edge(e).ok()?;
    edge.curve.as_ref()?.content(d)?;
    edge.interval.content(d)?;
    d.f64(crate::topology::edge::tolerance(b, e).ok()?);
    // the gaps cached on the edge's uses: the check reads them where they are set instead
    // of measuring again, so the same curve with other cached gaps may get another answer
    d.usize(edge.edgeuses.len());
    for &eu in &edge.edgeuses {
        let u = b.edgeuse(eu).ok()?;
        let f = u.max_edge_face_gap;
        d.f64(f.gap_3d);
        d.hashed(&f.edgeuse.map(|x| x == eu));
        d.f64(f.edge_t);
        d.f64(f.face_uv.x);
        d.f64(f.face_uv.y);
        let g = u.edge_ccw_edge_gap;
        d.f64(g.gap_3d);
        d.hashed(&g.edgeuse0.map(|x| x == eu));
        d.bool(g.edgeuse1.is_some());
        d.f64(g.edge_t0);
        d.f64(g.edge_t1);
    }
    Some(())
}

#[derive(Clone, Copy)]
struct VertexDigests {
    geometry: ContentId,
    with_face_gaps: ContentId,
}

/// Digests the vertex's point and tolerance and its uses' UV points and edge gaps.
/// The second digest includes the cached vertex-to-face gaps.
fn vertex_digests(b: &Brep, v: VertexId) -> Option<VertexDigests> {
    let mut d = Digest::new();
    d.tag(0x76);
    let mut gaps = Digest::new();
    gaps.tag(0x76F);
    let vertex = b.vertex(v).ok()?;
    vertex.point.content(&mut d)?;
    d.f64(vertex.tolerance);
    // Checks that read a cached gap can give different answers for the same point.
    d.usize(vertex.vertexuses.len());
    gaps.usize(vertex.vertexuses.len());
    for &vu in &vertex.vertexuses {
        let u = b.vertexuse(vu).ok()?;
        d.f64(u.uv_point.x);
        d.f64(u.uv_point.y);
        let e = u.vertex_edge_gap;
        d.f64(e.gap_3d);
        d.hashed(&e.vertexuse.map(|x| x == vu));
        d.f64(e.edge_t);
        let f = u.vertex_face_gap;
        gaps.f64(f.gap_3d);
        gaps.hashed(&f.vertexuse.map(|x| x == vu));
        gaps.f64(f.face_uv.x);
        gaps.f64(f.face_uv.y);
    }
    let geometry = d.finish();
    gaps.hashed(&geometry);
    Some(VertexDigests {
        geometry,
        with_face_gaps: gaps.finish(),
    })
}

// ---- the tolerance update a boolean's result gets ---------------------------------------------

/// What every pair digest of one tolerance update ([`update_pair_digest`]) is taken under: the
/// kernel's inputs, the update's level and the body's own scalars. `None` when the memo is off
/// ([`Kernel::memoize_curve_caches`]).
pub(crate) fn update_salt(k: &Kernel, b: &Brep, level: u8) -> Option<ContentId> {
    let check = salt(k, false)?;
    let mut d = Digest::new();
    d.tag(0x0BD7);
    d.hashed(&check);
    // (the update's own level: its pair digests are level by level, as before)
    d.hashed(&level);
    Some(body_salt(b, d.finish()))
}

/// The digest of everything the tolerance update reads for edge use `eu` and its mate on face
/// `f` as it comes to them ([`crate::topology::brep::validation::update_tolerances_after_boolean`]):
/// the face's surface, tolerance and domain; the two uses' sense, the trim they share and their
/// edge's curve, interval and tolerance, with the edge/face gaps they cached; the ends' vertices
/// (point and tolerance) with the UV point and gaps cached on the two end uses themselves; and the
/// clockwise neighbours of both uses (sense, trim, edge geometry), which the ends' UV points are
/// solved from. The update measures the pair's vertex/edge, vertex/face and edge/face gaps from
/// exactly those (a cached gap read as it is) and compares them with the vertices' and the edge's
/// tolerances. Taken when the update comes to the pair, after what came before it grew, so it
/// names the tolerances the pair's tests see.
#[allow(dead_code)]
pub(crate) fn update_pair_digest(
    b: &Brep,
    f: FaceId,
    eu: crate::topology::EdgeuseId,
    mate: crate::topology::EdgeuseId,
    salt: ContentId,
) -> Option<ContentId> {
    let s_id = surface_id(b, f)?;
    update_pair_digest_with_surface(b, s_id, eu, mate, salt)
}

/// [`update_pair_digest`] using a precomputed [`surface_id`] for the face `f`.
pub(crate) fn update_pair_digest_with_surface(
    b: &Brep,
    surface_digest: ContentId,
    eu: crate::topology::EdgeuseId,
    mate: crate::topology::EdgeuseId,
    salt: ContentId,
) -> Option<ContentId> {
    use crate::topology::edgeuse::p1 as eu1;
    let mut d = Digest::new();
    d.tag(0x0BA1);
    d.hashed(&salt);
    d.hashed(&surface_digest);
    let use_geometry = |x: crate::topology::EdgeuseId, d: &mut Digest| -> Option<()> {
        d.hashed(&eu1::orientation(b, x).ok()?);
        d.bool(eu1::is_loop_edgeuse(b, x).ok()?);
        let (trim, holder) = eu1::uv_trim_curve(b, x).ok()?;
        trim.content(d)?;
        d.bool(holder == Some(x));
        let e = eu1::edge(b, x).ok()??;
        let edge = b.edge(e).ok()?;
        edge.curve.as_ref()?.content(d)?;
        edge.interval.content(d)?;
        d.f64(crate::topology::edge::tolerance(b, e).ok()?);
        Some(())
    };
    for x in [eu, mate] {
        use_geometry(x, &mut d)?;
        let g = b.edgeuse(x).ok()?.max_edge_face_gap;
        d.f64(g.gap_3d);
        d.hashed(&g.edgeuse.map(|y| y == x));
        d.f64(g.edge_t);
        d.f64(g.face_uv.x);
        d.f64(g.face_uv.y);
        let vu = eu1::vertexuse(b, x).ok()??;
        use_vertex(b, vu, &mut d)?;
        match b.edgeuse(x).ok()?.cw {
            Some(cw) => use_geometry(cw, &mut d)?,
            None => d.bool(false),
        }
    }
    Some(d.finish())
}

/// Writes vertex use `vu`'s vertex (point and tolerance) and the use's UV point and cached
/// vertex/edge and vertex/face gaps: what the update reads of the end of an edge use.
fn use_vertex(b: &Brep, vu: crate::topology::VertexuseId, d: &mut Digest) -> Option<()> {
    let v = crate::topology::vertexuse::vertex(b, vu).ok()??;
    let vertex = b.vertex(v).ok()?;
    vertex.point.content(d)?;
    d.f64(vertex.tolerance);
    let u = b.vertexuse(vu).ok()?;
    d.f64(u.uv_point.x);
    d.f64(u.uv_point.y);
    let e = u.vertex_edge_gap;
    d.f64(e.gap_3d);
    d.hashed(&e.vertexuse.map(|x| x == vu));
    d.f64(e.edge_t);
    let g = u.vertex_face_gap;
    d.f64(g.gap_3d);
    d.hashed(&g.vertexuse.map(|x| x == vu));
    d.f64(g.face_uv.x);
    d.f64(g.face_uv.y);
    Some(())
}

/// Whether a tolerance update found the edge use pair with digest `d` ([`update_pair_digest`]) with no
/// gap over its tolerance before, without incrementing `update_skips`.
pub(crate) fn is_update_clean(k: &Kernel, d: ContentId) -> bool {
    let memo = k.check_memo.borrow();
    let clean = lock(&memo.clean).contains(&d);
    clean
}

/// Whether a tolerance update found the edge use pair with digest `d` ([`update_pair_digest`]) with no
/// gap over its tolerance before: the update then grows nothing there and reports nothing.
pub(crate) fn update_clean(k: &Kernel, d: ContentId) -> bool {
    let mut memo = k.check_memo.borrow_mut();
    let clean = lock(&memo.clean).contains(&d);
    if clean {
        memo.update_skips = memo.update_skips.saturating_add(1);
    }
    clean
}

/// Keeps `d` as an edge use pair a tolerance update found with no gap over its tolerance.
pub(crate) fn keep_update_clean(k: &Kernel, d: ContentId) {
    let memo = k.check_memo.borrow();
    let mut clean = lock(&memo.clean);
    if clean.len() >= MOST_CLEAN {
        clean.clear();
    }
    clean.insert(d);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Point3;
    use crate::primitive::api_primitives::create_box;

    /// A face that lacked its trims, which the tolerance pass found clean but the walk did not
    /// (a loop test failed on it), keeps only its tolerance key from a check that failed
    /// elsewhere (F19): the next check skips the face's tolerance tests and still runs its
    /// geometric ones. A face clean in both is clean in both.
    #[test]
    fn a_lacking_face_the_walk_found_dirty_keeps_its_tolerance_key_alone() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::ZERO, 10.0, 20.0, 30.0).unwrap();
        let salt = salt(&k, false).unwrap();
        let (f, g) = (b.face_list()[0], b.face_list()[1]);
        let has_trims = |x: FaceId| x != f && x != g;
        let mut first = Stars::of(&b, salt, 2, has_trims);
        assert!(first.faces.contains_key(&f) && first.faces.contains_key(&g));
        first.completed_walk = true;
        first.completed_tolerances = true;
        first.dirty_faces.insert(f);
        let mut kept = Vec::new();
        first.partial_clean_into(&first, &mut kept);
        let clean: HashSet<ContentId> = kept.into_iter().collect();
        let mut next = Stars::of(&b, salt, 2, has_trims);
        next.mark(&clean);
        assert!(next.clean_face_tolerances.contains(&f));
        assert!(!next.clean_faces.contains(&f));
        assert!(next.clean_face_tolerances.contains(&g) && next.clean_faces.contains(&g));
    }
}
