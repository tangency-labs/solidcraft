//! A kernel body and the operations every family shares: primitives, copy and transform, counts
//! and volume, and the result contract ([`finish`]).
//!
//! Operations take a body and change it, as the kernel does; an application that keeps its
//! input calls [`Body::copy`] first.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, MutexGuard, PoisonError, TryLockError};

use solidcore::kernel::Kernel;

use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::geom::certified::Verdict;
use solidcore::geom::extent2d::Extent2d;
use solidcore::geom::object::ObjectRef;
use solidcore::mass::integrator::properties::{brep_volume, no_unsure_region, PropertyAttributes};
use solidcore::nurbs::b_spline_surface_n_lib::p2::OrientType;
use solidcore::primitive::api_primitives as primitives;
use solidcore::query::api_queries::brep_is_closed_touching_solids;
use solidcore::query::brep::KeptFaceCaches;
use solidcore::topology::brep::mirror::transform_matrix;
use solidcore::topology::brep::p2::{create_missing_uv_trim_curves, is_manifold_solid};
use solidcore::topology::brep::p3::{brep_copy, brep_copy_mapped};
use solidcore::topology::brep::primitive_outward::{is_outward_primitive, Template};
use solidcore::topology::brep::sheet::turn_over_sheet;
use solidcore::topology::brep::validation::{check_brep, BrepCheck, CheckLevel};
use solidcore::topology::brep::{is_outward_solid, valid_and_outward_failure, SolidTest};
use solidcore::topology::brep_cache::{make_brep_cache, BrepCache, CacheObject, CacheSource};
use solidcore::topology::edgeuse::p1 as edgeuse_p1;
use solidcore::topology::face::p2 as face_p2;
use solidcore::topology::face::p4::upward_loopuses;
use solidcore::topology::{loopuse, vertexuse};
use solidcore::topology::{FaceId, NamingScheme};
use solidcore::{Brep, EntityRef, SolidError, Vec3};

/// The faces a record's open shells use backward, which a body built from its data turns over
/// ([`Body::turn_over_listed`]).
pub use solidcore_convert::brep::backward_sheet_faces;
use solidcore_convert::brep::{
    to_kernel_unchecked, to_record, turn_to_record_side, Order, Unsupported,
};
use solidcore_record::brep::Brep as Record;

use crate::error::status;
use crate::session::{measure_body, read_body, read_held, run, with_body, with_body_proof};
use crate::split::copies_of;
use crate::{Error, Result};

/// A kernel body, with its own lock: the kernel's operations take `&mut Brep`, even to measure.
/// Beside the B-rep it may hold the proof that the B-rep is valid and faces out ([`Outward`]),
/// made on that very B-rep and dropped by any mutable access to it ([`BodyGuard`]): a proof
/// cannot outlive a change of the body it proves (#14830).
#[derive(Debug)]
pub struct Body(Mutex<Held>);

/// What a [`Body`]'s lock holds: the B-rep, and its proof while nothing has changed it, or the
/// template a kernel constructor built it from while nothing has changed it (#14830: proved
/// from the template's closed form when an operation first takes it, [`Expect::of_held`]).
#[derive(Debug)]
pub(crate) struct Held {
    brep: Brep,
    outward: Option<Outward>,
    primitive: Option<Template>,
    /// The body was built from a record its caller trusts (`Body::from_record(_, true)`), so
    /// its check runs validate-only: the record's tolerances are the ones it states (#19593).
    trusted_record: bool,
    /// The search structure ray fires walk ([`RayCache`]), made by the first ray fire and kept
    /// for the next while nothing but ray fires has had the B-rep (and used only while the
    /// B-rep is in the [`RayState`] it was made from): any other mutable access drops it, as
    /// it drops the proof ([`BodyGuard`]).
    rays: Option<RayCache>,
    /// How many times the B-rep has been open to change: every mutable access counts, whether
    /// or not it changed anything ([`BodyGuard`], [`Body::take_held`]), but a ray fire's and a
    /// proof-taking edit's (a record export's, a face offset's), which count only where they
    /// wrote to the B-rep ([`Held::counted_where_written`]). An operation that builds its result
    /// on a copy reads it with the copy and installs the result only while it is the same
    /// ([`Body::copy_counted`], [`Body::take_from_unchanged`]).
    edits: u64,
    /// The edit that last changed this body, independent of the value it holds.
    revision: u64,
}

/// A selection's version of one body. Moving a B-rep back into a body moves its
/// write stamps with it, but cannot undo the intervening edits of that body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Content(u64);

impl Held {
    fn open_edit(&mut self) {
        self.edits = self.edits.wrapping_add(1);
        self.revision = self.edits;
    }

    /// `access` to the B-rep and the slot of its kept ray structure, counted as a change
    /// ([`Held::edits`]) only where it left the B-rep written to ([`Brep::write_stamps`] moved:
    /// a field mutably accessed, the B-rep's value swapped, replaced or taken out, or a snapshot
    /// put back in its place). It is counted before `access` runs and given back only once
    /// `access` has returned with the stamps unmoved, so a panic out of `access` stays counted.
    /// The one rule of every guard that lends the B-rep to a call that may write nothing
    /// ([`BodyGuard::for_rays`], [`BodyGuard::for_proof`]).
    fn counted_where_written<T>(
        &mut self,
        access: impl FnOnce(&mut Brep, &mut Option<RayCache>) -> T,
    ) -> T {
        let (edits, revision) = (self.edits, self.revision);
        self.open_edit();
        let before = self.brep.write_stamps();
        let done = access(&mut self.brep, &mut self.rays);
        if self.brep.write_stamps() == before {
            self.edits = edits;
            self.revision = revision;
        }
        done
    }
}

/// The B-rep cache (`SM_OC_BREP`, the trees a ray's solve walks) of a body's B-rep, with the
/// kernel settings and the [`RayState`] of the B-rep it was made from (#24499). A ray fire's
/// solve may change the B-rep: it prepares missing UV trims, and attaching one may raise edge
/// and vertex tolerances (`SetUVTrimCurve`), which the trees' boxes hold. So the cache is used
/// again only for a B-rep in the state it was made from, as a ray fire that makes its own
/// cache sees it: a ray fire whose solve changed that state makes it again for the next, and
/// once the trims a body's rays need are made, the rays after them share one cache. Any other
/// mutable access drops it with the B-rep's proof, and a call under other settings makes it
/// again.
#[derive(Debug)]
pub(crate) struct RayCache {
    settings: Settings,
    state: RayState,
    cache: BrepCache,
    /// The face surface caches (each face's trimmed cache and its tree) the solves of the
    /// B-rep made, for the next ray's solves. When a solve changes the B-rep's state, the
    /// caches of the faces whose [`FaceInputs`] it left as they were stay, and the others go.
    /// Boxed: its key holds the kernel's settings, and a body is moved by value.
    faces: Box<KeptFaceCaches>,
    /// Each face's [`FaceInputs`] in that state, to tell which face caches a change leaves.
    inputs: BTreeMap<FaceId, FaceInputs>,
}

/// What of a B-rep a face's surface cache build reads that a ray's solve may change: the body's
/// and the face's tolerances and the face's UV domain; for each edge use of its loops, whether
/// it and its mate hold a UV trim and its edge's tolerance; and the tolerance of each vertex of
/// its loops. The build reads the face's surface, its loops' trims, vertex uses, edge and vertex
/// tolerances (`CreateUVTrimCurves`, the implants, the tree's point classifications), and none
/// of another face's; a solve changes only trims and tolerances (the topology, the surfaces and
/// the domains stay). Equal inputs give the same cache, so a face cache kept across a change
/// that leaves them equal answers as a cache built now (#24499's follow-up).
#[derive(Debug, PartialEq)]
struct FaceInputs {
    bits: Vec<u64>,
    domain: Extent2d,
}

impl FaceInputs {
    /// The inputs of face `f` of `b` now.
    fn of(b: &Brep, f: FaceId) -> solidcore::Result<FaceInputs> {
        let face = b.face(f)?;
        let mut bits = vec![b.tolerance().to_bits(), face.tolerance.to_bits()];
        for lu in upward_loopuses(b, f, false, None)? {
            for eu in loopuse::edgeuses(b, lu, None, None)? {
                let record = b.edgeuse(eu)?;
                bits.push(u64::from(record.uv_trim_curve.is_some()));
                let mate_trim = match edgeuse_p1::mate(b, eu)? {
                    Some(mate) => u64::from(b.edgeuse(mate)?.uv_trim_curve.is_some()),
                    None => 2,
                };
                bits.push(mate_trim);
                bits.push(match record.edge {
                    Some(e) => b.edge(e)?.tolerance.to_bits(),
                    None => u64::MAX,
                });
            }
            for vu in loopuse::vertexuses(b, lu, None)? {
                let v = match vu {
                    Some(vu) => vertexuse::vertex(b, vu)?,
                    None => None,
                };
                bits.push(match v {
                    Some(v) => b.vertex(v)?.tolerance.to_bits(),
                    None => u64::MAX,
                });
            }
        }
        Ok(FaceInputs {
            bits,
            domain: face.uv_domain,
        })
    }

    /// The inputs of every face of `b` now (a face whose inputs cannot be read has none, and
    /// keeps no cache across a change).
    fn of_faces(b: &Brep) -> BTreeMap<FaceId, FaceInputs> {
        b.faces()
            .ids()
            .filter_map(|f| FaceInputs::of(b, f).ok().map(|inputs| (f, inputs)))
            .collect()
    }
}

/// What of a B-rep a ray fire's solve may change and its B-rep cache reads: how many edge uses
/// hold a UV trim, the body, edge, vertex and face tolerances, and the faces' UV domains, in
/// arena order (#24499). Two equal states give the same cache; a trim made or a tolerance raised
/// tells them apart.
#[derive(Debug, PartialEq)]
pub(crate) struct RayState {
    trims: usize,
    tolerances: Vec<u64>,
    domains: Vec<Extent2d>,
}

impl RayState {
    /// The state of `b` now: one walk over its edge uses, edges, vertices and faces.
    pub(crate) fn of(b: &Brep) -> RayState {
        let edges = b.edges().iter().map(|(_, e)| e.tolerance);
        let vertices = b.vertices().iter().map(|(_, v)| v.tolerance);
        let faces = b.faces().iter().map(|(_, f)| f.tolerance);
        RayState {
            trims: b
                .edgeuses()
                .iter()
                .filter(|(_, eu)| eu.uv_trim_curve.is_some())
                .count(),
            tolerances: std::iter::once(b.tolerance())
                .chain(edges)
                .chain(vertices)
                .chain(faces)
                .map(f64::to_bits)
                .collect(),
            domains: b.faces().iter().map(|(_, f)| f.uv_domain).collect(),
        }
    }
}

impl RayCache {
    /// The cache `slot` keeps when it was made under `k`'s settings from `b` in the state it
    /// is in now, else the one made for `b` keyed by `keys` (as a ray fire without a kept
    /// cache makes it, `BrepQuery::cache`), kept in `slot` from now on; with the face surface
    /// caches kept beside it: those the earlier rays' solves made, less those of the faces
    /// whose [`FaceInputs`] changed since (all of them under other settings).
    ///
    /// # Errors
    /// Those of the cache's build ([`make_brep_cache`]); the slot is then left empty.
    pub(crate) fn kept_with_faces<'c>(
        slot: &'c mut Option<RayCache>,
        k: &Kernel,
        b: &Brep,
        keys: &dyn Fn(CacheObject) -> ObjectRef,
    ) -> solidcore::Result<(&'c BrepCache, &'c KeptFaceCaches)> {
        let settings = Settings::of(k);
        let state = RayState::of(b);
        let kept = match slot.take() {
            Some(kept) if kept.settings == settings && kept.state == state => kept,
            Some(old) if old.settings == settings => {
                // a solve made trims or raised tolerances: keep the caches of the faces
                // whose inputs it left as they were
                let inputs = FaceInputs::of_faces(b);
                old.faces.retain_faces(|f| {
                    old.inputs
                        .get(&f)
                        .is_some_and(|i| inputs.get(&f) == Some(i))
                });
                RayCache {
                    settings,
                    state,
                    cache: make_brep_cache(k, CacheSource::Brep(b), keys)?,
                    faces: old.faces,
                    inputs,
                }
            }
            _ => RayCache {
                settings,
                state,
                cache: make_brep_cache(k, CacheSource::Brep(b), keys)?,
                faces: Box::new(KeptFaceCaches::new()),
                inputs: FaceInputs::of_faces(b),
            },
        };
        let kept = slot.insert(kept);
        Ok((&kept.cache, &kept.faces))
    }
}

/// What a body taken out of its lock brings for its proof ([`Body::take_held`]): the proof it
/// held, the template it was built from, both or neither.
#[derive(Debug, Default)]
pub(crate) struct Proof {
    outward: Option<Outward>,
    primitive: Option<Template>,
}

impl Proof {
    /// The proof `outward` alone (a result's, [`finish_proved`]'s), if any.
    pub(crate) fn proved(outward: Option<Outward>) -> Proof {
        Proof {
            outward,
            primitive: None,
        }
    }
}

/// The proof that a B-rep is valid and faces out ([`valid_and_outward_failure`] answering
/// `None` for it), with
/// the kernel settings it was made under. Made only by [`prove`], on the B-rep it is then kept
/// beside; it stands for that B-rep only while it is unchanged ([`BodyGuard`]) and the
/// kernel's settings are the same ([`Outward::holds`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Outward {
    settings: Box<Settings>,
}

/// The kernel settings a proof depends on: its tolerances and the upstream fixes (which change
/// the validity check and the enclosure), and the context's model size estimate, size ratio and
/// zone tolerance (which tolerance queries read). A session names its fixes per call
/// ([`crate::session::set_fixes`], [`crate::session::set_thread_fixes`]), so they can differ
/// between two operations; a proof made under other settings is not taken.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Settings {
    tolerances: solidcore::kernel::Tolerances,
    fixes: solidcore::kernel::UpstreamFixes,
    /// The context's stored model size estimate, size ratio and zone tolerance, by their bits.
    context: [u64; 3],
}

impl Settings {
    fn of(k: &Kernel) -> Settings {
        Settings {
            tolerances: k.tolerances,
            fixes: k.fixes,
            context: [
                k.context.stored_model_size_estimate().to_bits(),
                k.context.stored_large_small_size_ratio().to_bits(),
                k.context.this_zone_tol_3d().to_bits(),
            ],
        }
    }
}

impl Outward {
    /// Whether the proof stands under `k`'s settings: the ones it was made under.
    fn holds(&self, k: &Kernel) -> bool {
        *self.settings == Settings::of(k)
    }
}

/// The proof that `b` is valid and faces out, if it is ([`valid_and_outward_failure`], the part
/// of the solid tests after their topology test): the only maker of an [`Outward`].
///
/// # Errors
/// The kernel's, from the validity check and the volume's sign.
fn prove(k: &mut Kernel, b: &mut Brep) -> solidcore::Result<Option<Outward>> {
    Ok(prove_naming(k, b)?.ok())
}

/// As [`prove`], naming the test the body fails where it is not a valid outward solid: the
/// kernel's [`SolidTest`], so a caller can tell a body that is not a solid from one whose
/// volume sign the kernel could not decide ([`SolidTest::VolumeUndecided`]).
///
/// # Errors
/// The kernel's, from the validity check and the volume's sign.
fn prove_naming(
    k: &mut Kernel,
    b: &mut Brep,
) -> solidcore::Result<std::result::Result<Outward, SolidTest>> {
    give_missing_trims(k, b)?;
    match valid_and_outward_failure(k, b)? {
        None => Ok(Ok(Outward {
            settings: Box::new(Settings::of(k)),
        })),
        Some(test) => Ok(Err(test)),
    }
}

/// The step a body takes before its proof (#21105): every use on a face gets its UV trim
/// ([`create_missing_uv_trim_curves`]), once and in that call's order, as an edit of the body,
/// with the tolerance raises attaching a trim makes. The validity check builds a missing trim
/// only on a copy and leaves the body as it was, so without this step every proof of a body
/// that lacks trims (one made by [`Body::from_record`], which makes none, or an operation's
/// result) would build them again; after it the check runs on the body and builds none, nor
/// does a later proof.
///
/// A trim that cannot be built stays missing (the call stops at the first one), and its failure
/// is not this step's answer: the check builds the same trim on its copy and answers for it as
/// it did on the body before, by the rule it applies to that build (the face walk and the
/// pointer pass's face check go on past every failure but a cancellation or an unported step).
/// Those two stop the proof here too.
///
/// # Errors
/// The kernel's cancellation and unported statuses.
fn give_missing_trims(k: &Kernel, b: &mut Brep) -> solidcore::Result<()> {
    match create_missing_uv_trim_curves(k, b) {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Ok(()) | Err(_) => Ok(()),
    }
}

/// A [`Body`] locked: the B-rep to read through `Deref`; through `DerefMut` it is handed out
/// only once the proof beside it is dropped, so no change of the B-rep keeps a proof made
/// before it.
#[derive(Debug)]
#[doc(hidden)] // public only for the bridge below ([`Body::kernel`])
pub struct BodyGuard<'a>(MutexGuard<'a, Held>);

impl std::ops::Deref for BodyGuard<'_> {
    type Target = Brep;
    fn deref(&self) -> &Brep {
        &self.0.brep
    }
}

impl std::ops::DerefMut for BodyGuard<'_> {
    fn deref_mut(&mut self) -> &mut Brep {
        self.0.outward = None;
        self.0.primitive = None;
        self.0.rays = None;
        self.0.open_edit();
        &mut self.0.brep
    }
}

// Not upstream: a body this thread's next change of it must find as it was, and how
// many times its B-rep had been open to change then (`expecting_unchanged`).
thread_local! {
    static EXPECT_UNCHANGED: std::cell::Cell<Option<(usize, u64)>> =
        const { std::cell::Cell::new(None) };
}

fn body_key(body: &Body) -> usize {
    std::ptr::from_ref(body) as usize
}

/// `f`, during which the first change of `body` this thread keeps ([`with_body`] and its kin
/// committing, [`Body::take_from_unchanged`] installing) is kept only where the body is as it
/// was when it had been open to change `edits` times: a retry of an operation that failed on
/// `body` (whose rollback left that count, [`BodyGuard::reset_edits`]) never installs a result
/// on a body another call changed meanwhile, as its picks, indices into the body's lists, may
/// name other entities there. Where it was changed, that change is not kept and the call
/// answers [`Error::ChangedMeanwhile`].
pub(crate) fn expecting_unchanged<T>(body: &Body, edits: u64, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<(usize, u64)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            EXPECT_UNCHANGED.with(|c| c.set(before));
        }
    }
    let _restore = Restore(EXPECT_UNCHANGED.with(|c| c.replace(Some((body_key(body), edits)))));
    f()
}

/// Whether `body`, its lock held with the count `edits`, is not as [`expecting_unchanged`]
/// expects it on this thread. False where nothing is expected of it.
pub(crate) fn changed_since_expected(body: &Body, edits: u64) -> bool {
    EXPECT_UNCHANGED.with(|c| {
        c.get()
            .is_some_and(|(key, want)| key == body_key(body) && want != edits)
    })
}

/// A change of `body` was kept: what [`expecting_unchanged`] expected of it is answered.
pub(crate) fn expected_change_kept(body: &Body) {
    EXPECT_UNCHANGED.with(|c| {
        if c.get().is_some_and(|(key, _)| key == body_key(body)) {
            c.set(None);
        }
    });
}

#[cfg(test)]
impl Body {
    /// How many times this body's B-rep has been open to change ([`Held::edits`]).
    pub(crate) fn edits_now(&self) -> u64 {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).edits
    }
}

