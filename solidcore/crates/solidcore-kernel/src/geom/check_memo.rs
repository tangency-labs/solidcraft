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
//! clear a gap before the tolerance pass reads it.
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
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId, LoopId, VertexId};
use crate::Kernel;

/// The most clean digests a set keeps (16 bytes each); past it the set starts again.
const MOST_CLEAN: usize = 1 << 20;

/// The clean digests, shared by every kernel that holds the same [`CleanDigests`].
pub type CleanDigests = Arc<Mutex<HashSet<ContentId>>>;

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
    walks: HashMap<ContentId, u8>,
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

    /// A memo reading and keeping the clean digests in `clean`, with no check running.
    #[must_use]
    pub fn sharing(clean: &CleanDigests) -> Self {
        CheckMemo {
            clean: Arc::clone(clean),
            ..CheckMemo::default()
        }
    }

    /// Reads and keeps the clean digests in `clean` from now on, a set other kernels may
    /// share. A digest is a fact about content under the kernel inputs in its salt, true on
    /// any kernel, so a hit from another kernel's check skips only tests that would pass.
    pub fn share_clean(&mut self, clean: &CleanDigests) {
        self.clean = Arc::clone(clean);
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
pub(crate) struct Stars {
    /// The level of the check the digests are for (0 to 2): the level their keys are read at.
    level: u8,
    faces: Vec<(FaceId, FaceDigests)>,
    edges: Vec<(EdgeId, ContentId)>,
    vertices: Vec<(VertexId, ContentId)>,
    loops: Vec<Option<FaceId>>,
    loops_overflow: HashMap<LoopId, FaceId>,
    clean_faces: Vec<bool>,
    clean_faces_overflow: HashSet<FaceId>,
    clean_faces_count: usize,
    clean_face_tolerances: Vec<bool>,
    clean_face_tolerances_overflow: HashSet<FaceId>,
    clean_edges: Vec<bool>,
    clean_edges_overflow: HashSet<EdgeId>,
    clean_edges_count: usize,
    /// The edges whose radial order this check found, or knew, to need nothing past their own
    /// digests ([`radial_order_apart`]).
    radial_apart: HashSet<EdgeId>,
    /// The edges with a use that has no UV trim. A check builds the trim on its own copy, so
    /// what it measures with it is not in the edge's digest.
    untrimmed: HashSet<EdgeId>,
    /// A test of this check passed by the size of the whole body ([`note_passed_by_body_size`]).
    by_body_size: bool,
    clean_vertices: Vec<bool>,
    clean_vertices_overflow: HashSet<VertexId>,
    clean_vertices_count: usize,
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
        let face_slots = b
            .faces()
            .ids()
            .next_back()
            .map_or(0, |id| id.index() as usize + 1);
        let edge_slots = b
            .edges()
            .ids()
            .next_back()
            .map_or(0, |id| id.index() as usize + 1);
        let vertex_slots = b
            .vertices()
            .ids()
            .next_back()
            .map_or(0, |id| id.index() as usize + 1);
        let loop_slots = b
            .loops()
            .ids()
            .next_back()
            .map_or(0, |id| id.index() as usize + 1);
        let mut out = Self {
            level,
            loops: vec![None; loop_slots],
            clean_faces: vec![false; face_slots],
            clean_face_tolerances: vec![false; face_slots],
            clean_edges: vec![false; edge_slots],
            clean_vertices: vec![false; vertex_slots],
            ..Self::default()
        };
        let salt = body_salt(b, salt);
        let parts = Parts::of(b);
        let mut scratch_eus = Vec::new();
        let mut lacks_trims = false;
        for f in b.face_list().iter().copied() {
            if let Some(mut d) = face_digest_with(b, f, salt, &parts, &mut scratch_eus) {
                if !trims_present(f) {
                    d.geometry = d.tolerances;
                    lacks_trims = true;
                }
                out.faces.push((f, d));
            }
            if let Ok(face) = b.face(f) {
                for &l in &face.loops {
                    if let Some(slot) = out.loops.get_mut(l.index() as usize) {
                        *slot = Some(f);
                    } else {
                        out.loops_overflow.insert(l, f);
                    }
                }
            }
        }
        for e in b.edge_list().iter().copied() {
            if let Some(d) = edge_digest(b, e, salt, &parts) {
                out.edges.push((e, d));
                if lacks_trims && !uses_have_trims(b, e) {
                    out.untrimmed.insert(e);
                }
            }
        }
        let mut ring = Ring::default();
        for v in b.vertex_list().iter().copied() {
            if let Some(d) = vertex_digest_with(b, v, salt, &parts, &mut ring) {
                out.vertices.push((v, d));
            }
        }
        out
    }

    fn is_face_clean(&self, f: FaceId) -> bool {
        self.clean_faces
            .get(f.index() as usize)
            .copied()
            .unwrap_or_else(|| self.clean_faces_overflow.contains(&f))
    }

    fn is_face_tolerances_clean(&self, f: FaceId) -> bool {
        self.clean_face_tolerances
            .get(f.index() as usize)
            .copied()
            .unwrap_or_else(|| self.clean_face_tolerances_overflow.contains(&f))
    }

    fn is_edge_clean(&self, e: EdgeId) -> bool {
        self.clean_edges
            .get(e.index() as usize)
            .copied()
            .unwrap_or_else(|| self.clean_edges_overflow.contains(&e))
    }

    fn is_vertex_clean(&self, v: VertexId) -> bool {
        self.clean_vertices
            .get(v.index() as usize)
            .copied()
            .unwrap_or_else(|| self.clean_vertices_overflow.contains(&v))
    }

    fn loop_face(&self, l: LoopId) -> Option<FaceId> {
        match self.loops.get(l.index() as usize) {
            Some(&face) => face,
            None => self.loops_overflow.get(&l).copied(),
        }
    }

    /// Marks which entities `clean` names at this check's level.
    fn mark(&mut self, clean: &HashSet<ContentId>) {
        let level = self.level;
        for &(f, d) in &self.faces {
            if clean.contains(&at_level(d.tolerances, level)) {
                if let Some(slot) = self.clean_face_tolerances.get_mut(f.index() as usize) {
                    *slot = true;
                } else {
                    self.clean_face_tolerances_overflow.insert(f);
                }
            }
            if clean.contains(&at_level(d.geometry, level)) {
                let inserted = if let Some(slot) = self.clean_faces.get_mut(f.index() as usize) {
                    let was = *slot;
                    *slot = true;
                    !was
                } else {
                    self.clean_faces_overflow.insert(f)
                };
                if inserted {
                    self.clean_faces_count += 1;
                }
            }
        }
        for &(e, d) in &self.edges {
            if clean.contains(&at_level(d, level)) {
                let inserted = if let Some(slot) = self.clean_edges.get_mut(e.index() as usize) {
                    let was = *slot;
                    *slot = true;
                    !was
                } else {
                    self.clean_edges_overflow.insert(e)
                };
                if inserted {
                    self.clean_edges_count += 1;
                }
                if clean.contains(&apart(d)) {
                    self.radial_apart.insert(e);
                }
            }
        }
        for &(v, d) in &self.vertices {
            if clean.contains(&at_level(d, level)) {
                let inserted = if let Some(slot) = self.clean_vertices.get_mut(v.index() as usize) {
                    let was = *slot;
                    *slot = true;
                    !was
                } else {
                    self.clean_vertices_overflow.insert(v)
                };
                if inserted {
                    self.clean_vertices_count += 1;
                }
            }
        }
    }

    /// The keys a pass of this check keeps: each digest at this check's level and at every
    /// lower one (see the module documentation), and the edges' radial orders told apart by
    /// their own digests.
    fn all(&self) -> impl Iterator<Item = ContentId> + '_ {
        self.faces
            .iter()
            .flat_map(|(_, d)| [d.geometry, d.tolerances])
            .chain(self.edges.iter().map(|&(_, d)| d))
            .chain(self.vertices.iter().map(|&(_, d)| d))
            .flat_map(move |d| (0..=self.level).map(move |l| at_level(d, l)))
            .chain(
                self.edges
                    .iter()
                    .filter(|(e, _)| self.radial_apart.contains(e))
                    .map(|&(_, d)| apart(d)),
            )
    }
}

/// What every digest of one check is taken under: the scope and the kernel's inputs
/// (tolerances, context scalars, fixes and the blend net tolerance); the level is in the key
/// ([`at_level`]). `None` when the memo is off.
pub(crate) fn salt(k: &Kernel, stitched: bool) -> Option<ContentId> {
    let kernel = crate::curve::curve::p5::CurveMemoKey::of_kernel(k)?;
    let mut d = Digest::new();
    d.tag(0x5A18);
    // This also tells a check that allows a gap its rounding from one that doesn't: only the
    // stitch's does. How much depends on the whole body, so a pass that needed it isn't kept
    // ([`note_passed_by_body_size`]).
    d.bool(stitched);
    // the kernel inputs are plain numbers and flags; their derived form writes every one
    kernel.write_debug(k, &mut d);
    d.f64(k.blend_net_tolerance.get());
    Some(d.finish())
}

/// The most loop orientations [`CheckMemo`] keeps from the 3D walk; past it the map starts
/// again.
const MOST_WALKS: usize = 4096;

/// Not upstream: the orientation code the 3D walk of a face loop keyed `key` found before, if
/// kept.
pub(crate) fn loop_walk(k: &Kernel, key: ContentId) -> Option<u8> {
    k.check_memo.borrow().walks.get(&key).copied()
}

/// Not upstream: keeps the orientation code the 3D walk of a face loop keyed `key` found.
pub(crate) fn keep_loop_walk(k: &Kernel, key: ContentId, found: u8) {
    let mut memo = k.check_memo.borrow_mut();
    if memo.walks.len() >= MOST_WALKS {
        memo.walks.clear();
    }
    memo.walks.insert(key, found);
}