impl BodyGuard<'_> {
    /// The body's current order, for a caller already holding its lock.
    pub(crate) fn own_order(&self) -> Order {
        Order {
            split_edges: 0,
            faces: self.face_list().to_vec(),
            edges: self.edge_list().to_vec(),
            vertices: self.vertex_list().to_vec(),
        }
    }

    /// How many times the B-rep has been open to change ([`Held::edits`]).
    pub(crate) fn edits(&self) -> u64 {
        self.0.edits
    }

    /// A rolled-back edit leaves the previous count and content in place.
    pub(crate) fn reset_edits(&mut self, edits: u64, was: &Content) {
        self.0.edits = edits;
        self.put_back_as(was);
    }

    /// Restore the previous content without changing the count of mutable accesses.
    pub(crate) fn put_back_as(&mut self, was: &Content) {
        self.0.revision = was.0;
    }

    pub(crate) fn content(&self) -> Content {
        Content(self.0.revision)
    }

    /// A session opens the body for mutation, but may keep it untouched. Compare
    /// stamps only within this lock, where no other caller can swap the B-rep.
    pub(crate) fn editing<T>(&mut self, edit: impl FnOnce(&mut Brep) -> T) -> T {
        let before = self.write_stamps();
        let was = self.content();
        let answer = edit(self);
        if self.write_stamps() == before {
            self.put_back_as(&was);
        }
        answer
    }

    /// A copy of the proof and template the body holds beside its B-rep, for an operation that
    /// works on a copy of the B-rep (the same content, so the same proof stands for it, as
    /// [`Body::copy_counted`]'s copy keeps it): [`Expect::of_held`] then reads it instead of
    /// proving the copy again.
    pub(crate) fn proof(&self) -> Proof {
        Proof {
            outward: self.0.outward.clone(),
            primitive: self.0.primitive,
        }
    }

    /// The B-rep for a ray fire, lent to `fire` with the slot of its kept search structure
    /// ([`RayCache`]): the proof and the template dropped, as any mutable access drops them, the
    /// kept structure kept (#24499). The access counts as a change (`Held::edits`) only where
    /// `fire` left the B-rep written to ([`Brep::write_stamps`] moved: a field mutably accessed,
    /// as the solve's lazy edits through `BrepEdit::edit` are (a UV trim made, a gap cache
    /// filled, a tolerance raised), or a snapshot put back in its place). A ray whose solve
    /// wrote nothing (onto a face over the kept structure and face caches, or past the body)
    /// leaves the B-rep the very value it was: a result built on a copy counted before it is
    /// still installed ([`Body::take_from_unchanged`]), and a retry expecting the body
    /// unchanged still finds it so ([`expecting_unchanged`]). The access is counted before
    /// `fire` runs and given back only once `fire` has returned with the stamps unmoved, so a
    /// panic out of `fire` stays counted ([`Held::counted_where_written`]).
    /// [`crate::session::with_body_rays`] catches the solve's panic inside `fire`, after the
    /// rollback: there a panic returns, and counts only where the solve had written (the
    /// snapshot put back moves the stamps).
    pub(crate) fn for_rays<T>(
        &mut self,
        fire: impl FnOnce(&mut Brep, &mut Option<RayCache>) -> T,
    ) -> T {
        let held = &mut *self.0;
        held.outward = None;
        held.primitive = None;
        held.counted_where_written(fire)
    }

    /// The B-rep for an edit that takes the body's proof and template with it
    /// ([`crate::session::with_body_proof`]), lent to `edit` with them: both taken out (so
    /// neither stays beside a B-rep the edit changes) and the kept ray structure dropped, as any
    /// mutable access drops them. The access counts as a change (`Held::edits`) only where
    /// `edit` left the B-rep written to, by the ray fire's rule ([`Held::counted_where_written`]):
    /// a face offset, a move, the trims an export makes, the B-rep swapped or taken out, a
    /// snapshot put back are each an edit a result built on a copy must not be installed over
    /// ([`Body::take_from_unchanged`]), and a panic out of `edit` stays counted. A record export
    /// of a body that has every trim writes nothing, so a result built on a copy counted before
    /// it is still installed, and a retry expecting the body unchanged still finds it so
    /// ([`expecting_unchanged`]).
    pub(crate) fn for_proof<T>(&mut self, edit: impl FnOnce(&mut Brep, Proof) -> T) -> T {
        let held = &mut *self.0;
        held.rays = None;
        let proof = Proof {
            outward: held.outward.take(),
            primitive: held.primitive.take(),
        };
        held.counted_where_written(|brep, _| edit(brep, proof))
    }

    /// Keeps `proof`: a proof made on the B-rep this body now holds ([`finish_proved`]'s), or
    /// the proof and template the body held before an edit that left its B-rep as it was.
    pub(crate) fn keep_proof(&mut self, proof: Proof) {
        self.0.outward = proof.outward;
        self.0.primitive = proof.primitive;
    }

    /// Whether this body came from a record its caller trusts.
    pub(crate) fn trusted_record(&self) -> bool {
        self.0.trusted_record
    }

    /// Marks this body as one built from a record its caller trusts.
    pub(crate) fn set_trusted_record(&mut self) {
        self.0.trusted_record = true;
    }

    /// Replaces any attribute with `id` on each target entity with the supplied application
    /// attribute, leaving geometry, topology and tolerances untouched so the body's proof,
    /// primitive template and ray cache stay valid (solidcore#3714). Increments `edits` once
    /// before the first attempted mutation in a non-empty batch so a stale copy taken earlier
    /// (`Body::copy_counted`) cannot overwrite the new attributes via `Body::take_from_unchanged`.
    pub(crate) fn replace_attributes(
        &mut self,
        id: u64,
        entries: impl IntoIterator<Item = (EntityRef, solidcore::geom::attribute::Attribute)>,
    ) -> solidcore::Result<()> {
        let mut entries = entries.into_iter().peekable();
        if entries.peek().is_none() {
            return Ok(());
        }
        let held = &mut *self.0;
        held.open_edit();
        for (e, attr) in entries {
            let old = held
                .brep
                .entity_attributes(e)
                .into_iter()
                .find(|(_, a)| a.attribute_id() == id)
                .map(|(h, _)| h);
            if let Some(h) = old {
                held.brep.remove_attribute(e, h)?;
            }
            held.brep.add_attribute(e, attr)?;
        }
        Ok(())
    }
}

/// What a [`Body`]'s B-rep is now, as a token ([`Body::stamp`]): two stamps are equal only when
/// they are of the same B-rep with nothing written to it between them. For a caller that tells
/// an operation something it found of the body (`crate::BlendOptions::input_checked`) and must
/// tell it only of that body as it found it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BodyStamp(solidcore::topology::WriteStamps);

impl Body {
    /// This body's B-rep as it is now ([`BodyStamp`]).
    #[must_use]
    pub fn stamp(&self) -> BodyStamp {
        BodyStamp::of(&self.lock())
    }

    /// The selection stays valid across rolled-back edits and no-write sessions.
    pub(crate) fn content(&self) -> Content {
        self.lock().content()
    }
}

impl BodyStamp {
    /// The stamp of `b`, a body's B-rep as a call holds it under the body's lock (inside
    /// [`with_body`]): the one [`Body::stamp`] reads under that lock.
    pub(crate) fn of(b: &Brep) -> BodyStamp {
        BodyStamp(b.write_stamps())
    }
}

/// A temporary bridge for SolidCraft's kernel wrapper (`crates/smlib`), which still calls the
/// kernel crate itself for the operation families not yet moved onto this crate: it makes a
/// body from a kernel B-rep and locks a body for its B-rep. Not part of the API: no other
/// client may use it, and it is deleted with the last family (tangency-labs/solidcore#3304).
#[doc(hidden)]
impl Body {
    /// A body of the kernel B-rep `b`, with no proof ([`Body::new`]).
    #[must_use]
    pub fn from_kernel(b: Brep) -> Body {
        Body::new(b)
    }

    /// The kernel's body, locked ([`Body::lock`]): a body an earlier panic left unfinished is
    /// still handed out, so the caller asks [`Body::kernel_left_unfinished`] first.
    pub fn kernel(&self) -> BodyGuard<'_> {
        self.lock()
    }

    /// Whether a panic interrupted an edit of this body ([`Body::is_poisoned`]).
    #[must_use]
    pub fn kernel_left_unfinished(&self) -> bool {
        self.is_poisoned()
    }
}

impl Body {
    /// A body the kernel made.
    #[must_use]
    pub fn new(b: Brep) -> Body {
        Body::held(b, None)
    }

    /// A body with the proof [`finish_proved`] made on it, if any.
    #[must_use]
    pub fn held(brep: Brep, outward: Option<Outward>) -> Body {
        Body(Mutex::new(Held {
            brep,
            outward,
            primitive: None,
            trusted_record: false,
            rays: None,
            edits: 0,
            revision: 0,
        }))
    }

    /// A body a kernel constructor has just built from `t`, unproved: an operation that first
    /// takes it proves it from `t`'s closed form ([`Expect::of_held`]), so a body only measured
    /// is never proved.
    #[must_use]
    pub(crate) fn primitive(brep: Brep, t: Template) -> Body {
        Body(Mutex::new(Held {
            brep,
            outward: None,
            primitive: Some(t),
            trusted_record: false,
            rays: None,
            edits: 0,
            revision: 0,
        }))
    }

    /// The kernel's body, locked. A body an earlier panic left unfinished is still handed out;
    /// [`with_body`] refuses it first.
    pub fn lock(&self) -> BodyGuard<'_> {
        BodyGuard(self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Two different bodies locked at once, returned in the order given. They are locked in one
    /// order whichever is given first (by address, which stays put while both are borrowed), so
    /// two calls holding the same two bodies, on threads of their own, never wait on each other
    /// for good. The only way ops holds two bodies at once.
    pub(crate) fn lock_pair<'a>(a: &'a Body, b: &'a Body) -> (BodyGuard<'a>, BodyGuard<'a>) {
        if std::ptr::from_ref(a) < std::ptr::from_ref(b) {
            let ga = a.lock();
            (ga, b.lock())
        } else {
            let gb = b.lock();
            (a.lock(), gb)
        }
    }

    /// The kernel's body, locked, unless a panic left it unfinished or it is held now (never
    /// waited for): why not, if not.
    pub(crate) fn try_read(&self) -> std::result::Result<BodyGuard<'_>, &'static str> {
        self.0.try_lock().map(BodyGuard).map_err(|e| match e {
            TryLockError::Poisoned(_) => "the body was left unfinished by a panic: not written",
            TryLockError::WouldBlock => "the body was held: not written",
        })
    }

    /// The kernel's body taken out, leaving it empty, with its proof and its template: the one
    /// way either leaves a body (under one lock, before anything can change the B-rep).
    pub(crate) fn take_held(&self) -> (Brep, Proof) {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let proof = Proof {
            outward: held.outward.take(),
            primitive: held.primitive.take(),
        };
        held.rays = None;
        held.open_edit();
        (std::mem::replace(&mut held.brep, Brep::new()), proof)
    }

    /// `other`'s B-rep, proof and template put in this body's place (its own dropped), for an
    /// operation whose result was built as another body, only while this body is as
    /// [`Body::copy_counted`] found it: nothing has opened its B-rep to change since `seen`.
    /// Checked and installed under one lock, so no edit can come between. Both bodies stay
    /// untouched where something did: the newer body stays and the result built on the older
    /// one is not installed.
    ///
    /// # Errors
    /// [`Error::ChangedMeanwhile`] for a stale selection or [`Error::Cancelled`] before install.
    pub(crate) fn take_from_unchanged(&self, other: &Body, seen: u64) -> Result<()> {
        self.take_from_where(other, |held| held.edits == seen)
    }

    /// [`Body::take_from_unchanged`] for a result built on a copy of this body as `was` names
    /// it ([`Body::content`]): installed only while this body is still that content, so past an
    /// edit that was rolled back and past a kept edit that wrote nothing, which leave the body
    /// the copy was made of, and never past a write that was kept or a B-rep put in its place.
    /// Checked and installed under one lock. Both bodies stay untouched, where the content
    /// moved, or a panic left the body unfinished since (what it left is not known).
    ///
    /// # Errors
    /// [`Error::ChangedMeanwhile`] for a stale selection or [`Error::Cancelled`] before install.
    pub(crate) fn take_from_same(&self, other: &Body, was: &Content) -> Result<()> {
        self.take_from_where(other, |held| held.revision == was.0)
    }

    /// `other`'s B-rep, proof and template put in this body's place where `unchanged` says so
    /// of what this body holds and no retry expects it otherwise ([`expecting_unchanged`]),
    /// all under one lock: the install of [`Body::take_from_unchanged`] and
    /// [`Body::take_from_same`].
    ///
    /// # Errors
    /// [`Error::ChangedMeanwhile`] for a stale selection or [`Error::Cancelled`] before install.
    fn take_from_where(&self, other: &Body, unchanged: impl FnOnce(&Held) -> bool) -> Result<()> {
        let held = self.0.lock();
        // A build can be cancelled while waiting for the destination.
        // Decide under the same lock as the version check and the swap.
        if crate::cancel::is_cancelled() {
            return Err(Error::Cancelled);
        }
        let mut held = held.map_err(|_| Error::ChangedMeanwhile)?;
        if !unchanged(&held) || changed_since_expected(self, held.edits) {
            return Err(Error::ChangedMeanwhile);
        }
        expected_change_kept(self);
        let (brep, proof) = other.take_held();
        held.brep = brep;
        held.outward = proof.outward;
        held.primitive = proof.primitive;
        held.rays = None;
        held.open_edit();
        Ok(())
    }

    /// Whether the body holds the proof that it is valid and faces out (tests only).
    #[cfg(test)]
    pub(crate) fn holds_proof(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .outward
            .is_some()
    }

    /// Whether the body keeps the search structure a ray fire made ([`RayCache`], tests only).
    #[cfg(test)]
    pub(crate) fn keeps_rays(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .rays
            .is_some()
    }

    /// Whether the search structure the body keeps was made from its B-rep as it is now, so
    /// the next ray fire walks it again ([`RayState`], tests only).
    #[cfg(test)]
    pub(crate) fn kept_rays_fit(&self) -> bool {
        let held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.rays
            .as_ref()
            .is_some_and(|kept| kept.state == RayState::of(&held.brep))
    }

    /// Whether a panic interrupted an edit of this body.
    #[must_use]
    pub(crate) fn is_poisoned(&self) -> bool {
        self.0.is_poisoned()
    }

    /// The kernel's body, taken out.
    #[must_use]
    #[allow(dead_code)] // the families' operations take their operands out
    pub(crate) fn into_inner(self) -> Brep {
        self.0
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
            .brep
    }

    /// A deep copy (`SmApiBrepCopy`): the same topology in the same order, with the attributes
    /// its entities carry. The copy holds what the body holds beside its B-rep, read under the
    /// lock the copy is made under: the proof that it is valid and faces out, or the template
    /// it was built from. Both are statements about the B-rep's geometry and topology, which
    /// the copy has unchanged, so an operation that takes the copy does not prove it again.
    ///
    /// # Errors
    /// Those of the kernel's copy; [`Error::Internal`] for a body a panic left unfinished.
    pub fn copy(&self) -> Result<Body> {
        self.copy_counted().map(|(copy, _)| copy)
    }

    /// [`Body::copy`], with how many times this body's B-rep had been open to change when the
    /// copy was made, read under the same lock: what [`Body::take_from_unchanged`] checks
    /// before it installs a result built on the copy.
    ///
    /// # Errors
    /// Those of [`Body::copy`].
    pub(crate) fn copy_counted(&self) -> Result<(Body, u64)> {
        self.copy_matching(None)
    }

    /// Check the selection under the lock that supplies the copy.
    pub(crate) fn copy_selected(&self, selected: &Content) -> Result<Body> {
        self.copy_matching(Some(selected)).map(|(copy, _)| copy)
    }

    pub(crate) fn copy_matching(&self, selected: Option<&Content>) -> Result<(Body, u64)> {
        let (brep, outward, primitive, trusted_record, edits) = read_held(
            "SmApiBrepCopy",
            self,
            selected.map(|s| (s, Err(Error::ChangedMeanwhile))),
            |k, held| {
                Ok(Ok((
                    brep_copy(k, held)?,
                    held.0.outward.clone(),
                    held.0.primitive,
                    held.0.trusted_record,
                    held.0.edits,
                )))
            },
        )??;
        let copy = Body(Mutex::new(Held {
            brep,
            outward,
            primitive,
            trusted_record,
            rays: None,
            edits: 0,
            revision: 0,
        }));
        Ok((copy, edits))
    }

    /// The order of the body's own lists: record face, edge and vertex `i` is the kernel's
    /// `i`th, as the kernel holds them now (no edges split). An operation's result numbers its
    /// entities afresh, so an order is the body's as it is when this is called; picks by point
    /// ([`crate::pick::edges`], [`crate::pick::vertices`]) give indices into these lists.
    #[must_use]
    pub fn own_order(&self) -> Order {
        self.lock().own_order()
    }

    /// A deep copy with `order` mapped to the copy's own entity IDs. The ordering of each
    /// vector is preserved, including an importer's order that differs from the body's lists.
    /// No correspondence by numeric ID or list position is assumed.
    ///
    /// # Errors
    /// Those of [`Self::copy`]; [`Error::Record`] when an entity in `order` has no copy.
    pub fn copy_with_order(&self, order: &Order) -> Result<(Body, Order)> {
        self.copy_counted_with_order(order, None)
            .map(|(copy, order, _)| (copy, order))
    }

    /// [`Body::copy_with_order`], with how many times this body's B-rep had been open to change
    /// when the copy was made, read under the same lock ([`Body::copy_counted`]).
    ///
    /// # Errors
    /// [`Error::ChangedMeanwhile`] for a stale selection, checked before mapping its
    /// order under the same lock. Otherwise those of [`Body::copy_with_order`].
    pub(crate) fn copy_counted_with_order(
        &self,
        order: &Order,
        selected: Option<&Content>,
    ) -> Result<(Body, Order, u64)> {
        let (copy, order, trusted_record, edits) = read_held(
            "SmApiBrepCopy",
            self,
            selected.map(|s| (s, Err(Error::ChangedMeanwhile))),
            |k, held| {
                let b: &Brep = held;
                let (copy, map) = brep_copy_mapped(k, b)?;
                let Some(faces) = copies_of(&map, &order.faces, EntityRef::Face, |e| match e {
                    EntityRef::Face(f) => Some(f),
                    _ => None,
                }) else {
                    return Ok(Err(Error::Record(
                        "copy record order names a face without a copy".to_owned(),
                    )));
                };
                let Some(edges) = copies_of(&map, &order.edges, EntityRef::Edge, |e| match e {
                    EntityRef::Edge(x) => Some(x),
                    _ => None,
                }) else {
                    return Ok(Err(Error::Record(
                        "copy record order names an edge without a copy".to_owned(),
                    )));
                };
                let Some(vertices) =
                    copies_of(&map, &order.vertices, EntityRef::Vertex, |e| match e {
                        EntityRef::Vertex(v) => Some(v),
                        _ => None,
                    })
                else {
                    return Ok(Err(Error::Record(
                        "copy record order names a vertex without a copy".to_owned(),
                    )));
                };
                Ok(Ok((
                    copy,
                    Order {
                        split_edges: 0,
                        faces,
                        edges,
                        vertices,
                    },
                    held.0.trusted_record,
                    held.0.edits,
                )))
            },
        )??;
        let out = Body::new(copy);
        if trusted_record {
            out.lock().set_trusted_record();
        }
        Ok((out, order, edits))
    }

    /// Moves this body by the affine `matrix` (`SmBrep::Transform(matrix, TRUE)`): rows 0-2 the
    /// images of x, y and z, row 3 the translation (`p' = p·A + t`), the fourth column
    /// `(0, 0, 0, 1)`. Reflections mirror it, a non-uniform scale or a shear turns its geometry
    /// into NURBS, tolerances scale with it.
    ///
    /// # Errors
    /// [`Error::Argument`], before the body is touched, for a matrix the kernel does not prove
    /// regular ([`solidcore::Transform::is_regular`] at [`REGULAR_RATIO`]: an entry not finite, a
    /// fourth column that is not `(0, 0, 0, 1)`, a smallest scale not proved above the ratio of
    /// the largest: a flattening, a zero scale; a uniform scale of any size is regular); the
    /// kernel's status, the body put back as it was.
    pub fn transform(&self, matrix: &[[f64; 4]; 4]) -> Result<()> {
        let map = solidcore::Transform { m: *matrix };
        if map.is_regular(REGULAR_RATIO) != Verdict::Yes {
            return Err(Error::Argument);
        }
        // A body built from a trusted record keeps the tolerances it states (#19593). A
        // similarity keeps each edge's distance to its trims, times its scale, as the tolerances
        // are scaled: only the rounding of the moved points is left, and the move proves and
        // raises nothing. Any other map may widen a gap by more than it scales a tolerance, so
        // there a trusted body is covered as every body is (#21780).
        let keeps_stated = self.lock().trusted_record() && map.is_similarity();
        with_body("SmBrep::Transform", self, |k, b| {
            let was = b.validate_only();
            if keeps_stated {
                b.set_validate_only(true);
            }
            let res = transform_matrix(k, b, matrix, true).map_err(status);
            b.set_validate_only(was);
            Ok(res)
        })?
    }

    /// Turns this sheet over ([`turn_over_sheet`], `SmFace::SwapUV` on each face): each face's
    /// side the other way (its surface's u and v swapped, its normal reversed), its edges as they
    /// were, the body valid. Turning a sheet over twice gives it back. `order` is this body's
    /// record order (its record's, from [`Body::from_record`] or [`Body::to_record`]).
    ///
    /// The turned sheet's record, its order and, for each record edge of `order`, the index of
    /// the same edge in the new record: the record numbers edges by its canonical walk, which a
    /// turned face's loops take the other way round (docs/native-brep.md, "Canonical order"), so
    /// picks and history go through this map. The kernel keeps every edge, so the map is a
    /// lookup.
    ///
    /// # Errors
    /// [`Error::Unsupported`] for a body with a closed shell (turned over, a solid would be inside
    /// out), the body as it was; [`Error::Argument`], before the body is touched, for an `order`
    /// that is not this body's (one naming an edge the body does not have); the kernel's status;
    /// those of [`Body::to_record`].
    pub fn turn_over(&self, order: &Order) -> Result<TurnedOver> {
        with_body("turn_over_sheet", self, |k, b| {
            // the kernel keeps every edge, so an order whose edges are all the body's maps
            // through the turned record below; any other is refused before the sheet turns
            let edges: BTreeSet<_> = b.edge_list().iter().collect();
            if !order.edges.iter().all(|e| edges.contains(e)) {
                return Ok(Err(Error::Argument));
            }
            Ok(turn_over_sheet(k, b).map_err(status))
        })??;
        let (record, new_order) = self.to_record()?;
        let now = new_order.record_edges();
        let edges = order
            .edges
            .iter()
            .map(|e| now.get(e).copied().ok_or(Error::Argument))
            .collect::<Result<Vec<u32>>>()?;
        Ok(TurnedOver {
            record,
            order: new_order,
            edges,
        })
    }

    /// Gives the faces at `positions` of this body's face list the side a record gives them by
    /// `forward: false` in an open shell: for a body just built from a record's data (an
    /// application's own import of a record), which lists its faces in the record's order, the
    /// faces [`backward_sheet_faces`] names. The kernel uses every face of an open shell forward
    /// and keeps a sheet face's side in its surface: each face is turned over (`SmFace::SwapUV`)
    /// with its loops started where the record walks them, so the body's record numbers its
    /// faces, edges and vertices as the record does (`solidcore_convert::brep::to_kernel` does
    /// the same for its own import). A position listed twice turns once.
    ///
    /// # Errors
    /// [`Error::Argument`], before the body is touched, for a position past the face list;
    /// [`Error::Unsupported`], before the body is touched, for a face of a closed shell (whose
    /// side its material gives); the kernel's status, the body put back as it was (the call's
    /// rollback).
    pub fn turn_over_listed(&self, positions: &[u32]) -> Result<()> {
        if positions.is_empty() {
            return Ok(());
        }
        with_body("turn_over", self, |k, b| {
            let mut picked = Vec::new();
            for &i in positions {
                let Some(&f) = b.face_list().get(i as usize) else {
                    return Ok(Err(Error::Argument));
                };
                if !picked.contains(&f) {
                    picked.push(f);
                }
            }
            Ok(turn_faces(k, b, &picked))
        })?
    }

    /// Face, edge and vertex counts.
    ///
    /// # Errors
    /// Those of [`with_body`].
    pub fn counts(&self) -> Result<[usize; 3]> {
        read_body("counts", self, |_, b| {
            Ok([
                b.face_list().len(),
                b.edge_list().len(),
                b.vertex_list().len(),
            ])
        })
    }

    /// The body's own tolerance, the kernel's: how near two of its points must be to be one
    /// point.
    ///
    /// # Errors
    /// Those of [`with_body`].
    pub fn tolerance(&self) -> Result<f64> {
        read_body("tolerance", self, |_, b| Ok(b.tolerance()))
    }

    /// The enclosed volume (`SmApiBrepComputeVolume`) at `relative_accuracy`, as the kernel's
    /// contract takes it (ops passes it on as given).
    ///
    /// # Errors
    /// [`Error::UnsureRegion`] for a region the kernel is unsure is material (never read as
    /// void, a volume of 0); the kernel's (an accuracy it refuses is its status).
    pub fn volume(&self, relative_accuracy: f64) -> Result<f64> {
        measure_body("brep_volume", self, |k, b| {
            no_unsure_region(b)?;
            let store = AttributeStore::default();
            let attrs = PropertyAttributes {
                store: &store,
                key_of: &|_| ObjectKey(0),
            };
            brep_volume(k, b, relative_accuracy, &attrs)
        })
    }
}

/// Each face of `faces` turned to the side its record gives it
/// ([`turn_to_record_side`]), after checking that every one is a sheet's (both its uses in one
/// shell), so a refusal leaves the body as it was.
fn turn_faces(k: &Kernel, b: &mut Brep, faces: &[FaceId]) -> Result<()> {
    for &f in faces {
        if !sheet_face(b, f).map_err(status)? {
            return Err(Error::Unsupported(
                "turning over a face of a closed shell: its material gives its side",
            ));
        }
    }
    for &f in faces {
        turn_to_record_side(k, b, f).map_err(status)?;
    }
    b.refresh_cached_topology();
    Ok(())
}

/// Whether both uses of face `f` lie in one shell (a sheet's face).
fn sheet_face(b: &Brep, f: FaceId) -> solidcore::Result<bool> {
    let face = b.face(f)?;
    let Some(top) = face.faceuse else {
        return Ok(false);
    };
    let fu = b.faceuse(top)?;
    let Some(mate) = fu.mate else {
        return Ok(false);
    };
    Ok(fu.shell == b.faceuse(mate)?.shell)
}

/// A sheet turned over ([`Body::turn_over`]): its record and order, and where each record edge
/// of the order it was turned with went.
#[derive(Clone, Debug, PartialEq)]
pub struct TurnedOver {
    /// The turned sheet's record.
    pub record: Record,
    /// Its record order.
    pub order: Order,
    /// For each record edge before the turn, its index in `record`.
    pub edges: Vec<u32>,
}

/// The conditioning a body's motion must be proved above, its smallest scale against its
/// largest (a choice of ops: SolidCraft's station maps take the same): a map flattening a body
/// more than this is refused as singular.
pub const REGULAR_RATIO: f64 = 1e-9;

/// A conversion's refusal as the operation's: the kernel's error by its type ([`status`]), the
/// record's by what it is.
pub(crate) fn refused(e: Unsupported) -> Error {
    match e {
        Unsupported::Kernel(e) => status(e),
        Unsupported::Invalid(w) => Error::Record(w.to_owned()),
        Unsupported::NotYet(w) => Error::Unsupported(w),
    }
}

impl Body {
    /// The record as a kernel body ([`to_kernel`]), and the kernel entity each record face,
    /// edge and vertex is: picks and history name entities in record order, and [`Order`] takes
    /// them to the kernel's. `trusted`: the record comes from a modeller that keeps the kernel's
    /// rules, so the kernel's healer is skipped.
    ///
    /// # Errors
    /// [`Error::Record`] for a record that fails its validation or the kernel's limits;
    /// [`Error::Unsupported`] for what the conversion does not carry yet; the kernel's error by
    /// its type.
    pub fn from_record(record: &Record, trusted: bool) -> Result<(Body, Order)> {
        Body::from_record_unchecked(record, trusted, &[])
    }

    /// [`Body::from_record`] of a record whose blend faces `unchecked` (record face indices,
    /// sorted) were built with "Certify geometry" off: they are taken with their stated bounds
    /// and marked, never refused for want of a proof ([`Body::unchecked_faces`],
    /// [`Body::prove_unchecked`]).
    ///
    /// # Errors
    /// As [`Body::from_record`]; [`Error::Record`] for `unchecked` not sorted.
    pub fn from_record_unchecked(
        record: &Record,
        trusted: bool,
        unchecked: &[usize],
    ) -> Result<(Body, Order)> {
        let mut out = None;
        let mut refusal = None;
        let made = run("brep::to_kernel", |k| {
            match to_kernel_unchecked(k, record, trusted, unchecked) {
                Ok((b, order)) => {
                    out = Some(order);
                    Ok(Some(b))
                }
                Err(Unsupported::Kernel(e)) => Err(e),
                Err(e) => {
                    refusal = Some(refused(e));
                    Ok(None)
                }
            }
        });
        if let Some(e) = refusal {
            return Err(e);
        }
        match (made?, out) {
            (Some(b), Some(order)) => {
                let body = Body::new(b);
                if trusted {
                    body.lock().set_trusted_record();
                }
                Ok((body, order))
            }
            _ => Err(Error::Exception),
        }
    }

    /// [`Body::from_record`] of a record whose uses `bare` (each `(face, loop, position)`,
    /// sorted) carry no pcurve of their own: the kernel makes their trims, as it makes every trim
    /// it needs (`to_kernel_with_bare_uses`).
    ///
    /// # Errors
    /// As [`Body::from_record`]; [`Error::Record`] for `bare` not sorted.
    pub fn from_record_bare(
        record: &Record,
        trusted: bool,
        bare: &[(u32, u32, u32)],
    ) -> Result<(Body, Order)> {
        let mut out = None;
        let mut refusal = None;
        let made =
            run(
                "brep::to_kernel",
                |k| match solidcore_convert::brep::to_kernel_with_bare_uses(
                    k, record, trusted, bare,
                ) {
                    Ok((b, order)) => {
                        out = Some(order);
                        Ok(Some(b))
                    }
                    Err(Unsupported::Kernel(e)) => Err(e),
                    Err(e) => {
                        refusal = Some(refused(e));
                        Ok(None)
                    }
                },
            );
        if let Some(e) = refusal {
            return Err(e);
        }
        match (made?, out) {
            (Some(b), Some(order)) => {
                let body = Body::new(b);
                if trusted {
                    body.lock().set_trusted_record();
                }
                Ok((body, order))
            }
            _ => Err(Error::Exception),
        }
    }

    /// This body as the record in canonical order ([`to_record`]), and the kernel entity each
    /// record face, edge and vertex is. The kernel gives every use on a face its UV trim first,
    /// which is why the body is edited; a body that has every trim is only read, and the export
    /// is no change of it (`BodyGuard::for_proof`).
    ///
    /// # Errors
    /// [`Error::Unsupported`] for what the record cannot carry (yet); [`Error::Record`] for
    /// kernel data that does not make a valid record; the kernel's error by its type.
    pub fn to_record(&self) -> Result<(Record, Order)> {
        self.with_record("brep::to_record", |_, record, order| Ok((record, order)))
    }

    /// `f` on this body's kernel B-rep with its record and [`Order`] ([`Body::to_record`]), in
    /// one call under the body's lock, so the order is the one of the B-rep `f` reads. The body
    /// is edited as [`Body::to_record`] edits it.
    ///
    /// # Errors
    /// Those of [`Body::to_record`]; `f`'s, by its type.
    pub(crate) fn with_record<T>(
        &self,
        call: &'static str,
        f: impl FnOnce(&Brep, Record, Order) -> solidcore::Result<T>,
    ) -> Result<T> {
        let mut out = None;
        let mut refusal = None;
        with_body_proof(call, self, |k, b, proof, kept| {
            // the record's only edit is the UV trims a face's uses lack, with the tolerance
            // raises attaching one makes (`create_missing_uv_trim_curves`, as a proof's first
            // step): where it made none, the B-rep is the one the proof and template stood for,
            // so the body keeps them and the next operation on it is not made to prove it again
            let before = RayState::of(b);
            match to_record(k, b) {
                Ok((record, order)) => out = Some(f(b, record, order)?),
                Err(Unsupported::Kernel(e)) => return Err(e),
                Err(e) => refusal = Some(refused(e)),
            }
            if RayState::of(b) == before {
                *kept = proof;
            }
            Ok(())
        })?;
        if let Some(e) = refusal {
            return Err(e);
        }
        out.ok_or(Error::Exception)
    }
}

/// What an operation tests of a solid operand and requires of its result: every family's
/// (booleans, blends, sweeps, offsets, splits). An operation's plain call runs under
/// [`Contract::Closed`]; its `_with` call takes the contract.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Contract {
    /// An operand that is a closed manifold solid must give a closed result: a manifold solid
    /// (for a boolean, solids touching along edges or at vertices too). Topology tests only:
    /// no validity check runs and no volume is computed, on the operand or on the result, so
    /// a volume whose sign the kernel cannot decide never refuses a result, and the result
    /// holds no proof. An application that wants a result checked asks for it
    /// ([`Body::check_solid`]) when it chooses. A blend is the exception: where its operand is a
    /// solid that passes the validity check at level 2, its result must pass it too
    /// (`Expect::with_valid`).
    #[default]
    Closed,
    /// An operand counts as a solid only when it is closed and proved valid and facing out
    /// (its held proof, its template, or a new proof), and a solid's result must be proved so
    /// too: [`Error::NotSolidBecause`] naming the test it fails where it is not. The result
    /// keeps its proof, so the next proved operation that takes it does not prove it again
    /// (#14830).
    Proved,
}

/// What an operation's result must be ([`finish`]), as its input says: a solid input must give
/// a solid. Made from the input ([`Expect::of`]), never chosen by a caller; the two exceptions
/// are an operation's own contract, stated by the operation: [`Expect::FACES`] for one with no
/// solid input, [`Expect::SOLID`] for one that makes a solid from a sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Expect {
    solid: bool,
    /// A solid result may be solids touching along edges or at vertices (a boolean's).
    touching: bool,
    /// The input is a solid that passes the validity check at level 2, so the result must
    /// too ([`Expect::with_valid`]).
    valid: bool,
    /// Who judges that the result passes the check `valid` asks for: the caller's
    /// [`FinishJudge`] where it gave one ([`Expect::judged_by`]), else the level-2 check of
    /// the result.
    judge: Option<FinishJudge>,
}

impl Expect {
    /// What a result of an operation on `input` must be.
    ///
    /// # Errors
    /// The kernel's, from the solid test.
    pub(crate) fn of(k: &mut Kernel, input: &mut Brep) -> solidcore::Result<Expect> {
        Self::of_unless_held(k, input, None)
    }

    /// [`Expect::of`], read from `proof` instead where it holds under `k`'s settings (a proof
    /// the input's body holds beside the B-rep `input` copies: [`BodyGuard::proof`]); a
    /// template or no proof proves as [`Expect::of`] does. Only a held proof stands for a new
    /// one: the solid test's result is the same, and nothing is proved again (check-once). A
    /// solid input still gets its missing trims, as [`Expect::of`] gives them, so the B-rep an
    /// edit then works on is the one it would be.
    ///
    /// # Errors
    /// As [`Expect::of`].
    pub(crate) fn of_unless_held(
        k: &mut Kernel,
        input: &mut Brep,
        proof: Option<&Proof>,
    ) -> solidcore::Result<Expect> {
        if proof
            .and_then(|p| p.outward.as_ref())
            .is_some_and(|o| o.holds(k))
        {
            let solid = is_manifold_solid(input)?;
            if solid {
                give_missing_trims(k, input)?;
            }
            return Ok(Expect {
                solid,
                touching: false,
                valid: false,
                judge: None,
            });
        }
        // (the trims only for a body the solid test will check: past its topology test)
        let solid = is_manifold_solid(input)? && {
            give_missing_trims(k, input)?;
            is_outward_solid(k, input)?
        };
        Ok(Expect {
            solid,
            touching: false,
            valid: false,
            judge: None,
        })
    }

    /// As [`Expect::of`], for an operand taken out of its body with what it held
    /// ([`Body::take_held`]): the manifold test always, then the proof where it stands under
    /// `k`'s settings; else, for a body a constructor built and nothing changed since, the
    /// validity check and its template's closed form in place of the enclosure
    /// ([`is_outward_primitive`], #14830); else a new proof (`is_outward_solid`'s, step by
    /// step), which is also what a template whose certificate refuses gets. A proof or a
    /// template is only ever taken in place of the same test on the same B-rep: none, or a
    /// proof made under other settings, proves as [`Expect::of`] does.
    ///
    /// # Errors
    /// As [`Expect::of`]; those of [`is_outward_primitive`].
    pub(crate) fn of_held(
        k: &mut Kernel,
        input: &mut Brep,
        proof: Proof,
    ) -> solidcore::Result<Expect> {
        let solid = is_manifold_solid(input)?
            && (proof.outward.is_some_and(|o| o.holds(k))
                || match proof.primitive {
                    Some(t) => {
                        give_missing_trims(k, input)?;
                        is_outward_primitive(k, input, &t)?
                    }
                    None => false,
                }
                || prove(k, input)?.is_some());
        Ok(Expect {
            solid,
            touching: false,
            valid: false,
            judge: None,
        })
    }

    /// What a result of an operation on `input` must be under `contract`. [`Contract::Closed`]:
    /// a solid's when `input` is a closed manifold solid, by the topology test alone (the
    /// proof is not looked at). [`Contract::Proved`]: [`Expect::of_held`]'s.
    ///
    /// # Errors
    /// As [`Expect::of_held`].
    pub(crate) fn under(
        k: &mut Kernel,
        input: &mut Brep,
        proof: Proof,
        contract: Contract,
    ) -> solidcore::Result<Expect> {
        match contract {
            Contract::Closed => Ok(Expect {
                solid: is_manifold_solid(input)?,
                touching: false,
                valid: false,
                judge: None,
            }),
            Contract::Proved => Expect::of_held(k, input, proof),
        }
    }

    /// [`Expect::of`] under `contract`, for an input that holds no proof (one made from a
    /// record). [`Contract::Proved`]: [`Expect::of`]'s. [`Contract::Closed`]: a solid's when
    /// `input` is a closed manifold solid, by the topology test alone; a solid input still gets
    /// its missing trims, as [`Expect::of`] gives them before its proof, so the B-rep an edit
    /// then works on is the one it would be under [`Contract::Proved`].
    ///
    /// # Errors
    /// As [`Expect::of`].
    pub(crate) fn of_under(
        k: &mut Kernel,
        input: &mut Brep,
        contract: Contract,
    ) -> solidcore::Result<Expect> {
        match contract {
            Contract::Proved => Expect::of(k, input),
            Contract::Closed => {
                let solid = is_manifold_solid(input)?;
                if solid {
                    give_missing_trims(k, input)?;
                }
                Ok(Expect {
                    solid,
                    touching: false,
                    valid: false,
                    judge: None,
                })
            }
        }
    }

    /// As [`Expect::of`], a solid's result allowed to be solids touching along edges or at
    /// vertices (closed, `brep_is_closed_touching_solids`), as a boolean's may be.
    pub(crate) fn touching(self) -> Expect {
        Expect {
            touching: true,
            ..self
        }
    }