/// The clean-set key of neighbourhood digest `d` for a check at `level`.
fn at_level(d: ContentId, level: u8) -> ContentId {
    let mut out = Digest::new();
    out.tag(0x1E7E);
    out.hashed(&d);
    out.hashed(&level);
    out.finish()
}

/// The clean-set key of the radial order round an edge of digest `d`, told apart by the
/// binormals alone. It holds no level: the walk is the same at every one.
fn apart(d: ContentId) -> ContentId {
    let mut out = Digest::new();
    out.tag(0xAFA7);
    out.hashed(&d);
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
        stars.clean_faces_count,
        stars.clean_edges_count,
        stars.clean_vertices_count,
    ];
    memo.current = Some(stars);
}

/// Ends the check begun by [`begin`]. When the body was found valid with no report at all
/// (`passed`), its digests as the check began on it and those of `after` (its digests as the
/// check left it, `None` when the check wrote nothing to it, so they are the same) are kept as
/// clean: each describes everything the skipped tests read, and the check passed
/// both. The first is the one the next operation's body usually shares: the gaps its kept
/// entities cached are the ones the operation cached, not the ones a check filled in. Nothing is
/// kept of a check that passed by the body's size ([`note_passed_by_body_size`]).
pub(crate) fn end(k: &Kernel, passed: bool, after: Option<&Stars>) {
    let mut memo = k.check_memo.borrow_mut();
    let before = memo.current.take();
    if passed && !before.as_ref().is_some_and(|s| s.by_body_size) {
        let mut ids: Vec<ContentId> = after.into_iter().flat_map(Stars::all).collect();
        if let Some(before) = &before {
            ids.extend(before.all());
        }
        let mut clean = lock(&memo.clean);
        if clean.len() + ids.len() > MOST_CLEAN {
            clean.clear();
        }
        clean.extend(ids);
    }
}

/// Whether the tests using face `f`'s geometry key passed on a body before.
pub(crate) fn face_clean(k: &Kernel, f: FaceId) -> bool {
    k.check_memo
        .borrow()
        .current
        .as_ref()
        .is_some_and(|s| s.is_face_clean(f))
}

/// Whether a previous clean body check recorded this face's gap-sensitive key.
pub(crate) fn face_tolerances_clean(k: &Kernel, f: FaceId) -> bool {
    k.check_memo
        .borrow()
        .current
        .as_ref()
        .is_some_and(|s| s.is_face_tolerances_clean(f))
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
    let mut scratch_eus = Vec::new();
    faces
        .iter()
        .copied()
        .filter(|&f| {
            face_digest_with(b, f, salt, &parts, &mut scratch_eus)
                .is_some_and(|d| clean.contains(&at_level(d.tolerances, level)))
        })
        .collect()
}

/// Whether loop `l`'s geometric tests passed on a body before: its face's did.
pub(crate) fn loop_clean(k: &Kernel, l: LoopId) -> bool {
    let memo = k.check_memo.borrow();
    memo.current
        .as_ref()
        .and_then(|s| s.loop_face(l).map(|f| s.is_face_clean(f)))
        .unwrap_or(false)
}

/// Whether edge `e`'s geometric tests passed on a body before.
pub(crate) fn edge_clean(k: &Kernel, e: EdgeId) -> bool {
    k.check_memo
        .borrow()
        .current
        .as_ref()
        .is_some_and(|s| s.is_edge_clean(e))
}

/// Whether the radial order round edge `e` was measured on a body found valid before, with no
/// two neighbouring faces' binormals tied. Such a walk reads those binormals alone, and they
/// read the edge's curve, its uses' trims and the faces' surfaces, all in `e`'s own digest: so
/// it is as clean as the edge, whatever became of the rest of the faces' boundaries.
pub(crate) fn radial_order_apart(k: &Kernel, e: EdgeId) -> bool {
    k.check_memo
        .borrow()
        .current
        .as_ref()
        .is_some_and(|s| s.is_edge_clean(e) && s.radial_apart.contains(&e))
}

/// Notes that the running check measured the radial order round edge `e` with no two
/// neighbouring faces' binormals tied ([`radial_order_apart`]). Kept if the check passes; not
/// where the check itself built a trim it measured with, which `e`'s digest does not hold.
pub(crate) fn note_radial_order_apart(k: &Kernel, e: EdgeId) {
    if let Some(current) = k.check_memo.borrow_mut().current.as_mut() {
        if !current.untrimmed.contains(&e) {
            current.radial_apart.insert(e);
        }
    }
}

/// Notes that a test of the running check passed only by an amount read off the whole body: the
/// rounding a stitched body's vertex gap is allowed, which grows with the body's largest
/// coordinate. No digest holds that size, and the same face in a smaller body would not pass, so
/// the check keeps nothing as clean.
pub(crate) fn note_passed_by_body_size(k: &Kernel) {
    if let Some(current) = k.check_memo.borrow_mut().current.as_mut() {
        current.by_body_size = true;
    }
}