    /// `self`, and a blend's result held to `input`'s validity: where `input` is a solid that
    /// passes the validity check at level 2, the result must pass it too ([`finish_under`]).
    /// The fillet sessions' own guards are what decide a blend's construction; without this,
    /// under [`Contract::Closed`], a result one of them let through wrongly (an edge or a
    /// vertex off its faces past its tolerance) would be returned as made. An input that
    /// already fails the check (an imported body with gaps), or that the check cannot be run
    /// on ([`level2`]), holds its result to nothing more than before. The check runs on
    /// `input` in place, so that input and result are checked under the same naming (a
    /// [`brep_copy`] is named afresh); it builds missing UV trims on a copy of its own and
    /// leaves only its evaluation caches on `input`. It skips the faces, edges and vertices
    /// the last clean check of the same geometry passed (the kernel's check memo).
    ///
    /// # Errors
    /// The kernel's, from the check.
    pub(crate) fn with_valid(self, k: &mut Kernel, input: &mut Brep) -> solidcore::Result<Expect> {
        #[cfg(test)]
        INPUT_CHECKS.with(|c| c.set(c.get() + 1));
        let valid = self.solid && level2(k, input)?.is_some_and(|c| c.is_valid());
        Ok(Expect { valid, ..self })
    }

    /// [`Expect::with_valid`] of an input whose level-2 check its caller already passed
    /// (`crate::BlendOptions::input_checked`): what `with_valid` gives a passing input.
    pub(crate) fn checked_valid(self) -> Expect {
        Expect {
            valid: self.solid,
            ..self
        }
    }

    /// `self`, holding the result to its input's validity as `held` does
    /// ([`Expect::with_valid`]): for an expectation made again from the same input. It holds
    /// even where `self` asks no solid: a Roll-over's expectation under [`Contract::Closed`]
    /// asks the proof only where the input is proved ([`Expect::of`]), and an input whose
    /// volume sign is negative or undecided passes the check without it ([`finish_proved`]).
    pub(crate) fn valid_as(self, held: Expect) -> Expect {
        Expect {
            valid: held.valid,
            judge: held.judge,
            ..self
        }
    }

    /// `self`, its result judged by `judge` where `self` holds it to its input's validity
    /// ([`Expect::with_valid`]); `None` keeps the level-2 check of the result.
    pub(crate) fn judged_by(self, judge: Option<FinishJudge>) -> Expect {
        Expect { judge, ..self }
    }

    /// A result that must be a solid (an operation whose every input is one).
    pub const SOLID: Expect = Expect {
        solid: true,
        touching: false,
        valid: false,
        judge: None,
    };

    /// A result of an operation with no solid input (a primitive, a sheet's).
    pub(crate) const FACES: Expect = Expect {
        solid: false,
        touching: false,
        valid: false,
        judge: None,
    };

    /// Whether a result must be a solid: closed, manifold, valid and facing out.
    #[must_use]
    pub(crate) const fn solid(self) -> bool {
        self.solid
    }
}

/// The result contract: a result has faces ([`Error::Empty`] if not), and a solid input gives a
/// solid ([`Error::NotSolidBecause`] naming the test it fails if not): closed, manifold, valid
/// and oriented out.
///
/// # Errors
/// The kernel's error from the solid test.
pub(crate) fn finish(k: &mut Kernel, b: Brep, expect: Expect) -> solidcore::Result<Result<Brep>> {
    Ok(finish_proved(k, b, expect)?.map(|(b, _)| b))
}

/// The result contract of an operation's plain call: [`finish_under`] under
/// [`Contract::Closed`]. A result has faces ([`Error::Empty`] if not), and a solid input gives
/// a closed manifold solid ([`Error::NotSolid`] if not), by the topology test alone. No proof is
/// made, so the result holds none; a caller that wants one asks for it ([`Body::check_solid`]).
///
/// # Errors
/// The kernel's error from the topology test.
pub(crate) fn finish_closed(
    k: &mut Kernel,
    b: Brep,
    expect: Expect,
) -> solidcore::Result<Result<Brep>> {
    Ok(finish_under(k, b, expect, Contract::Closed)?.map(|(b, _)| b))
}

/// As [`finish`], with the proof its solid test made on the result, if it made one (a solid
/// result: the topology test, then [`prove_naming`]), for the result's [`Body`] to keep
/// ([`Body::held`]).
///
/// # Errors
/// The kernel's error from the solid test.
pub(crate) fn finish_proved(
    k: &mut Kernel,
    b: Brep,
    expect: Expect,
) -> solidcore::Result<Result<(Brep, Option<Outward>)>> {
    finish_proved_or_keep(k, b, expect).map(|r| r.map_err(|(e, _)| e))
}

/// Result of finishing a body while keeping the refused `Brep` beside its error so a caller on
/// the refusal path can inspect it without copying on the success path.
pub(crate) type FinishOutcome = std::result::Result<(Brep, Option<Outward>), (Error, Brep)>;

/// As [`finish_proved`], handing the refused `Brep` back beside its error so a caller on the
/// refusal path can run diagnostics on it without copying on the success path.
fn finish_proved_or_keep(
    k: &mut Kernel,
    mut b: Brep,
    expect: Expect,
) -> solidcore::Result<FinishOutcome> {
    if b.face_list().is_empty() {
        return Ok(Err((Error::Empty, b)));
    }
    if !expect.solid {
        // a Roll-over's result on an input not proved outward (`Expect::valid_as`)
        if let Some(test) = invalid_as_held(k, &mut b, expect)? {
            return Ok(Err((Error::NotSolidBecause(test), b)));
        }
        return Ok(Ok((b, None)));
    }
    // is_outward_touching_solids / is_outward_solid, step by step, keeping the proof
    let closed = if expect.touching {
        is_manifold_solid(&b)? || brep_is_closed_touching_solids(&b)?
    } else {
        is_manifold_solid(&b)?
    };
    let outward = if closed {
        match prove_naming(k, &mut b)? {
            Ok(outward) => outward,
            Err(test) => return Ok(Err((Error::NotSolidBecause(test), b))),
        }
    } else {
        // the topology test failed first, so it is the one named
        return Ok(Err((
            Error::NotSolidBecause(if expect.touching {
                SolidTest::NotClosedSolids
            } else {
                SolidTest::NotManifold
            }),
            b,
        )));
    };
    if let Some(test) = invalid_as_held(k, &mut b, expect)? {
        return Ok(Err((Error::NotSolidBecause(test), b)));
    }
    Ok(Ok((b, Some(outward))))
}