/// Whether vertex `v`'s geometric tests passed on a body before.
pub(crate) fn vertex_clean(k: &Kernel, v: VertexId) -> bool {
    k.check_memo
        .borrow()
        .current
        .as_ref()
        .is_some_and(|s| s.is_vertex_clean(v))
}

#[derive(Clone, Copy)]
struct FaceDigests {
    geometry: ContentId,
    tolerances: ContentId,
}

/// The geometry digest of face `f`'s neighbourhood: its surface, tolerance and parameter
/// domain, and for each loop and edge use, the use's sense and trim, its edge's curve, interval
/// and tolerance, and the vertex it starts at. The tolerance key also names the
/// vertex-to-face gap slots read by the tolerance pass and by seam classification,
/// which enables large-gap processing.
fn face_digest_with(
    b: &Brep,
    f: FaceId,
    salt: ContentId,
    parts: &Parts,
    scratch_eus: &mut Vec<EdgeuseId>,
) -> Option<FaceDigests> {
    let mut d = Digest::new();
    d.tag(0xF);
    d.hashed(&salt);
    let mut gaps = Digest::new();
    gaps.tag(0xF6);
    let mut vertex = |vu, d: &mut Digest| {
        let v = b.vertexuse(vu).ok()?.vertex?;
        let part = parts.vertex_digests(b, v)?;
        d.hashed(&part.geometry);
        gaps.hashed(&part.with_face_gaps);
        Some(())
    };
    // the surface, tolerance, domain and rectangular-trim flag ([`surface_id`])
    parts.surface(b, f, &mut d)?;
    let fu = crate::topology::face::p2::upward_faceuse(b, f).ok()??;
    let loopuses = &b.faceuse(fu).ok()?.loopuses;
    let max_eus = b.edgeuses().len();
    d.usize(loopuses.len());
    for &lu in loopuses {
        d.hashed(&b.loopuse(lu).ok()?.orientation);
        scratch_eus.clear();
        if let Some(start) = eu1::loopuse_start_edgeuse(b, lu).ok()? {
            let mut cur = Some(start);
            while let Some(eu) = cur {
                if scratch_eus.len() > max_eus {
                    return None;
                }
                scratch_eus.push(eu);
                cur = b.edgeuse(eu).ok()?.ccw;
                if cur == Some(start) {
                    break;
                }
            }
        }
        d.usize(scratch_eus.len());
        if scratch_eus.is_empty() {
            // a vertex loop
            for vu in crate::topology::loopuse::vertexuses(b, lu, None).ok()? {
                vertex(vu?, &mut d)?;
            }
        }
        for &eu in scratch_eus.iter() {
            let eu_rec = b.edgeuse(eu).ok()?;
            d.hashed(&eu_rec.orientation);
            parts.trim(b, eu, &mut d)?;
            let e = eu_rec.edge?;
            parts.edge(b, e, &mut d)?;
            let vu = eu_rec.vertexuse?;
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
    let n = uses.len();
    d.usize(n);
    let prim_orient = uses
        .first()
        .and_then(|&prim| b.edgeuse(prim).ok().map(|r| r.orientation));
    let all_unique = n <= 8
        && uses
            .iter()
            .enumerate()
            .all(|(i, &u)| !uses.get(i + 1..).is_some_and(|rest| rest.contains(&u)));
    let place = |x: Option<EdgeuseId>| x.and_then(|x| uses.iter().position(|&u| u == x));
    for (i, &eu) in uses.iter().enumerate() {
        let eu_rec = b.edgeuse(eu).ok()?;
        d.hashed(&eu_rec.orientation);
        d.bool(eu1::is_loop_edgeuse(b, eu).ok()?);
        let (rad_pos, mate_pos) = if all_unique && eu_rec.edge == Some(e) {
            let next_pos = if i + 1 == n { 0 } else { i + 1 };
            let prev_pos = if i == 0 { n - 1 } else { i - 1 };
            if eu1::is_shell_edgeuse(b, eu).ok()? {
                (Some(next_pos), Some(next_pos))
            } else {
                let po = prim_orient?;
                if po == eu_rec.orientation {
                    (Some(prev_pos), Some(next_pos))
                } else {
                    (Some(next_pos), Some(prev_pos))
                }
            }
        } else {
            (
                place(eu1::radial(b, eu).ok()?),
                place(eu1::mate(b, eu).ok()?),
            )
        };
        d.hashed(&rad_pos);
        d.hashed(&mate_pos);
        parts.trim(b, eu, &mut d)?;
        // the binormal's face normal takes the face use's sense
        if let Some(lu) = eu1::loopuse(b, eu).ok()? {
            let fu = b.loopuse(lu).ok()?.faceuse?;
            let fu_rec = b.faceuse(fu).ok()?;
            d.hashed(&fu_rec.orientation);
            match fu_rec.face {
                Some(f) => {
                    d.bool(true);
                    parts.surface(b, f, &mut d)?;
                }
                None => d.bool(false),
            }
        } else {
            d.bool(false);
            d.bool(false);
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
fn vertex_digest_with(
    b: &Brep,
    v: VertexId,
    salt: ContentId,
    parts: &Parts,
    ring: &mut Ring,
) -> Option<ContentId> {
    use crate::topology::{vertexuse as tvu, VertexuseOwner};
    let mut d = Digest::new();
    d.tag(0x77);
    d.hashed(&salt);
    parts.vertex(b, v, &mut d)?;
    ring.clear();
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
        let eu = match owner {
            VertexuseOwner::Edgeuse(eu) => eu,
            _ => None,
        };
        let cw = match eu {
            Some(eu) => b.edgeuse(eu).ok()?.cw,
            None => None,
        };
        let mate = |x: Option<EdgeuseId>| match x {
            Some(x) => parts.mate(b, x).ok(),
            None => Some(None),
        };
        let cw_of = |x: Option<EdgeuseId>| match x {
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
    edgeuses: Vec<EdgeuseId>,
}

impl Ring {
    fn clear(&mut self) {
        self.faces.clear();
        self.edgeuses.clear();
    }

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
        x: Option<EdgeuseId>,
        d: &mut Digest,
    ) -> Option<()> {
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
        let eu_rec = b.edgeuse(x).ok()?;
        d.hashed(&eu_rec.orientation);
        d.bool(eu1::is_loop_edgeuse(b, x).ok()?);
        parts.trim(b, x, d)?;
        match eu_rec.edge {
            Some(e) => parts.edge(b, e, d)?,
            None => d.bool(false),
        }
        if let Some(lu) = eu1::loopuse(b, x).ok()? {
            let fu = b.loopuse(lu).ok()?.faceuse?;
            match b.faceuse(fu).ok()?.face {
                Some(f) => self.face(b, parts, f, d)?,
                None => d.bool(false),
            }
        } else {
            d.bool(false);
        }
        Some(())
    }
}

#[derive(Clone, Copy, Default)]
enum Cached<T> {
    #[default]
    Unset,
    None,
    Some(T),
}

impl<T> Cached<T> {
    fn from_option(opt: Option<T>) -> Self {
        match opt {
            Some(v) => Self::Some(v),
            None => Self::None,
        }
    }
}

/// The digests of each edge's geometry ([`edge_geometry`]) and each vertex's data
/// ([`vertex_digests`]), taken once per [`Stars::of`]: a face, an edge and a vertex digest
/// each write an edge's or a vertex's digest where they wrote its content. `None` for one
/// whose content has none.
#[derive(Default)]
struct Parts {
    edges: Vec<Cached<ContentId>>,
    vertices: Vec<Cached<VertexDigests>>,
    surfaces: Vec<Cached<ContentId>>,
    trims: Vec<Cached<ContentId>>,
    mates: Vec<Cached<Option<EdgeuseId>>>,
}

impl Parts {
    fn of(b: &Brep) -> Self {
        let edge_slots = b
            .edges()
            .ids()
            .next_back()
            .map_or(0, |id| id.index() as usize + 1);
        let vertex_slots = b
            .vertices()
            .ids()
            .next_back()
            .map_or(0, |id| id.index() as usize + 1);
        let face_slots = b
            .faces()
            .ids()
            .next_back()
            .map_or(0, |id| id.index() as usize + 1);
        let eu_slots = b
            .edgeuses()
            .ids()
            .next_back()
            .map_or(0, |id| id.index() as usize + 1);

        let mut edges = vec![Cached::Unset; edge_slots];
        for &e in b.edge_list() {
            if let Some(slot) = edges.get_mut(e.index() as usize) {
                *slot = Cached::from_option(edge_geometry_id(b, e));
            }
        }

        let mut vertices = vec![Cached::Unset; vertex_slots];
        for &v in b.vertex_list() {
            if let Some(slot) = vertices.get_mut(v.index() as usize) {
                *slot = Cached::from_option(vertex_digests(b, v));
            }
        }

        let mut surfaces = vec![Cached::Unset; face_slots];
        for &f in b.face_list() {
            if let Some(slot) = surfaces.get_mut(f.index() as usize) {
                *slot = Cached::from_option(surface_id(b, f));
            }
        }

        let mut mates = vec![Cached::Unset; eu_slots];
        let mut trims = vec![Cached::Unset; eu_slots];
        for &e in b.edge_list() {
            let Ok(edge) = b.edge(e) else {
                continue;
            };
            let uses = &edge.edgeuses;
            let n = uses.len();
            let Some(&prim) = uses.first() else {
                continue;
            };
            let prim_orient = b.edgeuse(prim).ok().map(|r| r.orientation);
            // Precompute mate for each well-formed edgeuse once in O(1).
            for (i, &eu) in uses.iter().enumerate() {
                let eu_idx = eu.index() as usize;
                if !matches!(mates.get(eu_idx), Some(Cached::Unset)) {
                    continue;
                }
                let Ok(eu_rec) = b.edgeuse(eu) else {
                    continue;
                };
                if eu_rec.edge != Some(e) {
                    continue;
                }
                let forward = if eu1::is_shell_edgeuse(b, eu).unwrap_or(false) {
                    true
                } else if let Some(po) = prim_orient {
                    po == eu_rec.orientation
                } else {
                    continue;
                };
                let next_i = if forward {
                    if i + 1 == n {
                        0
                    } else {
                        i + 1
                    }
                } else if i == 0 {
                    n - 1
                } else {
                    i - 1
                };
                if let Some(slot) = mates.get_mut(eu_idx) {
                    *slot = Cached::Some(uses.get(next_i).copied());
                }
            }
            // Hash each owned UV trim curve once and share the base Digest with its mated
            // partner when the partner holds no trim curve of its own.
            for &eu in uses {
                let eu_idx = eu.index() as usize;
                if !matches!(trims.get(eu_idx), Some(Cached::Unset)) {
                    continue;
                }
                let Ok(eu_rec) = b.edgeuse(eu) else {
                    continue;
                };
                if eu_rec.uv_trim_curve.is_some() {
                    let mut base = Digest::new();
                    base.tag(0x7A);
                    let hashed = eu_rec.uv_trim_curve.as_ref().content(&mut base).is_some();
                    if let Some(slot) = trims.get_mut(eu_idx) {
                        *slot = if hashed {
                            let mut own = base;
                            own.bool(true);
                            Cached::Some(own.finish())
                        } else {
                            Cached::None
                        };
                    }
                    if let Some(&Cached::Some(Some(mate_eu))) = mates.get(eu_idx) {
                        let mate_idx = mate_eu.index() as usize;
                        if mate_eu != eu
                            && matches!(trims.get(mate_idx), Some(Cached::Unset))
                            && matches!(mates.get(mate_idx), Some(&Cached::Some(Some(back))) if back == eu)
                            && b.edgeuse(mate_eu)
                                .is_ok_and(|mr| mr.uv_trim_curve.is_none())
                        {
                            if let Some(slot) = trims.get_mut(mate_idx) {
                                *slot = if hashed {
                                    let mut shared = base;
                                    shared.bool(false);
                                    Cached::Some(shared.finish())
                                } else {
                                    Cached::None
                                };
                            }
                        }
                    }
                }
            }
            // Fallback for trimless or non-reciprocally-mated edgeuses.
            for &eu in uses {
                let eu_idx = eu.index() as usize;
                if matches!(trims.get(eu_idx), Some(Cached::Unset)) {
                    if let Some(slot) = trims.get_mut(eu_idx) {
                        *slot = Cached::from_option(trim_id(b, eu));
                    }
                }
            }
        }

        Self {
            edges,
            vertices,
            surfaces,
            trims,
            mates,
        }
    }

    /// Cached [`eu1::mate`]; falls back on unset/out-of-range ids.
    fn mate(&self, b: &Brep, eu: EdgeuseId) -> crate::error::Result<Option<EdgeuseId>> {
        match self.mates.get(eu.index() as usize).copied() {
            Some(Cached::Some(m)) => Ok(m),
            Some(Cached::None) => Err(crate::SolidError::invalid_input(
                "geom::check_memo",
                "missing cached mate",
            )),
            Some(Cached::Unset) | None => eu1::mate(b, eu),
        }
    }

    /// Writes edge use `eu`'s trim digest; `None` when it has none.
    fn trim(&self, b: &Brep, eu: EdgeuseId, d: &mut Digest) -> Option<()> {
        let id = match self.trims.get(eu.index() as usize).copied() {
            Some(Cached::Some(id)) => id,
            Some(Cached::None) => return None,
            Some(Cached::Unset) | None => trim_id(b, eu)?,
        };
        d.hashed(&id);
        Some(())
    }

    /// Writes face `f`'s surface digest; `None` when it has none.
    fn surface(&self, b: &Brep, f: FaceId, d: &mut Digest) -> Option<()> {
        let id = match self.surfaces.get(f.index() as usize).copied() {
            Some(Cached::Some(id)) => id,
            Some(Cached::None) => return None,
            Some(Cached::Unset) | None => surface_id(b, f)?,
        };
        d.hashed(&id);
        Some(())
    }

    /// Writes edge `e`'s geometry digest; `None` when it has none.
    fn edge(&self, b: &Brep, e: EdgeId, d: &mut Digest) -> Option<()> {
        let id = match self.edges.get(e.index() as usize).copied() {
            Some(Cached::Some(id)) => id,
            Some(Cached::None) => return None,
            Some(Cached::Unset) | None => edge_geometry_id(b, e)?,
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
        match self.vertices.get(v.index() as usize).copied() {
            Some(Cached::Some(part)) => Some(part),
            Some(Cached::None) => None,
            Some(Cached::Unset) | None => vertex_digests(b, v),
        }
    }
}

pub(crate) fn edge_geometry_id(b: &Brep, e: EdgeId) -> Option<ContentId> {
    let mut d = Digest::new();
    d.tag(0xE6);
    edge_geometry(b, e, &mut d)?;
    Some(d.finish())
}

/// Whether every use of edge `e` has a UV trim, its own or its mate's.
fn uses_have_trims(b: &Brep, e: EdgeId) -> bool {
    b.edge(e).is_ok_and(|edge| {
        let has = |&eu: &EdgeuseId| matches!(eu1::uv_trim_curve(b, eu), Ok((Some(_), _)));
        edge.edgeuses.iter().all(has)
    })
}

/// Edge use `eu`'s UV trim and whether it holds the trim itself (or reads its mate's).
fn trim_id(b: &Brep, eu: EdgeuseId) -> Option<ContentId> {
    let mut d = Digest::new();
    d.tag(0x7A);
    let (trim, holder) = eu1::uv_trim_curve(b, eu).ok()?;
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

/// [`update_salt`] with the rounding `room` the update leaves over each vertex gap (#36333): the
/// pairs' tests compare their gaps with it too, and it comes from the whole body.
pub(crate) fn update_salt_with_room(salt: ContentId, room: f64) -> ContentId {
    let mut d = Digest::new();
    d.tag(0x0BD8);
    d.hashed(&salt);
    d.f64(room);
    d.finish()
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
pub(crate) fn update_pair_digest(
    b: &Brep,
    f: FaceId,
    eu: EdgeuseId,
    mate: EdgeuseId,
    salt: ContentId,
) -> Option<ContentId> {
    let mut d = Digest::new();
    d.tag(0x0BA1);
    d.hashed(&salt);
    let face = b.face(f).ok()?;
    face.surface.as_ref()?.content(&mut d)?;
    d.f64(crate::topology::face::p2::tolerance(b, f).ok()?);
    face.uv_domain.content(&mut d)?;
    d.hashed(&face.rectangular_trim);
    let use_geometry = |x: EdgeuseId, d: &mut Digest| -> Option<()> {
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
    use crate::math::Vec3;

    #[test]
    fn flat_parts_and_stars_match_uncached_digests_bit_for_bit() {
        let mut k = Kernel::default();
        let box_b =
            crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0)
                .unwrap();
        let cyl_b = crate::primitive::api_primitives::create_cylinder(
            &mut k,
            Vec3::new(5.0, 5.0, -2.0),
            2.0,
            14.0,
        )
        .unwrap();
        let box_b2 =
            crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0)
                .unwrap();
        let cyl_b2 = crate::primitive::api_primitives::create_cylinder(
            &mut k,
            Vec3::new(5.0, 5.0, -2.0),
            2.0,
            14.0,
        )
        .unwrap();
        let mut drilled =
            crate::boolean::api_brep::boolean_difference(&mut k, box_b2, cyl_b2).unwrap();
        let sphere_b =
            crate::primitive::api_primitives::create_sphere(&mut k, Vec3::ZERO, 5.0).unwrap();

        let base_salt = salt(&k, false).unwrap();
        for body in [&box_b, &cyl_b, &sphere_b, &drilled] {
            let bsalt = body_salt(body, base_salt);
            let cached = Parts::of(body);
            let uncached = Parts::default();
            let mut scratch1 = Vec::new();
            let mut scratch2 = Vec::new();
            for &f in body.face_list() {
                let d1 = face_digest_with(body, f, bsalt, &cached, &mut scratch1).unwrap();
                let d2 = face_digest_with(body, f, bsalt, &uncached, &mut scratch2).unwrap();
                assert_eq!(d1.geometry, d2.geometry, "face geometry digest mismatch");
                assert_eq!(
                    d1.tolerances, d2.tolerances,
                    "face tolerances digest mismatch"
                );
            }
            for &e in body.edge_list() {
                assert_eq!(
                    edge_digest(body, e, bsalt, &cached),
                    edge_digest(body, e, bsalt, &uncached),
                    "edge digest mismatch"
                );
            }
            let mut r1 = Ring::default();
            let mut r2 = Ring::default();
            for &v in body.vertex_list() {
                assert_eq!(
                    vertex_digest_with(body, v, bsalt, &cached, &mut r1),
                    vertex_digest_with(body, v, bsalt, &uncached, &mut r2),
                    "vertex digest mismatch"
                );
            }
        }

        // Verify begin/end/clean queries and clean_faces_before_check round-trip cleanly.
        let s1 = Stars::of(&drilled, base_salt, 2, |_| true);
        let expected_counts = [
            drilled.face_list().len(),
            drilled.edge_list().len(),
            drilled.vertex_list().len(),
        ];
        begin(&k, s1);
        assert_eq!(k.check_memo.borrow().last_clean(), [0, 0, 0]);
        end(&k, true, None);

        let before = clean_faces_before_check(&k, &drilled, drilled.face_list(), 2, false);
        assert_eq!(before.len(), expected_counts[0]);

        let s2 = Stars::of(&drilled, base_salt, 2, |_| true);
        begin(&k, s2);
        assert_eq!(k.check_memo.borrow().last_clean(), expected_counts);
        for &f in drilled.face_list() {
            assert!(face_clean(&k, f));
            assert!(face_tolerances_clean(&k, f));
            for &l in &drilled.face(f).unwrap().loops {
                assert!(loop_clean(&k, l));
            }
        }
        for &e in drilled.edge_list() {
            assert!(edge_clean(&k, e));
        }
        for &v in drilled.vertex_list() {
            assert!(vertex_clean(&k, v));
        }
        end(&k, true, None);
        let _ = &mut drilled;
    }

    /// The edges of `b` whose own digests are clean, those whose radial order needs nothing
    /// more ([`radial_order_apart`]), and the faces whose digests are clean, after a check of
    /// `b` at level 2.
    fn known_after(k: &mut Kernel, b: &mut Brep) -> [usize; 3] {
        use crate::topology::brep::validation::{check_brep, CheckLevel};
        let before = salt(k, false).unwrap();
        let check = check_brep(k, b, CheckLevel::Level2).unwrap();
        assert_eq!(check.lines(), Vec::<String>::new());
        known(k, b, before)
    }

    fn known(k: &Kernel, b: &Brep, salt: ContentId) -> [usize; 3] {
        begin(k, Stars::of(b, salt, 2, |_| true));
        let edges = b.edge_list().iter();
        let clean = edges.clone().filter(|&&e| edge_clean(k, e)).count();
        let apart = edges.filter(|&&e| radial_order_apart(k, e)).count();
        let faces = b.face_list().iter();
        let faces = faces.filter(|&&f| face_clean(k, f)).count();
        end(k, false, None);
        [clean, apart, faces]
    }

    /// A second hole through a plate changes the plate's top and bottom, so their digests are
    /// new, but round the 12 edges of the plate and the first hole's edges nothing changed: the
    /// radial order of each is known, with no binormal evaluated again.
    #[test]
    fn a_hole_elsewhere_leaves_the_radial_orders_known() {
        use crate::boolean::api_brep::boolean_difference;
        use crate::primitive::api_primitives::{create_box, create_cylinder};
        let mut k = Kernel::default();
        let plate = create_box(&mut k, Vec3::ZERO, 40.0, 20.0, 5.0).unwrap();
        let pin = create_cylinder(&mut k, Vec3::new(10.0, 10.0, -1.0), 3.0, 7.0).unwrap();
        let mut one = boolean_difference(&mut k, plate, pin).unwrap();
        let edges = one.edge_list().len();
        assert_eq!(known_after(&mut k, &mut one), [edges, edges, 7]);
        let pin = create_cylinder(&mut k, Vec3::new(30.0, 10.0, -1.0), 3.0, 7.0).unwrap();
        let mut two = boolean_difference(&mut k, one, pin).unwrap();
        let salt = salt(&k, false).unwrap();
        let [clean, apart, faces] = known(&k, &two, salt);
        assert_eq!([clean, apart], [edges, edges]);
        // the four sides and the first hole's wall, not the top and the bottom
        assert_eq!(faces, 5);
        let edges = two.edge_list().len();
        assert_eq!(known_after(&mut k, &mut two), [edges, edges, 8]);
    }

    /// A check builds the UV trims a body lacks on its own copy. What it measured with one is
    /// not told by the digest of the edge, which was taken without it.
    #[test]
    fn a_radial_order_measured_with_a_built_trim_is_not_kept() {
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::ZERO, 40.0, 20.0, 5.0).unwrap();
        let uses = b.edge(b.edge_list()[0]).unwrap().edgeuses.clone();
        for eu in uses {
            b.edgeuse_mut(eu).unwrap().uv_trim_curve = None;
        }
        let [clean, apart, _] = known_after(&mut k, &mut b);
        assert_eq!([clean, apart], [12, 11]);
    }

    /// The radial order round an edge where a cylinder touches a plane is read by a step into
    /// the faces, which reads their other boundaries too: the edge's own digest does not make
    /// it known.
    #[test]
    fn a_tied_radial_order_is_not_known_by_its_edge_alone() {
        use crate::boolean::api_brep::boolean_difference;
        use crate::primitive::api_primitives::{create_box, create_cylinder};
        let mut k = Kernel::default();
        let block = create_box(&mut k, Vec3::new(20.0, 5.0, 5.0), 15.0, 15.0, 27.5).unwrap();
        let pin = create_cylinder(&mut k, Vec3::new(25.0, 12.5, 22.5), 5.0, 25.0).unwrap();
        let mut cut = boolean_difference(&mut k, block, pin).unwrap();
        let edges = cut.edge_list().len();
        let [clean, apart, _] = known_after(&mut k, &mut cut);
        assert_eq!(clean, edges);
        assert!(apart < edges, "{apart} of {edges}");
    }
}