/// The validity check of `b` at level 2, or `None` where it cannot be run: `b` records no
/// naming scheme, or a test it reaches is not ported (as [`Body::check`] refuses those,
/// ops' check of a body).
///
/// # Errors
/// The kernel's other errors from the check, a cancellation among them.
fn level2(k: &mut Kernel, b: &mut Brep) -> solidcore::Result<Option<BrepCheck>> {
    if b.naming() == NamingScheme::Unknown {
        return Ok(None);
    }
    match check_brep(k, b, CheckLevel::Level2) {
        Ok(c) => Ok(Some(c)),
        Err(SolidError::Unported { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
thread_local! {
    /// For tests: the level-2 checks of an input this thread made ([`Expect::with_valid`]).
    pub(crate) static INPUT_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A caller's judge of a blend's result as the caller keeps it, in place of the level-2 check
/// of the result ([`crate::BlendOptions::judge`]). An application that keeps every result as a
/// record and checks the body it builds from that record (SolidCraft) checks the same result
/// twice otherwise: once here, on the B-rep the blend made, and once on the body it keeps,
/// whose trims and curves the round trip through the record rebuilds. Judged on the kept body
/// instead, its check is the one the application makes next, and the kernel's check memo
/// answers that one.
///
/// The function gets a copy of the result, which it may take apart, and answers `Some(true)`
/// where the body it keeps from it passes its check, `Some(false)` where it fails, and `None`
/// where it cannot say (the level-2 check of the result decides then). It runs on a thread of
/// its own, outside the blend's kernel call (a kernel call cannot be made from inside one),
/// its calls run as the blend's call runs: under its stop token and fuel ([`crate::cancel`],
/// [`crate::fuel`]), with its fixes and its "Certify geometry"
/// ([`crate::session::certifying`]). Stopping the blend stops it, and the fuel it spends is
/// the blend's.
///
/// Only `Some(true)` is taken as it is. A result it does not pass goes to the level-2 check
/// as before, which names the test the result fails (or keeps it), so a judge can only spare
/// a check, never refuse a result the check passes.
#[derive(Clone, Copy)]
pub struct FinishJudge(pub fn(Body) -> Option<bool>);

impl PartialEq for FinishJudge {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::fn_addr_eq(self.0, other.0)
    }
}

impl Eq for FinishJudge {}

impl std::fmt::Debug for FinishJudge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FinishJudge")
    }
}

/// `judge`'s verdict on a copy of `b` ([`FinishJudge`]), on a thread of its own whose calls
/// run as `k`'s call runs: its stop token and fuel, its fixes and its "Certify geometry"
/// ([`judged_apart`]). `None` where it cannot say or its thread panicked.
///
/// # Errors
/// The kernel's, from the copy; the blend's stop or its fuel running out
/// ([`Kernel::check_cancelled`]) when either stopped the judge.
fn judged(k: &mut Kernel, b: &Brep, judge: FinishJudge) -> solidcore::Result<Option<bool>> {
    let copy = Body::from_kernel(brep_copy(k, b)?);
    let stop = k.cancel.clone();
    let verdict = judged_apart(copy, judge, stop, k.fixes, k.certify_geometry);
    k.check_cancelled("blend finish judge")?;
    Ok(verdict)
}

/// `judge`'s verdict on `body`, taken apart, asked between a blend's kernel calls: on a thread
/// of its own whose calls run as this thread's do ([`judged_apart`]), so what this thread keeps
/// of the blend's last failure (its code and words, [`crate::session::take_failure_code`]) stays
/// the blend's. `None` where it cannot say or its thread panicked.
///
/// # Errors
/// [`Error::Cancelled`] where this thread's calls were stopped meanwhile.
pub(crate) fn judged_between_calls(body: Body, judge: FinishJudge) -> Result<Option<bool>> {
    let verdict = judged_apart(
        body,
        judge,
        crate::cancel::current(),
        crate::session::current_fixes(),
        crate::session::certifies(),
    );
    if crate::cancel::is_cancelled() {
        return Err(Error::Cancelled);
    }
    Ok(verdict)
}

/// `judge` on `copy` on a thread of its own, its calls under `stop`, this thread's fuel, the
/// `fixes` and "Certify geometry" `certify`. `None` where it cannot say or its thread panicked.
fn judged_apart(
    copy: Body,
    judge: FinishJudge,
    stop: Option<solidcore::kernel::CancelToken>,
    fixes: solidcore::kernel::UpstreamFixes,
    certify: bool,
) -> Option<bool> {
    let fuel = crate::fuel::current();
    std::thread::scope(|s| {
        // A thread the system refuses (the browser build has none) is a judge that cannot say:
        // the result goes to the level-2 check, as before there was a judge.
        std::thread::Builder::new()
            .spawn_scoped(s, move || {
                let run = || {
                    crate::session::with_thread_fixes(fixes, || {
                        crate::session::certifying(certify, || {
                            crate::fuel::within(fuel, || (judge.0)(copy))
                        })
                    })
                };
                match &stop {
                    Some(token) => crate::cancel::within(token, run),
                    None => run(),
                }
            })
            .ok()?
            .join()
            .ok()
            .flatten()
    })
}

/// Where `expect` holds the result to its input's validity ([`Expect::with_valid`]), the test
/// of the level-2 check that `b` fails: [`SolidTest::PointersInvalid`] where the pointer check
/// fails (and `AssertValid` does not run), else [`SolidTest::Invalid`]. `None` where `b`
/// passes, where the check cannot be run on it ([`level2`]), or where nothing is asked. With
/// a judge ([`Expect::judged_by`]), a result it passes passes without the check.
///
/// # Errors
/// The kernel's, from the check and the judge's copy.
fn invalid_as_held(
    k: &mut Kernel,
    b: &mut Brep,
    expect: Expect,
) -> solidcore::Result<Option<SolidTest>> {
    if !expect.valid {
        return Ok(None);
    }
    // (only where the check runs on `b`: a body that records no naming scheme passes as before)
    if let Some(judge) = expect.judge.filter(|_| b.naming() != NamingScheme::Unknown) {
        if judged(k, b, judge)? == Some(true) {
            return Ok(None);
        }
    }
    let Some(c) = level2(k, b)? else {
        return Ok(None);
    };
    Ok(if c.is_valid() {
        None
    } else if !c.pointers.is_passed() || c.assert_valid.is_none() {
        Some(SolidTest::PointersInvalid)
    } else {
        Some(SolidTest::Invalid)
    })
}

/// [`Contract::Closed`]: a result has faces ([`Error::Empty`] if not), and a solid input gives
/// a closed result ([`Error::NotSolid`] if not: a manifold solid, or where `expect` allows
/// them solids touching along edges or at vertices), by the topology tests alone; no proof is
/// made, so the result brings none. Under either, a blend's result whose input is a solid that
/// passed the validity check at level 2 must pass it too (`Expect::with_valid`;
/// [`Error::NotSolidBecause`] naming [`SolidTest::PointersInvalid`] or [`SolidTest::Invalid`]
/// if not).
///
/// # Errors
/// The kernel's error from the solid test and the validity check.
pub fn finish_under(
    k: &mut Kernel,
    b: Brep,
    expect: Expect,
    contract: Contract,
) -> solidcore::Result<Result<(Brep, Option<Outward>)>> {
    finish_under_or_keep(k, b, expect, contract).map(|r| r.map_err(|(e, _)| e))
}

/// As [`finish_under`], returning the refused `Brep` beside its error so a caller on the
/// refusal path can inspect it without copying on the success path.
pub(crate) fn finish_under_or_keep(
    k: &mut Kernel,
    mut b: Brep,
    expect: Expect,
    contract: Contract,
) -> solidcore::Result<FinishOutcome> {
    if contract == Contract::Proved {
        return finish_proved_or_keep(k, b, expect);
    }
    if b.face_list().is_empty() {
        return Ok(Err((Error::Empty, b)));
    }
    if expect.solid
        && !is_manifold_solid(&b)?
        && !(expect.touching && brep_is_closed_touching_solids(&b)?)
    {
        return Ok(Err((Error::NotSolid, b)));
    }
    if let Some(test) = invalid_as_held(k, &mut b, expect)? {
        return Ok(Err((Error::NotSolidBecause(test), b)));
    }
    Ok(Ok((b, None)))
}

/// Copies of each attribute `from` carries in `src`.
pub(crate) fn attribute_copies(
    src: &Brep,
    from: EntityRef,
) -> Vec<solidcore::geom::attribute::Attribute> {
    src.entity_attributes(from)
        .into_iter()
        .map(|(_, a)| a.make_copy())
        .collect()
}

/// `to` (in `into`) takes a copy of each attribute of `from` (in `src`): a rebuilt entity
/// stands for the one it replaces.
///
/// # Errors
/// The kernel's, from adding an attribute.
pub(crate) fn copy_attributes(
    src: &Brep,
    from: EntityRef,
    into: &mut Brep,
    to: EntityRef,
) -> solidcore::Result<()> {
    for a in attribute_copies(src, from) {
        into.add_attribute(to, a)?;
    }
    Ok(())
}

/// [`copy_attributes`] within one body.
///
/// # Errors
/// The kernel's, from adding an attribute.
pub(crate) fn copy_attributes_within(
    b: &mut Brep,
    from: EntityRef,
    to: EntityRef,
) -> solidcore::Result<()> {
    for a in attribute_copies(b, from) {
        b.add_attribute(to, a)?;
    }
    Ok(())
}

/// The orientation of `f`'s upward faceuse.
///
/// # Errors
/// The kernel's, for a face not in `b`.
pub(crate) fn upward(b: &Brep, f: FaceId) -> solidcore::Result<Option<OrientType>> {
    Ok(match face_p2::upward_faceuse(b, f)? {
        Some(fu) => Some(b.faceuse(fu)?.orientation),
        None => None,
    })
}

fn point(p: [f64; 3]) -> Result<Vec3> {
    if !p.iter().all(|x| x.is_finite()) {
        return Err(Error::Argument);
    }
    Ok(Vec3::new(p[0], p[1], p[2]))
}

fn positive(x: f64) -> bool {
    x.is_finite() && x > 0.0
}

/// An axis-aligned box from its lower corner, every edge length positive (`SmApiCreateBox`).
///
/// # Errors
/// [`Error::Argument`] for a number that is not finite or a length that is not positive.
pub fn make_box(origin: [f64; 3], size: [f64; 3]) -> Result<Body> {
    let o = point(origin)?;
    if !size.iter().all(|&s| positive(s)) {
        return Err(Error::Argument);
    }
    let [x, y, z] = size;
    run("create_box", |k| primitives::create_box(k, o, x, y, z))
        .map(|b| Body::primitive(b, Template::Block { origin: o, size }))
}

/// The wedge of the box `size` = (dx, dy, dz) from `origin`: its face at y = dy spans x in
/// `top_x` and z in `top_z` (`[low, high]` each, measured from `origin`); a span past the box
/// flares that face outward, and a collapsed span makes it an edge.
///
/// # Errors
/// [`Error::Refused`] for a size not above zero, a span not ordered, or both spans collapsed (an
/// apex, which is a pyramid); [`Error::Argument`] for an origin that is not finite.
pub fn make_wedge(
    origin: [f64; 3],
    size: [f64; 3],
    top_x: [f64; 2],
    top_z: [f64; 2],
) -> Result<Body> {
    let o = point(origin)?;
    run("create_wedge", |k| {
        primitives::create_wedge(k, o, size, top_x, top_z)
    })
    .map(Body::new)
}

/// A cylinder about +Z from its base centre, radius and height positive (`SmApiCreateCylinder`).
///
/// # Errors
/// [`Error::Argument`] for a number out of range.
pub fn make_cylinder(origin: [f64; 3], radius: f64, height: f64) -> Result<Body> {
    let o = point(origin)?;
    if !(positive(radius) && positive(height)) {
        return Err(Error::Argument);
    }
    run("create_cylinder", |k| {
        primitives::create_cylinder(k, o, radius, height)
    })
    .map(|b| {
        Body::primitive(
            b,
            Template::Cylinder {
                origin: o,
                radius,
                height,
            },
        )
    })
}

/// A sphere, radius positive (`SmApiCreateSphere`).
///
/// # Errors
/// [`Error::Argument`] for a number out of range.
pub fn make_sphere(center: [f64; 3], radius: f64) -> Result<Body> {
    let o = point(center)?;
    if !positive(radius) {
        return Err(Error::Argument);
    }
    run("create_sphere", |k| primitives::create_sphere(k, o, radius))
        .map(|b| Body::primitive(b, Template::Sphere { center: o, radius }))
}

/// A cone or frustum about +Z (`SmApiCreateCone`): base radius and height positive, top radius
/// at least 0 and not the base radius.
///
/// # Errors
/// [`Error::Argument`] for a number out of range.
pub fn make_cone(origin: [f64; 3], base_radius: f64, top_radius: f64, height: f64) -> Result<Body> {
    let o = point(origin)?;
    let ok = positive(base_radius)
        && positive(height)
        && top_radius.is_finite()
        && top_radius >= 0.0
        && top_radius != base_radius;
    if !ok {
        return Err(Error::Argument);
    }
    run("create_cone", |k| {
        primitives::create_cone(k, o, base_radius, top_radius, height)
    })
    .map(Body::new)
}

/// A ring torus about +Z, major radius > minor radius > 0 (`SmApiCreateTorus`).
///
/// # Errors
/// [`Error::Argument`] for a number out of range.
pub fn make_torus(center: [f64; 3], major_radius: f64, minor_radius: f64) -> Result<Body> {
    let o = point(center)?;
    if !(positive(minor_radius) && minor_radius < major_radius && major_radius.is_finite()) {
        return Err(Error::Argument);
    }
    run("create_torus", |k| {
        primitives::create_torus(k, o, major_radius, minor_radius)
    })
    .map(|b| {
        Body::primitive(
            b,
            Template::Torus {
                center: o,
                major: major_radius,
                minor: minor_radius,
            },
        )
    })
}

/// A standalone point body holding one vertex shell at `at` (#30918).
///
/// # Errors
/// [`Error::Argument`] for a coordinate that is not finite.
pub fn make_point(at: [f64; 3]) -> Result<Body> {
    let p = point(at)?;
    run("create_point", |k| primitives::create_point(k, p)).map(Body::new)
}

/// A standalone wire body built from one connected chain of `curves`, open or closed (#30918).
///
/// Consecutive curves must meet end-to-start within the B-rep tolerance; if the last curve's
/// end meets the first curve's start within that tolerance (including a single closed curve),
/// the wire closes on its starting vertex.
///
/// # Errors
/// [`Error::Argument`] for an empty or invalid curve list; [`Error::Refused`] when a curve is
/// shorter than the B-rep tolerance or the curves do not form a connected chain.
pub fn make_wire(curves: &[crate::sweep::Curve]) -> Result<Body> {
    if curves.is_empty() {
        return Err(Error::Argument);
    }
    run("create_wire", |k| {
        let parsed = match crate::sweep::kernel_curves(k, curves) {
            Ok(c) => c,
            Err(e) => return Ok(Err(e)),
        };
        Ok(primitives::create_wire(k, &parsed)
            .map(Body::new)
            .map_err(status))
    })?
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use solidcore::topology::trimming_tools::face_uv_curves_present;

    /// A 10 mm cube united with a cylinder of radius 4 standing on its x = 10 face: the
    /// kernel's union, whose new faces have no UV trim curves yet.
    fn united(k: &mut Kernel) -> Brep {
        let bx = primitives::create_box(k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let cyl = primitives::create_cylinder(k, Vec3::new(10.0, 5.0, 0.0), 4.0, 10.0).unwrap();
        solidcore::boolean::api_brep::boolean_union(k, bx, cyl).unwrap()
    }

    /// A face offset, which takes the body's proof with its B-rep ([`BodyGuard::for_proof`]),
    /// opens the body to change as any edit does: a result built on a copy taken before it is
    /// refused, the offset kept. Reads in between (a copy, the stamp, the order, the counts,
    /// the volume, a point's class) open nothing: the result built on the copy is installed.
    #[test]
    fn a_face_offset_refuses_a_result_built_on_a_copy_taken_before_it() {
        let volume = |b: &Body| b.volume(1e-8).unwrap();
        let top = |b: &Body, z: f64| {
            crate::pick::faces(b, &[[20.0, 15.0, z]], 1e-3)
                .unwrap()
                .unwrap()[0]
        };
        let body = make_box([0.0; 3], [40.0, 30.0, 6.0]).unwrap();
        // control: the copy's top moved down 1, the body only read meanwhile
        let (built, seen) = body.copy_counted().unwrap();
        let at = top(&built, 6.0);
        crate::offset_faces(&built, &built.own_order(), &[at], -1.0).unwrap();
        let _read = (body.copy().unwrap(), body.stamp(), body.own_order());
        assert_eq!(body.counts().unwrap(), [6, 12, 8]);
        assert!((volume(&body) - 7200.0).abs() < 1e-6);
        let inside = body.classify_point([20.0, 15.0, 5.5]).unwrap();
        assert_eq!(inside, crate::PointClass::Inside);
        assert!(
            body.take_from_unchanged(&built, seen).is_ok(),
            "reads refused the result"
        );
        assert!((volume(&body) - 6000.0).abs() < 1e-6, "{}", volume(&body));

        // another call moves the body's top up 2 after the copy: the stale result is refused
        let (order, at) = (body.own_order(), top(&body, 5.0));
        let (stale, seen) = body.copy_counted().unwrap();
        let stale_top = top(&stale, 5.0);
        crate::offset_faces(&stale, &stale.own_order(), &[stale_top], -1.0).unwrap();
        crate::offset_faces(&body, &order, &[at], 2.0).unwrap();
        assert!(
            body.take_from_unchanged(&stale, seen) == Err(Error::ChangedMeanwhile),
            "installed over the offset"
        );
        assert!((volume(&body) - 8400.0).abs() < 1e-6, "{}", volume(&body));
        assert!((volume(&stale) - 4800.0).abs() < 1e-6, "{}", volume(&stale));
    }

    /// A result built on a counted copy is installed while the body is as the copy found it,
    /// and refused, both bodies untouched, once anything has opened the body to change since.
    #[test]
    fn a_result_built_on_a_copy_is_installed_only_on_the_body_it_was_copied_from() {
        let mut k = Kernel::default();
        let faces = |b: &Body| b.lock().face_list().len();
        let body = Body::from_kernel(
            primitives::create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap(),
        );
        let (copy, seen) = body.copy_counted().unwrap();
        let built = Body::from_kernel(united(&mut k));
        let built_faces = faces(&built);
        assert_ne!(built_faces, faces(&copy));
        assert!(body.take_from_unchanged(&built, seen).is_ok());
        assert_eq!(faces(&body), built_faces);

        // another call opens the body to change after the copy: the stale result is refused
        let (_, seen) = body.copy_counted().unwrap();
        {
            let mut g = body.lock();
            let _: &mut Brep = &mut g;
        }
        let stale =
            Body::from_kernel(primitives::create_box(&mut k, Vec3::ZERO, 1.0, 1.0, 1.0).unwrap());
        assert_eq!(
            body.take_from_unchanged(&stale, seen),
            Err(Error::ChangedMeanwhile)
        );
        assert_eq!(faces(&body), built_faces);
        assert_eq!(faces(&stale), 6);
    }

    #[test]
    fn a_panicking_answer_puts_back_the_body_with_its_content() {
        struct Panics;
        impl crate::session::Answer for Panics {
            fn refusal(&self) -> Option<Error> {
                panic!("checking the answer")
            }
        }
        let mut k = Kernel::default();
        let body =
            Body::from_kernel(primitives::create_box(&mut k, Vec3::ZERO, 1.0, 1.0, 1.0).unwrap());
        let before = body.content();
        let vertices = body.lock().vertices().len();
        let (built, seen) = body.copy_counted().unwrap();
        let answer = with_body("on purpose", &body, |_, b| {
            b.add_vertex(Vec3::new(4.0, 5.0, 6.0))?;
            Ok(Panics)
        });
        assert!(matches!(answer, Err(Error::Internal(_))));
        assert_eq!(body.lock().vertices().len(), vertices);
        assert_eq!(body.content(), before);
        assert_eq!(body.edits_now(), seen);
        assert!(body.take_from_same(&built, &before).is_ok());
    }

    /// The refusal read under rollback also belongs to the session report.
    /// Calling user code again after commit could unwind with the edit kept.
    #[test]
    fn a_body_edit_asks_its_answer_once_before_committing() {
        struct Once {
            asked: std::cell::Cell<bool>,
            refuses: bool,
        }
        impl crate::session::Answer for Once {
            fn refusal(&self) -> Option<Error> {
                assert!(!self.asked.replace(true), "asked again after the edit");
                self.refuses.then_some(Error::NoRoom)
            }
        }
        for refuses in [false, true] {
            let mut k = Kernel::default();
            let body = Body::from_kernel(
                primitives::create_box(&mut k, Vec3::ZERO, 1.0, 1.0, 1.0).unwrap(),
            );
            let before = body.content();
            let vertices = body.lock().vertices().len();
            let _ = crate::session::take_failure_code();
            let answer = with_body("one answer", &body, |_, b| {
                b.add_vertex(Vec3::new(4.0, 5.0, 6.0))?;
                Ok(Once {
                    asked: std::cell::Cell::new(false),
                    refuses,
                })
            })
            .unwrap();
            assert!(answer.asked.get());
            assert_eq!(
                body.lock().vertices().len(),
                vertices + usize::from(!refuses)
            );
            assert_eq!(body.content() == before, refuses);
            assert_eq!(
                crate::session::take_failure_code(),
                refuses.then(|| Error::NoRoom.failure_code("one answer"))
            );
        }
    }

    #[test]
    fn a_poisoned_body_refuses_both_installs_and_leaves_the_result_intact() {
        let mut k = Kernel::default();
        let body =
            Body::from_kernel(primitives::create_box(&mut k, Vec3::ZERO, 1.0, 1.0, 1.0).unwrap());
        let built = Body::from_kernel(united(&mut k));
        let before = body.content();
        let seen = body.edits_now();
        let faces = built.lock().face_list().len();
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = body.lock();
            panic!("holding the body without writing")
        }));
        assert!(panic.is_err() && body.is_poisoned());
        assert_eq!(body.edits_now(), seen);
        assert_eq!(
            body.take_from_same(&built, &before),
            Err(Error::ChangedMeanwhile)
        );
        assert_eq!(
            body.take_from_unchanged(&built, seen),
            Err(Error::ChangedMeanwhile)
        );
        assert_eq!(body.lock().face_list().len(), 6);
        assert_eq!(built.lock().face_list().len(), faces);
    }

    /// An edit that is rolled back leaves the body's count of changes as it was: a result built
    /// on a copy counted before it, on another thread, is still installed. An edit that is kept
    /// moves the count, and such a result is refused.
    #[test]
    fn a_rolled_back_edit_on_another_thread_leaves_a_copy_installable() {
        let mut k = Kernel::default();
        let faces = |b: &Body| b.lock().face_list().len();
        let body = Body::from_kernel(
            primitives::create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap(),
        );
        let before = body.edits_now();
        let (_, seen) = body.copy_counted().unwrap();
        std::thread::scope(|s| {
            s.spawn(|| {
                // the B-rep lent to the edit (open to change), which refuses: rolled back
                let r: Result<()> = with_body("on purpose: refused", &body, |_, _| {
                    Err(SolidError::invalid_input("test", "refused"))
                });
                assert!(r.is_err());
            })
            .join()
            .unwrap();
        });
        assert_eq!(body.edits_now(), before, "rolled back: the count as it was");
        let built = Body::from_kernel(united(&mut k));
        let built_faces = faces(&built);
        assert!(body.take_from_unchanged(&built, seen).is_ok());
        assert_eq!(faces(&body), built_faces);

        // a kept edit on another thread: the count moves, a result on the older copy is refused
        let (_, seen) = body.copy_counted().unwrap();
        std::thread::scope(|s| {
            s.spawn(|| {
                let r: Result<()> = with_body("kept", &body, |_, _| Ok(()));
                assert!(r.is_ok());
            })
            .join()
            .unwrap();
        });
        let stale =
            Body::from_kernel(primitives::create_box(&mut k, Vec3::ZERO, 1.0, 1.0, 1.0).unwrap());
        assert_eq!(
            body.take_from_unchanged(&stale, seen),
            Err(Error::ChangedMeanwhile)
        );
        assert_eq!(faces(&body), built_faces);
    }

    /// Under [`expecting_unchanged`], an edit of a body another call changed since the count
    /// expected is not kept and answers [`Error::ChangedMeanwhile`], the body as the other call
    /// left it; on the body as expected it is kept, and once kept nothing more is expected.
    #[test]
    fn an_edit_expecting_an_unchanged_body_answers_changed_meanwhile_after_another_edit() {
        let mut k = Kernel::default();
        let body = Body::from_kernel(
            primitives::create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap(),
        );
        let expected = body.edits_now();
        // another thread changes the body (a kept edit)
        std::thread::scope(|s| {
            s.spawn(|| {
                let r: Result<()> = with_body("the other edit", &body, |_, _| Ok(()));
                assert!(r.is_ok());
            })
            .join()
            .unwrap();
        });
        let after_other = body.edits_now();
        assert_ne!(after_other, expected);
        let mut ran = false;
        let r: Result<()> = expecting_unchanged(&body, expected, || {
            with_body("the retry", &body, |_, _| {
                ran = true;
                Ok(())
            })
        });
        assert!(!ran, "a stale retry must not run");
        assert_eq!(r, Err(Error::ChangedMeanwhile));
        assert_eq!(
            body.edits_now(),
            after_other,
            "not kept: the body as the other call left it"
        );
        // a result built on a copy is not installed either
        let (_, seen) = body.copy_counted().unwrap();
        let other =
            Body::from_kernel(primitives::create_box(&mut k, Vec3::ZERO, 1.0, 1.0, 1.0).unwrap());
        assert_eq!(
            expecting_unchanged(&body, expected, || body.take_from_unchanged(&other, seen)),
            Err(Error::ChangedMeanwhile)
        );
        assert_eq!(body.lock().face_list().len(), 6);

        // on the body as expected: kept, and nothing more is expected after the first kept edit
        let now = body.edits_now();
        let r: Result<()> = expecting_unchanged(&body, now, || {
            with_body("first", &body, |_, _| Ok(()))?;
            with_body("second", &body, |_, _| Ok(()))
        });
        assert_eq!(r, Ok(()));
    }

    /// The faces of `b` without their UV trims.
    fn lacking(b: &Brep) -> usize {
        b.face_list()
            .iter()
            .filter(|&&f| !face_uv_curves_present(b, f).unwrap())
            .count()
    }

    /// The trims `b` lacks, counted as the builds that give a copy of it its missing trims.
    fn missing_builds(k: &Kernel, b: &Brep) -> u64 {
        let mut copy = b.clone_standing_for_self().unwrap();
        let before = k.work_counters.uv_trim_builds();
        create_missing_uv_trim_curves(k, &mut copy).unwrap();
        k.work_counters.uv_trim_builds() - before
    }

    /// One proof of `b` ([`prove_naming`]), which must hold, with the UV trims it built and the
    /// certified trim bounds it computed.
    fn proved(k: &mut Kernel, b: &mut Brep) -> (u64, u64) {
        let w = |k: &Kernel| {
            (
                k.work_counters.uv_trim_builds(),
                k.work_counters.trim_deviation_bounds(),
            )
        };
        let before = w(k);
        assert_eq!(prove_naming(k, b).unwrap().err(), None);
        let after = w(k);
        (after.0 - before.0, after.1 - before.1)
    }

    /// #21105: the proof of a body that lacks UV trims gives it its trims once, before its
    /// validity check, so the check runs on the body: the first proof builds each missing trim
    /// once, and a repeat proof builds none and computes no trim bound. For a boolean's result,
    /// and for the same body read from its record with no use's pcurve
    /// (`to_kernel_with_bare_uses`: a record's pcurves become the body's trims, a bare use has
    /// none).
    #[test]
    fn a_proof_builds_each_missing_trim_once() {
        let mut k = Kernel::default();
        let result = united(&mut k);
        let (record, _) =
            to_record(&mut k, &mut result.clone_standing_for_self().unwrap()).unwrap();
        let mut bare = Vec::new();
        for (f, face) in record.faces.iter().enumerate() {
            for (l, lp) in face.loops.iter().enumerate() {
                if let solidcore_record::brep::Loop::Edges { edges } = lp {
                    for p in 0..edges.len() {
                        let at = |i: usize| u32::try_from(i).unwrap();
                        bare.push((at(f), at(l), at(p)));
                    }
                }
            }
        }
        let (read, _) =
            solidcore_convert::brep::to_kernel_with_bare_uses(&mut k, &record, true, &bare)
                .unwrap();
        for (name, mut b) in [("boolean", result), ("record", read)] {
            assert!(lacking(&b) > 0, "{name}: the body already has every trim");
            let needed = missing_builds(&k, &b);
            assert!(needed > 0, "{name}");
            let (builds, _) = proved(&mut k, &mut b);
            assert_eq!(builds, needed, "{name}: the first proof's trim builds");
            assert_eq!(lacking(&b), 0, "{name}: the proof left faces without trims");
            assert_eq!(proved(&mut k, &mut b), (0, 0), "{name}: the repeat proof");
        }
    }

    /// #24499: a ray fire keeps the B-rep cache it made beside the body for the next, also when
    /// its solve prepared the union's missing UV trims; the rays fired over the kept cache answer
    /// as each fired at a fresh union of its own (no trims, no kept cache), again on a second
    /// pass; and any other mutable access drops the kept cache, as it drops the proof.
    #[test]
    fn a_ray_fire_keeps_its_search_structure_until_the_body_changes() {
        let mut k = Kernel::default();
        let body = Body::new(united(&mut k));
        assert!(
            lacking(&body.lock()) > 0,
            "the union already has every trim"
        );
        assert!(!body.keeps_rays());
        let order = body.own_order();
        let rays = [
            ([3.0, 4.0, 20.0], [0.0, 0.0, -1.0]),
            ([12.0, 5.0, 20.0], [0.0, 0.0, -1.0]),
            ([30.0, 5.0, 5.0], [-1.0, 0.0, 0.0]),
            ([-20.0, 5.0, 5.0], [1.0, 0.0, 0.0]),
            ([50.0, 50.0, 20.0], [0.0, 0.0, -1.0]),
        ];
        let kept = body.fire_rays(&order, &rays).unwrap();
        assert!(body.keeps_rays());
        assert!(
            kept.iter().filter(|r| matches!(r, Ok(Some(_)))).count() >= 4,
            "{kept:?}"
        );
        let fresh: Vec<_> = rays
            .iter()
            .map(|&(o, d)| {
                let one = Body::new(united(&mut k));
                let one_order = one.own_order();
                one.fire_ray(&one_order, o, d)
            })
            .collect();
        assert_eq!(kept, fresh);
        assert_eq!(body.fire_rays(&order, &rays).unwrap(), kept);
        assert!(body.keeps_rays());
        {
            let mut g = body.lock();
            let _: &mut Brep = &mut g;
        }
        assert!(!body.keeps_rays(), "a mutable access drops the kept cache");
        assert_eq!(body.fire_rays(&order, &rays).unwrap(), kept);
    }

    /// The ray [`warmed_union`] fires: down onto the union's top, away from its edges.
    const ONTO_TOP: ([f64; 3], [f64; 3]) = ([3.0, 4.0, 20.0], [0.0, 0.0, -1.0]);

    /// The union ([`united`]) with [`ONTO_TOP`] fired at it twice: the first ray makes the trims
    /// and caches its solve needs, the second walks the search structure and face caches the
    /// body kept for it. The body, its order and the ray's hit.
    fn warmed_union(k: &mut Kernel) -> (Body, Order, Option<crate::RayHit>) {
        let (o, d) = ONTO_TOP;
        let body = Body::new(united(k));
        let order = body.own_order();
        let hit = body.fire_ray(&order, o, d).unwrap();
        assert!(hit.is_some(), "the ray missed the union");
        assert_eq!(body.fire_ray(&order, o, d).unwrap(), hit);
        assert!(body.kept_rays_fit(), "the kept structure is stale");
        (body, order, hit)
    }

    /// `write` made to `body` between a copy counted ([`Body::copy_counted`]) and the install of
    /// `other`, a result built on that copy: `write` wrote to the B-rep and counted as a change,
    /// and the install is refused, both bodies as they were.
    fn refused_after(name: &str, body: &Body, write: impl FnOnce(&Body), other: &Body) {
        let (stamp, edits) = (body.stamp(), body.edits_now());
        let (_, seen) = body.copy_counted().unwrap();
        write(body);
        assert_ne!(body.stamp(), stamp, "{name}: nothing was written");
        assert_ne!(body.edits_now(), edits, "{name}: not counted");
        let (ours, theirs) = (body.counts().unwrap(), other.counts().unwrap());
        assert!(
            body.take_from_unchanged(other, seen) == Err(Error::ChangedMeanwhile),
            "{name}: installed over the write"
        );
        assert_eq!(body.counts().unwrap(), ours, "{name}");
        assert_eq!(other.counts().unwrap(), theirs, "{name}");
    }

    /// A warm ray (over the search structure and face caches the body keeps, onto a face away
    /// from its edges; `fire_ray` and `face_hit_by_ray`, which share them) writes nothing, and
    /// fired again and again leaves the body's count of changes as it was: a result built on a
    /// copy counted before the rays is installed, and a retry expecting the body as its attempt
    /// left it keeps its edit. Each such ray counted as an edit before, so a blend built on a
    /// copy, or retried, answered `ChangedMeanwhile` to a pick's read.
    #[test]
    fn a_warm_ray_that_writes_nothing_is_no_change_of_the_body() {
        let mut k = Kernel::default();
        let (o, d) = ONTO_TOP;
        let (body, order, hit) = warmed_union(&mut k);
        let face_hit = body.face_hit_by_ray(&order, o, d).unwrap();
        assert!(face_hit.is_some(), "the face pick missed the union");
        for _ in 0..2 {
            assert_eq!(body.fire_ray(&order, o, d).unwrap(), hit);
            assert_eq!(body.face_hit_by_ray(&order, o, d).unwrap(), face_hit);
        }
        assert!(body.kept_rays_fit(), "the kept structure is stale");
        let (stamp, edits) = (body.stamp(), body.edits_now());
        let (_, seen) = body.copy_counted().unwrap();
        for _ in 0..3 {
            assert_eq!(body.fire_ray(&order, o, d).unwrap(), hit);
            assert_eq!(body.face_hit_by_ray(&order, o, d).unwrap(), face_hit);
        }
        assert_eq!(body.stamp(), stamp, "a warm ray wrote to the body");
        assert_eq!(body.edits_now(), edits, "a warm ray counted");
        assert!(body.kept_rays_fit(), "the kept structure went stale");
        let built =
            Body::from_kernel(primitives::create_box(&mut k, Vec3::ZERO, 1.0, 1.0, 1.0).unwrap());
        assert!(
            body.take_from_unchanged(&built, seen).is_ok(),
            "warm rays refused the result"
        );
        assert_eq!(body.counts().unwrap(), [6, 12, 8]);
        assert!(!body.keeps_rays(), "the result kept the old rays");

        // a retry expecting the body as its attempt left it, warm rays fired in between
        let (body, order, hit) = warmed_union(&mut k);
        let expected = body.edits_now();
        for _ in 0..3 {
            assert_eq!(body.fire_ray(&order, o, d).unwrap(), hit);
        }
        let r: Result<()> = expecting_unchanged(&body, expected, || {
            with_body("the retry", &body, |_, _| Ok(()))
        });
        assert_eq!(r, Ok(()), "warm rays made the retry stale");
        assert_ne!(body.edits_now(), expected, "the retry was not kept");
    }

    /// A ray whose solve writes still counts as a change of the body, as any edit does: a result
    /// built on a copy counted before it is refused, both bodies as they were. The first ray at
    /// a box stripped of its UV trims makes the trims of the faces it reads. Through the ray
    /// guard (`with_body_rays`, which `fire_ray` fires through), the union's missing trims
    /// made by the lazy edit a ray's solve makes (`BrepEdit::edit`, then
    /// `create_missing_uv_trim_curves`) count once. The control: a move.
    #[test]
    fn a_ray_that_writes_still_counts_as_a_change_of_the_body() {
        let mut k = Kernel::default();
        let (o, d) = ONTO_TOP;
        let fire = |b: &Body| {
            let hit = b.fire_ray(&b.own_order(), o, d);
            assert!(matches!(hit, Ok(Some(_))), "{hit:?}");
        };
        let other = Body::new(united(&mut k));
        let mut bare = primitives::create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let uses: Vec<_> = bare.edgeuses().ids().collect();
        for eu in uses {
            bare.edgeuse_mut(eu).unwrap().uv_trim_curve = None;
        }
        refused_after("stripped box", &Body::new(bare), fire, &other);
        let trims_made = |b: &Body| {
            let edits = b.edits_now();
            let trims = RayState::of(&b.lock()).trims;
            let made = crate::session::with_body_rays("trims_made", b, |k, mut br, _| {
                give_missing_trims(k, br.edit()?)
            });
            assert_eq!(made, Ok(()), "the trims made");
            assert_eq!(b.edits_now(), edits + 1, "the trims: not counted once");
            assert!(RayState::of(&b.lock()).trims > trims, "no trim was made");
        };
        let body = Body::new(united(&mut k));
        assert!(
            lacking(&body.lock()) > 0,
            "the union already has every trim"
        );
        refused_after(
            "union, its trims made through the ray guard",
            &body,
            trims_made,
            &other,
        );
        let shift = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [5.0, 0.0, 0.0, 1.0],
        ];
        let move_it = |b: &Body| b.transform(&shift).unwrap();
        refused_after("move", &body, move_it, &other);
    }

    /// A record export of a body that has every trim makes none and writes nothing (its stamp
    /// unmoved), so it is no change of the body: a retry expecting the body as its attempt left
    /// it keeps its edit past an export, and a result built on a copy counted before exports is
    /// installed. Each export counted as an edit before ([`BodyGuard::for_proof`]), so a blend
    /// built on a copy, or retried, answered `ChangedMeanwhile` to it. Control: the union's first
    /// export, which makes its missing trims, still counts and refuses such a result.
    #[test]
    fn a_record_export_that_writes_nothing_is_no_change_of_the_body() {
        let mut k = Kernel::default();
        let body = Body::new(united(&mut k));
        assert!(
            lacking(&body.lock()) > 0,
            "the union already has every trim"
        );
        let other = make_box([0.0; 3], [1.0; 3]).unwrap();
        let export = |b: &Body| {
            b.to_record().unwrap();
        };
        refused_after("the export making the trims", &body, export, &other);
        assert_eq!(lacking(&body.lock()), 0, "the export left trims missing");

        let expected = body.edits_now();
        let exported = body.to_record().unwrap();
        let r: Result<()> = expecting_unchanged(&body, expected, || {
            with_body("the retry", &body, |_, _| Ok(()))
        });
        assert_eq!(r, Ok(()), "an export made the retry stale");
        assert_ne!(body.edits_now(), expected, "the retry was not kept");

        let (stamp, edits) = (body.stamp(), body.edits_now());
        let (_, seen) = body.copy_counted().unwrap();
        for _ in 0..2 {
            assert_eq!(body.to_record().unwrap(), exported, "the export changed");
        }
        assert_eq!(body.stamp(), stamp, "an export wrote to the body");
        assert_eq!(body.edits_now(), edits, "an export counted");
        assert!(
            body.take_from_unchanged(&other, seen).is_ok(),
            "an export refused the result"
        );
        assert_eq!(body.counts().unwrap(), [6, 12, 8]);
    }

    /// Every write a kept edit leaves through the proof guard ([`with_body_proof`]) still counts
    /// as a change of the body: a write the edit put back itself (a snapshot restored), the B-rep
    /// swapped for its own copy (the same content, another value), the B-rep taken out (the body
    /// left empty), a move. Each refuses a result built on a copy counted before it. An edit
    /// refused after its move is put back with the count as it was, as [`with_body`]'s is: the
    /// result is installed then.
    #[test]
    fn the_proof_guard_counts_every_write_a_kept_edit_leaves() {
        type Write = fn(&mut Kernel, &mut Brep) -> solidcore::Result<()>;
        const SHIFT: [[f64; 4]; 4] = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [5.0, 0.0, 0.0, 1.0],
        ];
        fn put_back(_: &mut Kernel, b: &mut Brep) -> solidcore::Result<()> {
            let saved = b.snapshot()?;
            b.set_tolerance(1e-3);
            b.restore(saved);
            Ok(())
        }
        fn swapped(_: &mut Kernel, b: &mut Brep) -> solidcore::Result<()> {
            let mut copy = b.clone_standing_for_self()?;
            std::mem::swap(b, &mut copy);
            Ok(())
        }
        fn moved(k: &mut Kernel, b: &mut Brep) -> solidcore::Result<()> {
            transform_matrix(k, b, &SHIFT, true)
        }
        fn points(b: &Body) -> Vec<Vec3> {
            b.lock().vertices().iter().map(|(_, v)| v.point).collect()
        }
        let writes: [(&'static str, Write); 4] = [
            ("a write put back", put_back),
            ("swapped for its copy", swapped),
            ("taken out", |_, b| {
                drop(std::mem::take(b));
                Ok(())
            }),
            ("moved", moved),
        ];
        let other = make_box([0.0; 3], [1.0; 3]).unwrap();
        for (name, write) in writes {
            let body = make_box([0.0; 3], [10.0; 3]).unwrap();
            let edit = |b: &Body| {
                let r: Result<()> = with_body_proof(name, b, |k, br, _, _| write(k, br));
                assert_eq!(r, Ok(()), "{name}");
            };
            refused_after(name, &body, edit, &other);
        }

        let body = make_box([0.0; 3], [10.0; 3]).unwrap();
        let (at, edits) = (points(&body), body.edits_now());
        let (_, seen) = body.copy_counted().unwrap();
        let r: Result<()> = with_body_proof("moved, then refused", &body, |k, b, _, _| {
            transform_matrix(k, b, &SHIFT, true)?;
            Err(SolidError::invalid_input("test", "refused"))
        });
        assert!(r.is_err(), "{r:?}");
        assert_eq!(points(&body), at, "the move was kept");
        assert_eq!(body.edits_now(), edits, "rolled back: the count as it was");
        assert!(body.take_from_unchanged(&other, seen).is_ok());
        assert_eq!(body.counts().unwrap(), [6, 12, 8]);
    }

    /// An exceptional exit from the proof guard's access ([`BodyGuard::for_proof`]) stays
    /// counted, written or not, as a ray fire's does: the guard cannot tell what a panicking edit
    /// left, so a result built on a copy counted before it is refused.
    #[test]
    fn a_proof_access_that_panics_stays_counted() {
        let body = make_box([0.0; 3], [10.0; 3]).unwrap();
        let other = make_box([0.0; 3], [1.0; 3]).unwrap();
        let (stamp, edits) = (body.stamp(), body.edits_now());
        let (_, seen) = body.copy_counted().unwrap();
        let exited = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            body.lock().for_proof::<()>(|_, _| panic!("an exit"));
        }));
        assert!(exited.is_err());
        assert_eq!(body.stamp(), stamp, "the exit wrote to the body");
        assert_ne!(body.edits_now(), edits, "the exit was not counted");
        assert!(
            body.take_from_unchanged(&other, seen) == Err(Error::ChangedMeanwhile),
            "installed past the exit"
        );
        assert_eq!(other.counts().unwrap(), [6, 12, 8]);
    }

    /// #24499: the state a kept ray cache is checked against moves when a UV trim is made
    /// (`create_missing_uv_trim_curves`, as a ray's solve makes the trims it needs) and when an
    /// edge's or a vertex's tolerance is raised (as attaching a trim may raise them), and stays
    /// while nothing changes.
    #[test]
    fn the_ray_state_moves_with_a_trim_made_or_a_tolerance_raised() {
        let mut k = Kernel::default();
        let mut b = united(&mut k);
        assert!(lacking(&b) > 0, "the union already has every trim");
        let bare = RayState::of(&b);
        assert_eq!(RayState::of(&b), bare);
        give_missing_trims(&k, &mut b).unwrap();
        let trimmed = RayState::of(&b);
        assert!(trimmed.trims > bare.trims, "{} trims", trimmed.trims);
        assert_ne!(trimmed, bare);
        let e = b.edges().ids().next().unwrap();
        b.edge_mut(e).unwrap().tolerance += 1e-3;
        let raised = RayState::of(&b);
        assert_ne!(raised, trimmed, "an edge's tolerance raised");
        let v = b.vertices().ids().next().unwrap();
        b.vertex_mut(v).unwrap().tolerance += 1e-3;
        assert_ne!(RayState::of(&b), raised, "a vertex's tolerance raised");
    }

    /// #24499: each ray fired over the cache the body keeps answers as the same ray fired at a
    /// copy of the body as it stands just before it, which makes its own cache (as every ray
    /// fire did before the cache was kept), while the rays' solves make the union's missing UV
    /// trims; after a second pass, which needs no new trim, the kept cache fits the body, so
    /// the rays after it walk it again.
    #[test]
    fn a_kept_ray_cache_answers_as_one_made_for_the_body_as_it_stands() {
        let mut k = Kernel::default();
        let body = Body::new(united(&mut k));
        let order = body.own_order();
        let rays = [
            ([3.0, 4.0, 20.0], [0.0, 0.0, -1.0]),
            ([12.0, 5.0, 20.0], [0.0, 0.0, -1.0]),
            ([10.0, 9.0, 20.0], [0.0, 0.0, -1.0]),
            ([30.0, 5.0, 5.0], [-1.0, 0.0, 0.0]),
            ([14.0, -20.0, 10.0], [0.0, 1.0, 0.0]),
            ([-20.0, 5.0, 5.0], [1.0, 0.0, 0.0]),
        ];
        for pass in 0..2 {
            for &(o, d) in &rays {
                let now = body.lock().clone_standing_for_self().unwrap();
                let fresh = Body::new(now);
                let fresh_order = fresh.own_order();
                assert_eq!(
                    body.fire_ray(&order, o, d),
                    fresh.fire_ray(&fresh_order, o, d),
                    "pass {pass}, ray from {o:?}"
                );
            }
        }
        assert!(body.kept_rays_fit(), "the second pass changed the body");
    }

    /// A plate 60 x 20 x 8 with `holes` blind holes of radius 2 and depth 5 along x, 8 apart,
    /// cut into its top: the many-faced body a hole callout fires its rays at.
    fn holed_plate(k: &mut Kernel, holes: usize) -> Brep {
        let mut plate = primitives::create_box(k, Vec3::ZERO, 60.0, 20.0, 8.0).unwrap();
        for i in 0..holes {
            let at = Vec3::new(6.0 + 8.0 * i as f64, 10.0, 3.0);
            let hole = primitives::create_cylinder(k, at, 2.0, 6.0).unwrap();
            plate = solidcore::boolean::api_brep::boolean_difference(k, plate, hole).unwrap();
        }
        plate
    }

    /// A ray over the B-rep lent copy on write ([`Brep::with_rollback_on_write`], as
    /// `face_hit_by_ray` lends it) answers as the same ray over the B-rep snapshotted first
    /// ([`Brep::with_rollback`], before #28100's follow-up), and leaves the B-rep exactly as
    /// that one does, kept and refused: on a box, the union whose rays make trims, a plate
    /// with seven blind holes, and the box and the plate with every UV trim dropped (each
    /// ray's solve makes trims, attaching each may raise tolerances and fill gap caches). Once
    /// the trims a ray reads are made, a kept ray writes nothing (no snapshot is taken) on the
    /// box, the union and the plate, one along a face too: its coincident stretch is
    /// classified by `point_3d_classify`, which reuses the face's trimmed cache its surface
    /// keeps without a write. (On the stripped bodies rays still write on the second pass:
    /// answered and put back the same, only not cheaper.)
    /// The same for the whole ray fire `fire_ray` runs (`ray_fire_kept`: the solve, the tie
    /// on a shared edge and the start point's region by `local_curve_sector`), where a kept
    /// ray that meets a face away from its edges writes nothing either; one that meets an
    /// edge or a vertex sectors it radially, which may write.
    #[test]
    fn a_ray_lent_copy_on_write_answers_and_leaves_the_body_as_one_snapshotted_first() {
        use solidcore::query::brep::{BrepQuery, Ray};
        use solidcore::topology::BrepEdit;
        // origin, direction, whether the ray lies along a face
        type Rays = Vec<([f64; 3], [f64; 3], bool)>;
        fn stripped(mut b: Brep) -> Brep {
            let uses: Vec<_> = b.edgeuses().ids().collect();
            for eu in uses {
                b.edgeuse_mut(eu).unwrap().uv_trim_curve = None;
            }
            b
        }
        // the B-rep's value, its caches left out (a snapshot's start empty)
        fn value(b: &Brep) -> String {
            format!("{:?}", b.snapshot().unwrap())
        }
        fn fire(
            k: &Kernel,
            mut b: BrepEdit<'_>,
            slot: &mut Option<RayCache>,
            ray: Ray,
        ) -> solidcore::Result<(Option<String>, bool)> {
            let query = BrepQuery::of_brep(&b);
            let (cache, faces) =
                RayCache::kept_with_faces(slot, k, &b, query.effective_identity().keys)?;
            let hit = query.first_face_hit_in(k, &mut b, cache, faces, ray)?;
            Ok((hit.map(|h| format!("{h:?}")), b.wrote()))
        }
        // the whole ray fire, as `fire_ray` runs it; and whether it met a face
        fn fire_all(
            k: &Kernel,
            mut b: BrepEdit<'_>,
            slot: &mut Option<RayCache>,
            ray: Ray,
        ) -> solidcore::Result<(Option<String>, bool)> {
            use solidcore::geom::tol::{brep_zone_tol_3d, SmallTopoType};
            use solidcore::intersect::point_class::PointClassType;
            let tol = brep_zone_tol_3d(k, &b, SmallTopoType::NormalSize);
            let query = BrepQuery::of_brep(&b);
            let identity = query.effective_identity();
            let (cache, faces) = RayCache::kept_with_faces(slot, k, &b, identity.keys)?;
            let fired = solidcore::topology::brep::p2::ray_fire_kept(
                k,
                b.reborrow(),
                identity.brep_id,
                cache,
                faces,
                identity.keys,
                identity.owner_of,
                ray.origin(),
                ray.direction(),
                tol,
                None,
            )?;
            let on_face = fired.intersection.point_class() == PointClassType::Face;
            Ok((Some(format!("{fired:?} face {on_face}")), b.wrote()))
        }
        let mut k = Kernel::default();
        let down = [0.0, 0.0, -1.0];
        let box_rays: Rays = vec![
            ([3.0, 4.0, 20.0], down, false),
            ([10.0, 4.0, 20.0], down, true),
            ([0.0, 0.0, 20.0], down, true),
            ([-5.0, 0.0, 10.0], [1.0, 0.0, 0.0], true),
            ([20.0, 20.0, 20.0], [-1.0, -1.0, -1.0], false),
            ([50.0, 50.0, 20.0], down, false),
        ];
        let plate_rays: Rays = (0..7)
            .flat_map(|i| {
                let x = 6.0 + 8.0 * f64::from(i);
                [
                    ([x, 10.0, 20.0], down, false),
                    ([x + 2.0, 10.0, 20.0], down, true),
                    ([x, 10.0, 6.0], [1.0, 0.0, 0.0], false),
                ]
            })
            .chain([([-5.0, 10.0, 4.0], [1.0, 0.0, 0.0], false)])
            .collect();
        let bx = primitives::create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let plate = holed_plate(&mut k, 7);
        let bodies: Vec<(&str, Brep, Rays)> = vec![
            (
                "box",
                bx.clone_standing_for_self().unwrap(),
                box_rays.clone(),
            ),
            (
                "union",
                united(&mut k),
                vec![
                    ([3.0, 4.0, 20.0], down, false),
                    ([12.0, 5.0, 20.0], down, false),
                    ([10.0, 9.0, 20.0], down, true),
                    ([30.0, 5.0, 5.0], [-1.0, 0.0, 0.0], false),
                ],
            ),
            (
                "plate",
                plate.clone_standing_for_self().unwrap(),
                plate_rays.clone(),
            ),
            ("stripped box", stripped(bx), box_rays),
            ("stripped plate", stripped(plate), plate_rays),
        ];
        let mut wrote_some = false;
        let mut wrote_again = Vec::new();
        for (name, brep, rays) in bodies {
            for (all, keep) in [(false, true), (false, false), (true, true), (true, false)] {
                let fire = if all { fire_all } else { fire };
                let mut cow = brep.clone_standing_for_self().unwrap();
                let mut snap = brep.clone_standing_for_self().unwrap();
                assert_eq!(value(&cow), value(&snap), "{name}: two copies differ");
                let start = value(&cow);
                let (mut cow_slot, mut snap_slot) = (None, None);
                for pass in 0..2 {
                    for &(o, d, _along) in &rays {
                        let ray =
                            Ray::new(Vec3::new(o[0], o[1], o[2]), Vec3::new(d[0], d[1], d[2]))
                                .unwrap();
                        let lazy = cow
                            .with_rollback_on_write(|b| fire(&k, b, &mut cow_slot, ray), |_| keep);
                        let first = snap.with_rollback(
                            |b| fire(&k, BrepEdit::new(b), &mut snap_slot, ray),
                            |_| keep,
                        );
                        let at = format!(
                            "{name}, fire_ray {all}, keep {keep}, pass {pass}, ray {o:?} {d:?}"
                        );
                        let wrote = lazy.as_ref().is_ok_and(|r| r.1);
                        wrote_some |= wrote;
                        assert_eq!(
                            lazy.as_ref().map(|r| &r.0).map_err(ToString::to_string),
                            first.as_ref().map(|r| &r.0).map_err(ToString::to_string),
                            "{at}"
                        );
                        assert_eq!(value(&cow), value(&snap), "{at}: the B-reps differ");
                        if !keep {
                            assert_eq!(value(&cow), start, "{at}: not put back");
                        }
                        // (a whole ray fire that meets an edge or a vertex sectors it radially)
                        let off_face = all
                            && lazy.as_ref().is_ok_and(|r| {
                                r.0.as_deref().is_some_and(|h| h.ends_with("face false"))
                            });
                        if keep && pass == 1 && wrote && !off_face && !name.starts_with("stripped")
                        {
                            wrote_again.push(at);
                        }
                    }
                }
            }
        }
        assert!(
            wrote_again.is_empty(),
            "kept rays wrote again: {wrote_again:#?}"
        );
        assert!(
            wrote_some,
            "no ray made a lazy edit: the write path is untested"
        );
    }

    /// A ray whose solve makes trims or raises tolerances keeps the face caches of the faces
    /// whose [`FaceInputs`] it left as they were, and each later ray fire (`fire_ray`'s whole
    /// fire, `ray_fire_kept`) over them answers, and leaves the B-rep, as the same fire over a
    /// copy of the B-rep as it stands just before it with no cache kept (every face cache
    /// built now): on the union and a plate with seven blind holes, with and without their
    /// UV trims. On the stripped bodies faces keep their caches across a change, and the
    /// second pass builds no face cache again, so a ray that meets a face away from its
    /// edges writes nothing then.
    #[test]
    fn face_caches_kept_across_a_trim_on_other_faces_answer_as_caches_built_now() {
        use solidcore::geom::tol::{brep_zone_tol_3d, SmallTopoType};
        use solidcore::intersect::point_class::PointClassType;
        use solidcore::query::brep::BrepQuery;
        use solidcore::topology::BrepEdit;
        fn stripped(mut b: Brep) -> Brep {
            let uses: Vec<_> = b.edgeuses().ids().collect();
            for eu in uses {
                b.edgeuse_mut(eu).unwrap().uv_trim_curve = None;
            }
            b
        }
        // the B-rep's value: of a copy, as the fresh side is one (a copy leaves out the
        // notification identities and progress tag the B-rep has issued)
        fn value(b: &Brep) -> String {
            format!(
                "{:?}",
                b.clone_standing_for_self().unwrap().snapshot().unwrap()
            )
        }
        // the whole ray fire, its answer, whether it met a face, whether it wrote, and how
        // many face caches it found kept across a change of the B-rep's state
        fn fire_all(
            k: &Kernel,
            b: &mut Brep,
            slot: &mut Option<RayCache>,
            o: [f64; 3],
            d: [f64; 3],
        ) -> (String, bool, bool, usize) {
            let changed = slot.as_ref().is_some_and(|c| c.state != RayState::of(b));
            let tol = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
            let query = BrepQuery::of_brep(b);
            let identity = query.effective_identity();
            let (cache, faces) = RayCache::kept_with_faces(slot, k, b, identity.keys).unwrap();
            let retained = if changed { faces.kept_faces().len() } else { 0 };
            let mut edit = BrepEdit::new(b);
            let fired = solidcore::topology::brep::p2::ray_fire_kept(
                k,
                edit.reborrow(),
                identity.brep_id,
                cache,
                faces,
                identity.keys,
                identity.owner_of,
                Vec3::new(o[0], o[1], o[2]),
                Vec3::new(d[0], d[1], d[2]),
                tol,
                None,
            );
            let wrote = edit.wrote();
            let on_face = fired
                .as_ref()
                .is_ok_and(|f| f.intersection.point_class() == PointClassType::Face);
            (
                format!("{:?}", fired.map_err(|e| e.to_string())),
                on_face,
                wrote,
                retained,
            )
        }
        let mut k = Kernel::default();
        let down = [0.0, 0.0, -1.0];
        let plate_rays: Vec<([f64; 3], [f64; 3])> = (0..7)
            .flat_map(|i| {
                let x = 6.0 + 8.0 * f64::from(i);
                [
                    ([x, 10.0, 20.0], down),
                    ([x + 2.0, 10.0, 20.0], down),
                    ([x, 10.0, 6.0], [1.0, 0.0, 0.0]),
                ]
            })
            .chain([([-5.0, 10.0, 4.0], [1.0, 0.0, 0.0])])
            .collect();
        let union_rays = vec![
            ([3.0, 4.0, 20.0], down),
            ([12.0, 5.0, 20.0], down),
            ([10.0, 9.0, 20.0], down),
            ([30.0, 5.0, 5.0], [-1.0, 0.0, 0.0]),
            ([14.0, -20.0, 10.0], [0.0, 1.0, 0.0]),
            ([-20.0, 5.0, 5.0], [1.0, 0.0, 0.0]),
        ];
        let plate = holed_plate(&mut k, 7);
        let union = united(&mut k);
        let bodies = vec![
            (
                "union",
                union.clone_standing_for_self().unwrap(),
                &union_rays,
            ),
            (
                "plate",
                plate.clone_standing_for_self().unwrap(),
                &plate_rays,
            ),
            ("stripped union", stripped(union), &union_rays),
            ("stripped plate", stripped(plate), &plate_rays),
        ];
        let mut wrote_again = Vec::new();
        for (name, mut kept, rays) in bodies {
            let mut slot = None;
            let mut retained = 0;
            for pass in 0..2 {
                for &(o, d) in rays {
                    let mut fresh = kept.clone_standing_for_self().unwrap();
                    let (answer, on_face, wrote, kept_faces) =
                        fire_all(&k, &mut kept, &mut slot, o, d);
                    let (fresh_answer, ..) = fire_all(&k, &mut fresh, &mut None, o, d);
                    let at = format!("{name}, pass {pass}, ray {o:?} {d:?}");
                    assert_eq!(answer, fresh_answer, "{at}");
                    assert_eq!(value(&kept), value(&fresh), "{at}: the B-reps differ");
                    retained += kept_faces;
                    if pass == 1 && on_face && wrote {
                        wrote_again.push(at);
                    }
                }
            }
            if name.starts_with("stripped") {
                assert!(retained > 0, "{name}: no face cache kept across a change");
            }
        }
        assert!(
            wrote_again.is_empty(),
            "rays meeting a face wrote again: {wrote_again:#?}"
        );
    }

    /// The first face a ray meets over the B-rep cache the body keeps for its rays (shared
    /// with `fire_ray`) is the one over a cache made for the body as it stands, on a box, a
    /// sphere, the union whose rays make trims and a plate with seven blind holes: rays
    /// through faces, along the holes' axes onto their floors, through an edge and a corner
    /// (a tie between faces, which goes to the first in the face order), grazing a face, from
    /// inside and missing, on two passes, `fire_ray` fired between them.
    #[test]
    fn a_first_face_hit_over_the_kept_cache_is_one_over_a_cache_made_for_it() {
        type Rays = Vec<([f64; 3], [f64; 3])>;
        let mut k = Kernel::default();
        let down = [0.0, 0.0, -1.0];
        let bodies: Vec<(&str, Brep, Rays)> = vec![
            (
                "box",
                primitives::create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap(),
                vec![
                    ([3.0, 4.0, 20.0], down),
                    ([10.0, 4.0, 20.0], down),
                    ([10.0, 10.0, 20.0], down),
                    ([0.0, 0.0, 20.0], down),
                    ([-5.0, 0.0, 10.0], [1.0, 0.0, 0.0]),
                    ([20.0, 20.0, 20.0], [-1.0, -1.0, -1.0]),
                    ([5.0, 5.0, 5.0], [0.0, 1.0, 0.0]),
                    ([50.0, 50.0, 20.0], down),
                ],
            ),
            (
                "sphere",
                primitives::create_sphere(&mut k, Vec3::ZERO, 5.0).unwrap(),
                vec![
                    ([0.0, 0.0, 20.0], down),
                    ([1.0, 2.0, 20.0], down),
                    ([5.0, 0.0, 20.0], down),
                    ([-20.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
                    ([0.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
                    ([9.0, 9.0, 20.0], down),
                ],
            ),
            (
                "union",
                united(&mut k),
                vec![
                    ([3.0, 4.0, 20.0], down),
                    ([12.0, 5.0, 20.0], down),
                    ([10.0, 9.0, 20.0], down),
                    ([10.0, 1.0, 20.0], down),
                    ([30.0, 5.0, 5.0], [-1.0, 0.0, 0.0]),
                    ([14.0, -20.0, 10.0], [0.0, 1.0, 0.0]),
                    ([-20.0, 5.0, 5.0], [1.0, 0.0, 0.0]),
                ],
            ),
            (
                "plate",
                holed_plate(&mut k, 7),
                (0..7)
                    .flat_map(|i| {
                        let x = 6.0 + 8.0 * f64::from(i);
                        [
                            ([x, 10.0, 20.0], down),
                            ([x + 2.0, 10.0, 20.0], down),
                            ([x, 10.0, 6.0], [1.0, 0.0, 0.0]),
                            ([x, 10.0, 3.0], [0.0, 1.0, 0.0]),
                        ]
                    })
                    .chain([
                        ([60.0, 20.0, 20.0], down),
                        ([-5.0, 10.0, 4.0], [1.0, 0.0, 0.0]),
                    ])
                    .collect(),
            ),
        ];
        for (name, brep, rays) in bodies {
            let body = Body::new(brep);
            let order = body.own_order();
            let mut hits = 0;
            for pass in 0..2 {
                for &(o, d) in &rays {
                    let now = body.lock().clone_standing_for_self().unwrap();
                    let fresh = Body::new(now);
                    let fresh_order = fresh.own_order();
                    let kept = body.face_hit_by_ray(&order, o, d);
                    assert!(body.keeps_rays(), "{name}: the ray left no kept cache");
                    let made = fresh.face_hit_by_ray(&fresh_order, o, d);
                    assert_eq!(
                        kept, made,
                        "{name}, pass {pass}, ray from {o:?} along {d:?}"
                    );
                    hits += usize::from(matches!(kept, Ok(Some(_))));
                }
                // `fire_ray` over the kept B-rep and face caches answers as over a body
                // made as it stands
                let now = body.lock().clone_standing_for_self().unwrap();
                let fresh = Body::new(now);
                let fired = body.fire_rays(&order, &rays).map(|f| format!("{f:?}"));
                let made = fresh
                    .fire_rays(&fresh.own_order(), &rays)
                    .map(|f| format!("{f:?}"));
                assert_eq!(fired, made, "{name}, pass {pass}: fire_rays");
            }
            assert!(
                hits >= rays.len(),
                "{name}: {hits} hits of {} rays",
                rays.len()
            );
        }
    }

    /// A body's content ([`Body::content`]) stands past a kept edit that wrote nothing and
    /// past every session's rollback of a move: [`with_body`] refused and panicking, the proof
    /// guard refused, the ray guard refused ([`crate::session::with_body_rays`], which put its
    /// write back as another value) and a read's edit refused
    /// ([`crate::session::read_else_edit`]). The vertices stay where they were and the body is
    /// not left unfinished; the content's install ([`Body::take_from_same`]) takes the result,
    /// while the count's ([`Body::take_from_unchanged`]) still refuses it.
    #[test]
    fn content_stands_past_a_no_op_and_each_rollback() {
        const SHIFT: [[f64; 4]; 4] = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [5.0, 0.0, 0.0, 1.0],
        ];
        fn refused(k: &mut Kernel, b: &mut Brep) -> solidcore::Result<()> {
            transform_matrix(k, b, &SHIFT, true)?;
            Err(SolidError::invalid_input("test", "refused"))
        }
        fn points(b: &Body) -> Vec<Vec3> {
            b.lock().vertices().iter().map(|(_, v)| v.point).collect()
        }
        type Session = fn(&Body) -> Result<()>;
        let sessions: [(&str, Session); 6] = [
            ("kept, wrote nothing", |b| {
                with_body("kept", b, |_, _| Ok(()))
            }),
            ("refused", |b| with_body("refused", b, refused)),
            ("panicked", |b| {
                with_body("panicked", b, |k, br| {
                    transform_matrix(k, br, &SHIFT, true)?;
                    panic!("on purpose: after a move")
                })
            }),
            ("refused, proof guard", |b| {
                with_body_proof("refused", b, |k, br, _, _| refused(k, br))
            }),
            ("refused, ray guard", |b| {
                crate::session::with_body_rays("refused", b, |k, mut br, _| refused(k, br.edit()?))
            }),
            ("refused, a read's edit", |b| {
                crate::session::read_else_edit("refused", b, |_, _| Ok(None), refused)
            }),
        ];
        let body = make_box([0.0; 3], [10.0; 3]).unwrap();
        let (at, content) = (points(&body), body.content());
        let (_, seen) = body.copy_counted().unwrap();
        for (name, session) in sessions {
            let r = session(&body);
            assert_eq!(r.is_ok(), name.starts_with("kept"), "{name}: {r:?}");
            assert_eq!(points(&body), at, "{name}: the move was kept");
            assert!(!body.is_poisoned(), "{name}: left unfinished");
            assert!(body.content() == content, "{name}: not the content it was");
        }
        let built = make_box([0.0; 3], [1.0; 3]).unwrap();
        assert!(
            body.take_from_unchanged(&built, seen) == Err(Error::ChangedMeanwhile),
            "the count's install"
        );
        assert_eq!(built.counts().unwrap(), [6, 12, 8]);
        assert!(
            body.take_from_same(&built, &content).is_ok(),
            "the content's install"
        );
        assert!((body.volume(1e-8).unwrap() - 1.0).abs() < 1e-6);
        assert!(body.content() != content, "replaced: the content it was");
    }

    /// Controls of [`content_stands_past_a_no_op_and_each_rollback`]: a kept write (a move, a
    /// write the edit put back itself, the B-rep swapped for its copy or taken out, a move
    /// through the ray guard), the B-rep replaced, or a panic that left the body unfinished,
    /// each followed by a kept edit that wrote nothing and a rollback, refuses the content's
    /// install ([`Body::take_from_same`]), both bodies as they were.
    #[test]
    fn content_moves_for_good_past_a_write_a_replacement_or_a_panic() {
        const SHIFT: [[f64; 4]; 4] = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [5.0, 0.0, 0.0, 1.0],
        ];
        fn moved(k: &mut Kernel, b: &mut Brep) -> solidcore::Result<()> {
            transform_matrix(k, b, &SHIFT, true)
        }
        fn refused(k: &mut Kernel, b: &mut Brep) -> solidcore::Result<()> {
            moved(k, b)?;
            Err(SolidError::invalid_input("test", "refused"))
        }
        fn points(b: &Body) -> Vec<Vec3> {
            b.lock().vertices().iter().map(|(_, v)| v.point).collect()
        }
        type Change = fn(&Body);
        let changes: [(&str, Change); 7] = [
            ("moved", |b| with_body("moved", b, moved).unwrap()),
            ("a write put back by the edit", |b| {
                with_body("put back", b, |_, br| {
                    let saved = br.snapshot()?;
                    br.set_tolerance(1e-3);
                    br.restore(saved);
                    Ok(())
                })
                .unwrap();
            }),
            ("swapped for its copy", |b| {
                with_body("swapped", b, |_, br| {
                    let mut copy = br.clone_standing_for_self()?;
                    std::mem::swap(br, &mut copy);
                    Ok(())
                })
                .unwrap();
            }),
            ("taken out", |b| {
                with_body("taken out", b, |_, br| {
                    drop(std::mem::take(br));
                    Ok(())
                })
                .unwrap();
            }),
            ("moved through the ray guard", |b| {
                crate::session::with_body_rays("moved", b, |k, mut br, _| moved(k, br.edit()?))
                    .unwrap();
            }),
            ("replaced", |b| {
                let (copy, seen) = b.copy_counted().unwrap();
                assert!(b.take_from_unchanged(&copy, seen).is_ok());
            }),
            ("left unfinished by a panic", |b| {
                let exited = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let _held = b.lock();
                    panic!("on purpose: while holding the body");
                }));
                assert!(exited.is_err());
            }),
        ];
        for (name, change) in changes {
            let body = make_box([0.0; 3], [10.0; 3]).unwrap();
            let content = body.content();
            change(&body);
            // then a kept edit that wrote nothing and a rollback (refused up front, unfinished)
            let kept: Result<()> = with_body("kept", &body, |_, _| Ok(()));
            assert_eq!(kept.is_ok(), !body.is_poisoned(), "{name}: {kept:?}");
            let again: Result<()> = with_body("refused", &body, refused);
            assert!(again.is_err(), "{name}");
            let other = make_box([0.0; 3], [1.0; 3]).unwrap();
            let (ours, theirs) = (points(&body), points(&other));
            assert!(
                body.take_from_same(&other, &content) == Err(Error::ChangedMeanwhile),
                "{name}: installed over it"
            );
            assert_eq!(points(&body), ours, "{name}");
            assert_eq!(points(&other), theirs, "{name}");
        }
    }

    /// solidcore#3714: `Body::attach` (both initial attachment and replacement) keeps a body's
    /// `Outward` proof, `Template` primitive certificate, and warmed `RayCache`.
    #[test]
    fn attach_keeps_proof_primitive_and_ray_cache() {
        use crate::boolean::boolean_with;
        use crate::provenance::{Carrier, Provenance, FIRST_ID};
        use crate::{make_box, make_cylinder, BooleanOp, Contract};

        #[derive(Clone, Debug, PartialEq)]
        struct KeepTag(u32);
        impl Provenance for KeepTag {
            const ID: u64 = FIRST_ID + 102;
            fn split(&self, c: Option<&Self>) -> Option<Self> {
                Some(c.cloned().unwrap_or_else(|| self.clone()))
            }
            fn merge(&self, r: Option<&Self>) -> Option<Self> {
                Some(r.cloned().unwrap_or_else(|| self.clone()))
            }
            fn coincident(&self, o: Option<&Self>) -> Option<Self> {
                Some(o.cloned().unwrap_or_else(|| self.clone()))
            }
        }

        // Primitive keeps its Template across attach + replace.
        let box_body = make_box([0.0; 3], [20.0, 20.0, 10.0]).unwrap();
        assert!(box_body.lock().proof().primitive.is_some());
        let (_, box_order) = box_body.to_record().unwrap();
        box_body
            .attach(&box_order, vec![(Carrier::Face(0), KeepTag(1))])
            .unwrap();
        assert!(
            box_body.lock().proof().primitive.is_some(),
            "initial attach dropped primitive template"
        );
        box_body
            .attach(&box_order, vec![(Carrier::Face(0), KeepTag(2))])
            .unwrap();
        assert!(
            box_body.lock().proof().primitive.is_some(),
            "replacing attach dropped primitive template"
        );

        // Proved cut keeps its Outward proof across attach + replace.
        let cyl = make_cylinder([10.0, 10.0, -1.0], 2.0, 12.0).unwrap();
        let cut_body = boolean_with(box_body, cyl, BooleanOp::Subtract, Contract::Proved)
            .unwrap()
            .unwrap();
        assert!(cut_body.lock().proof().outward.is_some());
        let (_, cut_order) = cut_body.to_record().unwrap();
        cut_body
            .attach(&cut_order, vec![(Carrier::Face(0), KeepTag(10))])
            .unwrap();
        assert!(
            cut_body.lock().proof().outward.is_some(),
            "initial attach dropped Outward proof"
        );
        cut_body
            .attach(&cut_order, vec![(Carrier::Face(0), KeepTag(20))])
            .unwrap();
        assert!(
            cut_body.lock().proof().outward.is_some(),
            "replacing attach dropped Outward proof"
        );

        // Warmed RayCache stays intact across attach + replace and gives identical hits.
        let mut k = Kernel::default();
        let ray_body = Body::new(united(&mut k));
        let ray_order = ray_body.own_order();
        let rays = [
            ([3.0, 4.0, 20.0], [0.0, 0.0, -1.0]),
            ([12.0, 5.0, 20.0], [0.0, 0.0, -1.0]),
        ];
        let before_hits = ray_body.fire_rays(&ray_order, &rays).unwrap();
        assert!(ray_body.keeps_rays());
        ray_body
            .attach(&ray_order, vec![(Carrier::Face(0), KeepTag(30))])
            .unwrap();
        assert!(
            ray_body.keeps_rays(),
            "initial attach dropped warmed RayCache"
        );
        ray_body
            .attach(&ray_order, vec![(Carrier::Face(0), KeepTag(31))])
            .unwrap();
        assert!(
            ray_body.keeps_rays(),
            "replacing attach dropped warmed RayCache"
        );
        assert_eq!(ray_body.fire_rays(&ray_order, &rays).unwrap(), before_hits);
    }

    /// solidcore#3714: face and edge provenance attached to a proved body survives `copy`,
    /// `to_record`, and a subsequent `Contract::Proved` boolean cut.
    #[test]
    fn attach_provenance_survives_copy_to_record_and_proved_cut() {
        use crate::boolean::boolean_with;
        use crate::provenance::{Carrier, Provenance, FIRST_ID};
        use crate::{make_box, make_cylinder, BooleanOp, Contract};

        #[derive(Clone, Debug, PartialEq)]
        struct SurviveTag(u32);
        impl Provenance for SurviveTag {
            const ID: u64 = FIRST_ID + 103;
            fn split(&self, c: Option<&Self>) -> Option<Self> {
                Some(c.cloned().unwrap_or_else(|| self.clone()))
            }
            fn merge(&self, r: Option<&Self>) -> Option<Self> {
                Some(r.cloned().unwrap_or_else(|| self.clone()))
            }
            fn coincident(&self, o: Option<&Self>) -> Option<Self> {
                Some(o.cloned().unwrap_or_else(|| self.clone()))
            }
        }

        let plate = make_box([0.0; 3], [40.0, 20.0, 10.0]).unwrap();
        let d1 = make_cylinder([10.0, 10.0, -1.0], 2.0, 12.0).unwrap();
        let first = boolean_with(plate, d1, BooleanOp::Subtract, Contract::Proved)
            .unwrap()
            .unwrap();
        let (_, order) = first.to_record().unwrap();
        let mut tags = Vec::new();
        for i in 0..order.faces.len() {
            tags.push((Carrier::Face(i), SurviveTag(1000 + i as u32)));
        }
        for i in 0..order.edges.len() {
            tags.push((Carrier::Edge(i), SurviveTag(2000 + i as u32)));
        }
        first.attach(&order, tags).unwrap();
        assert!(first.lock().proof().outward.is_some());

        // Copy and to_record both preserve the proof and every attached tag.
        let copied = first.copy().unwrap();
        assert!(copied.lock().proof().outward.is_some());
        let (_, copied_order) = copied.to_record().unwrap();
        assert!(copied.lock().proof().outward.is_some());
        let carried_before = copied.carried::<SurviveTag>(&copied_order).unwrap();
        assert_eq!(carried_before.faces.len(), order.faces.len());
        assert!(carried_before.faces.iter().all(Option::is_some));
        assert!(carried_before.edges.iter().all(Option::is_some));

        // Proved cut carries face and edge provenance onto the surviving result entities.
        let d2 = make_cylinder([30.0, 10.0, -1.0], 2.0, 12.0).unwrap();
        let second = boolean_with(copied, d2, BooleanOp::Subtract, Contract::Proved)
            .unwrap()
            .unwrap();
        let (_, second_order) = second.to_record().unwrap();
        let carried_after = second.carried::<SurviveTag>(&second_order).unwrap();
        let face_hits = carried_after.faces.iter().filter(|t| t.is_some()).count();
        let edge_hits = carried_after.edges.iter().filter(|t| t.is_some()).count();
        assert!(
            face_hits >= order.faces.len(),
            "expected all original faces to carry tags after cut, got {face_hits}"
        );
        assert!(
            edge_hits >= order.edges.len(),
            "expected original edges to carry tags after cut, got {edge_hits}"
        );
    }

    /// solidcore#3714: `Body::attach` leaves `edits` unchanged for an empty batch, and bumps
    /// `edits` before the first mutation on a non-empty batch so a stale copy from
    /// `copy_counted` cannot overwrite a partially applied batch via `take_from_unchanged`.
    #[test]
    fn attach_edits_counter_tracks_empty_and_partially_failed_batches() {
        use crate::make_box;
        use crate::provenance::{Carrier, Provenance, FIRST_ID};

        #[derive(Clone, Debug, PartialEq)]
        struct EditTag(u32);
        impl Provenance for EditTag {
            const ID: u64 = FIRST_ID + 104;
            fn split(&self, c: Option<&Self>) -> Option<Self> {
                Some(c.cloned().unwrap_or_else(|| self.clone()))
            }
            fn merge(&self, r: Option<&Self>) -> Option<Self> {
                Some(r.cloned().unwrap_or_else(|| self.clone()))
            }
            fn coincident(&self, o: Option<&Self>) -> Option<Self> {
                Some(o.cloned().unwrap_or_else(|| self.clone()))
            }
        }

        let body = make_box([0.0; 3], [10.0, 10.0, 10.0]).unwrap();
        let (_, order) = body.to_record().unwrap();
        let (stale_empty, seen_empty) = body.copy_counted().unwrap();
        body.attach::<EditTag>(&order, Vec::new()).unwrap();
        assert!(
            body.take_from_unchanged(&stale_empty, seen_empty).is_ok(),
            "empty attach should not bump edits"
        );
        assert!(body.lock().proof().primitive.is_some());

        // Build an order whose second face is a FaceId missing from `body`.
        let mut bad_order = order.clone();
        bad_order.faces.push(FaceId::from_index(999_999));
        let (stale, seen) = body.copy_counted().unwrap();
        // A selection made before the attach names the body without its tags.
        let selected = body.content();
        let err = body.attach(
            &bad_order,
            vec![
                (Carrier::Face(0), EditTag(42)),
                (Carrier::Face(order.faces.len()), EditTag(99)),
            ],
        );
        assert!(err.is_err(), "attaching to a missing face must fail");

        // The first item persisted as documented, proof stayed valid, and the stale copy is rejected.
        let carried = body.carried::<EditTag>(&order).unwrap();
        assert_eq!(carried.faces[0], Some(EditTag(42)));
        assert!(
            body.lock().proof().primitive.is_some(),
            "partially failed attach dropped primitive template"
        );
        assert!(
            body.take_from_unchanged(&stale, seen) == Err(Error::ChangedMeanwhile),
            "stale copy overwrote a partially applied attach batch"
        );
        assert!(
            body.take_from_same(&stale, &selected) == Err(Error::ChangedMeanwhile),
            "a selection made before the attach installed its older copy over the tags"
        );
        let carried_after = body.carried::<EditTag>(&order).unwrap();
        assert_eq!(carried_after.faces[0], Some(EditTag(42)));
    }

    /// A non-uniform scale is no similarity, so it covers the trims of a trusted body as it
    /// does any body's: its edges end at the tolerances the same body, not trusted, ends at.
    /// The edges state far less than the rounding of the points moved 8e8 away, so the cover
    /// raises them: a B-rep that only validates, which takes no cover, ends at others.
    #[test]
    fn a_trusted_body_keeps_its_trim_covers_under_a_non_uniform_scale() {
        let mut k = Kernel::default();
        let src =
            Body::from_kernel(primitives::create_cylinder(&mut k, Vec3::ZERO, 4.0, 10.0).unwrap());
        let (rec, _) = src.to_record().unwrap();
        let stretch = [
            [1.2, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 0.5, 0.0],
            [-4.23e8, -6.05e8, 4.46e8, 1.0],
        ];
        let moved = |trusted: bool, validate_only: bool| -> Vec<f64> {
            let (body, _) = Body::from_record(&rec, true).unwrap();
            let mut guard = body.lock();
            for e in guard.edge_list().to_vec() {
                guard.edge_mut(e).unwrap().tolerance = 1.0e-9;
            }
            guard.0.trusted_record = trusted;
            guard.set_validate_only(validate_only);
            drop(guard);
            body.transform(&stretch).unwrap();
            let guard = body.lock();
            assert_eq!(guard.trusted_record(), trusted);
            assert_eq!(guard.validate_only(), validate_only);
            guard
                .edge_list()
                .iter()
                .map(|&e| guard.edge(e).unwrap().tolerance)
                .collect()
        };
        let covered = moved(false, false);
        assert_ne!(covered, moved(false, true), "the scale raised no edge");
        assert_eq!(moved(true, false), covered);
    }

    #[test]
    fn trusted_record_copy_with_order_and_transform_keep_contract() {
        let mut k = Kernel::default();
        let src =
            Body::from_kernel(primitives::create_cylinder(&mut k, Vec3::ZERO, 4.0, 10.0).unwrap());
        let (rec, _) = src.to_record().unwrap();
        let (trusted, order) = Body::from_record(&rec, true).unwrap();
        assert!(trusted.lock().trusted_record());

        let (copied, _) = trusted.copy_with_order(&order).unwrap();
        assert!(copied.lock().trusted_record());
        assert!(!copied.lock().validate_only());

        let edge_tols = |body: &Body| -> Vec<f64> {
            let guard = body.lock();
            guard
                .edge_list()
                .iter()
                .map(|&e| guard.edge(e).unwrap().tolerance)
                .collect()
        };

        // Rigid translation far from the origin keeps edge tolerances bit-for-bit and restores
        // `validate_only` to false.
        let before_tols = edge_tols(&copied);
        assert!(!before_tols.is_empty());
        assert!(before_tols.iter().all(|&t| t > 0.0));
        let before_bits: Vec<u64> = before_tols.iter().map(|t| t.to_bits()).collect();
        let shift = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [1.0e5, -2.0e5, 3.0e5, 1.0],
        ];
        copied.transform(&shift).unwrap();
        assert!(!copied.lock().validate_only());
        let after_bits: Vec<u64> = edge_tols(&copied).iter().map(|t| t.to_bits()).collect();
        assert_eq!(after_bits, before_bits);

        // Non-rigid uniform scale still scales tolerances by the scale factor.
        let scale = [
            [2.0, 0.0, 0.0, 0.0],
            [0.0, 2.0, 0.0, 0.0],
            [0.0, 0.0, 2.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        copied.transform(&scale).unwrap();
        assert!(!copied.lock().validate_only());
        let scaled_tols = edge_tols(&copied);
        assert_eq!(scaled_tols.len(), before_tols.len());
        for (&a, &b) in before_tols.iter().zip(&scaled_tols) {
            assert!(
                (a * 1.99..=a * 2.01).contains(&b),
                "expected 2x scaled tol: {a:e} -> {b:e}"
            );
        }
    }

    #[test]
    fn make_point_round_trips_transforms_bounds_and_measures() {
        use solidcore_record::brep::Shell;

        let p = make_point([3.0, -4.0, 5.0]).unwrap();
        let (rec, order) = p.to_record().unwrap();
        assert!(rec.faces.is_empty());
        assert!(rec.edges.is_empty());
        assert_eq!(rec.vertices.len(), 1);
        assert_eq!(rec.vertices[0].point, [3.0, -4.0, 5.0]);
        assert!(matches!(
            rec.shells.as_slice(),
            [Shell::Vertex { vertex: 0 }]
        ));

        let (lo, hi) = p.bounds().unwrap();
        assert_eq!(lo, [3.0, -4.0, 5.0]);
        assert_eq!(hi, [3.0, -4.0, 5.0]);

        let dist = p.vertex_distance(&order, 0, [6.0, 0.0, 5.0]).unwrap();
        assert!((dist.value - 5.0).abs() < 1e-12, "dist {dist:?}");

        // Round-trip through the record and transform.
        let (rt, _) = Body::from_record(&rec, true).unwrap();
        let shift = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [10.0, 2.0, -5.0, 1.0],
        ];
        rt.transform(&shift).unwrap();
        let (rec2, _) = rt.to_record().unwrap();
        assert_eq!(rec2.vertices[0].point, [13.0, -2.0, 0.0]);
        let (lo2, hi2) = rt.bounds().unwrap();
        assert_eq!(lo2, [13.0, -2.0, 0.0]);
        assert_eq!(hi2, [13.0, -2.0, 0.0]);

        assert_eq!(
            make_point([f64::NAN, 0.0, 0.0]).err(),
            Some(Error::Argument)
        );
        assert_eq!(
            make_point([0.0, f64::INFINITY, 0.0]).err(),
            Some(Error::Argument)
        );
    }

    #[test]
    fn make_wire_builds_open_closed_and_circle_chains_and_refuses_disconnected() {
        use crate::sweep::Curve as SweepCurve;
        use solidcore_record::brep::Shell;

        // Open 2-segment wire.
        let open = make_wire(&[
            SweepCurve::Line {
                start: [0.0, 0.0, 0.0],
                end: [10.0, 0.0, 0.0],
            },
            SweepCurve::Line {
                start: [10.0, 0.0, 0.0],
                end: [10.0, 5.0, 0.0],
            },
        ])
        .unwrap();
        let (rec, order) = open.to_record().unwrap();
        assert!(rec.faces.is_empty());
        assert_eq!(rec.edges.len(), 2);
        assert_eq!(rec.vertices.len(), 3);
        assert!(matches!(
            rec.shells.as_slice(),
            [Shell::Wire { edges }] if edges.len() == 2
        ));
        let (lo, hi) = open.bounds().unwrap();
        assert_eq!(lo, [0.0, 0.0, 0.0]);
        assert_eq!(hi, [10.0, 5.0, 0.0]);
        let closest = open
            .edge_closest_point(&order, 0, [4.0, 3.0, 0.0])
            .unwrap()
            .unwrap();
        assert!((closest.distance - 3.0).abs() < 1e-9, "{closest:?}");

        let (rt, _) = Body::from_record(&rec, true).unwrap();
        let shift = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [1.0, 2.0, 3.0, 1.0],
        ];
        rt.transform(&shift).unwrap();
        let (lo2, hi2) = rt.bounds().unwrap();
        assert_eq!(lo2, [1.0, 2.0, 3.0]);
        assert_eq!(hi2, [11.0, 7.0, 3.0]);

        // Closed 3-segment triangle wire: 3 edges, 3 vertices (closed on start vertex).
        let tri = make_wire(&[
            SweepCurve::Line {
                start: [0.0, 0.0, 0.0],
                end: [6.0, 0.0, 0.0],
            },
            SweepCurve::Line {
                start: [6.0, 0.0, 0.0],
                end: [3.0, 4.0, 0.0],
            },
            SweepCurve::Line {
                start: [3.0, 4.0, 0.0],
                end: [0.0, 0.0, 0.0],
            },
        ])
        .unwrap();
        let (tri_rec, _) = tri.to_record().unwrap();
        assert!(tri_rec.faces.is_empty());
        assert_eq!(tri_rec.edges.len(), 3);
        assert_eq!(tri_rec.vertices.len(), 3);
        let (tri_rt, _) = Body::from_record(&tri_rec, true).unwrap();
        assert_eq!(tri_rt.to_record().unwrap().0.edges.len(), 3);

        // Single closed circle wire: 1 edge, 1 vertex.
        let circle = make_wire(&[SweepCurve::Arc {
            center: [0.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 5.0,
            start: 0.0,
            end: std::f64::consts::TAU,
        }])
        .unwrap();
        let (circ_rec, _) = circle.to_record().unwrap();
        assert!(circ_rec.faces.is_empty());
        assert_eq!(circ_rec.edges.len(), 1);
        assert_eq!(circ_rec.vertices.len(), 1);
        let (clo, chi) = circle.bounds().unwrap();
        assert!((clo[0] + 5.0).abs() < 1e-6 && (chi[0] - 5.0).abs() < 1e-6);

        // Empty, too-short, and disconnected wires are refused with typed errors.
        assert_eq!(make_wire(&[]).err(), Some(Error::Argument));
        let short_single = make_wire(&[SweepCurve::Line {
            start: [0.0, 0.0, 0.0],
            end: [1e-8, 0.0, 0.0],
        }]);
        assert!(
            matches!(short_single, Err(Error::Refused { .. })),
            "expected Refused for too-short single wire edge, got {short_single:?}"
        );
        let short_in_chain = make_wire(&[
            SweepCurve::Line {
                start: [0.0, 0.0, 0.0],
                end: [5.0, 0.0, 0.0],
            },
            SweepCurve::Line {
                start: [5.0, 0.0, 0.0],
                end: [5.0 + 1e-8, 0.0, 0.0],
            },
        ]);
        assert!(
            matches!(short_in_chain, Err(Error::Refused { .. })),
            "expected Refused for too-short segment in wire chain, got {short_in_chain:?}"
        );
        // Near-threshold closed circles: a circle of radius 1.62e-6 has exact circumference
        // 2*pi*1.62e-6 ~= 1.018e-5 > 1e-5 (accepted even though its 5-chord length is < 1e-5),
        // while radius 1.5e-6 has circumference ~= 9.425e-6 <= 1e-5 (refused).
        let near_above = make_wire(&[SweepCurve::Arc {
            center: [0.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 1.62e-6,
            start: 0.0,
            end: std::f64::consts::TAU,
        }])
        .unwrap();
        let (na_rec, _) = near_above.to_record().unwrap();
        assert_eq!(na_rec.edges.len(), 1);
        assert_eq!(na_rec.vertices.len(), 1);
        let near_below = make_wire(&[SweepCurve::Arc {
            center: [0.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 1.5e-6,
            start: 0.0,
            end: std::f64::consts::TAU,
        }]);
        assert!(
            matches!(near_below, Err(Error::Refused { .. })),
            "expected Refused for sub-tolerance closed circle, got {near_below:?}"
        );
        // Length boundary on a line: below tolerance is refused as too short, exact tolerance
        // (inconclusive rounding bracket straddling tol) is refused with the distinct unproved
        // refusal rather than constructing an edge of length == tol, and above tolerance succeeds.
        let tol = 1e-5_f64;
        let line_below = make_wire(&[SweepCurve::Line {
            start: [0.0, 0.0, 0.0],
            end: [0.5 * tol, 0.0, 0.0],
        }]);
        assert!(
            matches!(
                line_below,
                Err(Error::Refused {
                    reason: "wire curve is shorter than tolerance",
                    ..
                })
            ),
            "expected WireCurveTooShort below tolerance, got {line_below:?}"
        );
        let line_exact = make_wire(&[SweepCurve::Line {
            start: [0.0, 0.0, 0.0],
            end: [tol, 0.0, 0.0],
        }]);
        assert!(
            matches!(
                line_exact,
                Err(Error::Refused {
                    reason: "wire curve length could not be proved greater than tolerance",
                    ..
                })
            ),
            "expected WireCurveLengthNotProved at exact tolerance, got {line_exact:?}"
        );
        let line_above = make_wire(&[SweepCurve::Line {
            start: [0.0, 0.0, 0.0],
            end: [2.0 * tol, 0.0, 0.0],
        }])
        .unwrap();
        let (la_rec, _) = line_above.to_record().unwrap();
        assert_eq!(la_rec.edges.len(), 1);
        assert_eq!(la_rec.vertices.len(), 2);
        let gap = make_wire(&[
            SweepCurve::Line {
                start: [0.0, 0.0, 0.0],
                end: [5.0, 0.0, 0.0],
            },
            SweepCurve::Line {
                start: [6.0, 0.0, 0.0],
                end: [10.0, 0.0, 0.0],
            },
        ]);
        assert!(
            matches!(gap, Err(Error::Refused { .. })),
            "expected Refused for disconnected wire, got {gap:?}"
        );

        // Closure boundary on single-curve wires matches multi-curve wires: exact endpoint gap
        // <= tol closes (1 vertex), gap > tol stays open (2 vertices).
        for (label, gap_len, want_vertices) in [
            ("below tol", 0.5 * tol, 1_usize),
            ("equal tol", tol, 1_usize),
            ("above tol", 2.0 * tol, 2_usize),
        ] {
            // Clamped cubic NURBS with exact endpoints [0, 0, 0] and [gap_len, 0, 0].
            let loop_curve = SweepCurve::Nurbs {
                degree: 3,
                points: vec![
                    [0.0, 0.0, 0.0, 1.0],
                    [5.0, 5.0, 0.0, 1.0],
                    [10.0, 0.0, 0.0, 1.0],
                    [gap_len, 0.0, 0.0, 1.0],
                ],
                knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            };
            let w = make_wire(&[loop_curve]).unwrap();
            let (w_rec, _) = w.to_record().unwrap();
            assert_eq!(w_rec.edges.len(), 1, "{label}: edge count");
            assert_eq!(w_rec.vertices.len(), want_vertices, "{label}: vertex count");
        }
    }
}
