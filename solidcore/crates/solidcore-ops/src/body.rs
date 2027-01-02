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
use solidcore::query::api_queries::{brep_is_closed_touching_solids, curve_length_and_midpoint};
use solidcore::query::brep::KeptFaceCaches;
use solidcore::topology::brep::mirror::transform_matrix;
use solidcore::topology::brep::p2::{create_missing_uv_trim_curves, is_manifold_solid};
use solidcore::topology::brep::p3::{brep_copy, brep_copy_mapped};
use solidcore::topology::brep::primitive_outward::{is_outward_primitive, Template};
use solidcore::topology::brep::sheet::turn_over_sheet;
use solidcore::topology::brep::validation::{
    check_brep, edge_of_report_key, BrepCheck, CheckLevel,
};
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
    /// for the next while nothing but ray fires and points asked on a face has had the B-rep
    /// (and used only while the B-rep is in the [`RayState`] it was made from): any other
    /// mutable access drops it, as it drops the proof ([`BodyGuard`]).
    rays: Option<RayCache>,
    /// How many times the B-rep has been open to change: every mutable access counts, whether
    /// or not it changed anything ([`BodyGuard`], [`Body::take_from`]). An operation that
    /// builds its result on a copy reads it with the copy and installs the result only while it
    /// is the same ([`Body::copy_counted`], [`Body::take_from_unchanged`]).
    edits: u64,
    /// The B-rep's write stamps when the body had just been made from its record
    /// ([`Body::from_record_unchecked`]); `None` for a body made another way, a copy among them.
    /// While the B-rep still has them, it is what the record gave ([`Body::copy_as_made`]).
    /// Boxed, as few bodies have them.
    as_made: Option<Box<solidcore::topology::WriteStamps>>,
}

impl Held {
    /// Whether the B-rep is as the body's record gave it: nothing wrote to it since.
    fn is_as_made(&self) -> bool {
        self.as_made
            .as_ref()
            .is_some_and(|made| **made == self.brep.write_stamps())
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
pub(crate) struct Settings {
    tolerances: solidcore::kernel::Tolerances,
    fixes: solidcore::kernel::UpstreamFixes,
    /// The context's stored model size estimate, size ratio and zone tolerance, by their bits.
    context: [u64; 3],
}

impl Settings {
    pub(crate) fn of(k: &Kernel) -> Settings {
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
pub(crate) fn give_missing_trims(k: &Kernel, b: &mut Brep) -> solidcore::Result<()> {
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
        self.0.edits = self.0.edits.wrapping_add(1);
        &mut self.0.brep
    }
}

// Not upstream: a body this thread's next change of it must find as it was, and how
// many times its B-rep had been open to change then (`expecting_unchanged`).
thread_local! {
    static EXPECT_UNCHANGED: std::cell::Cell<Option<(usize, u64)>> =
        const { std::cell::Cell::new(None) };
    /// What [`refusing_ends_elsewhere`] keeps no blend of with an end on another edge's ball.
    static OWN_ENDS_ONLY: std::cell::Cell<Option<OwnEndsOnly>> =
        const { std::cell::Cell::new(None) };
}

/// A body [`refusing_ends_elsewhere`] watches.
#[derive(Clone, Copy)]
struct OwnEndsOnly {
    key: usize,
    /// How many times its B-rep had been open to change when the watch began.
    edits: u64,
    /// Whether a blend of it was refused.
    refused: bool,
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

/// `f`, a blend of `body`, during which a result with an end on another edge's ball
/// ([`solidcore::blend::fillet_executive::session::ends_elsewhere`]) is not kept: the body is put
/// back, the call answers [`Error::ChangedMeanwhile`], and the second answer is true. Then no
/// other change of the body is kept in `f` either: what a retry in it makes of the refusal is not
/// what `f` alone would have built. Only while the body is as it was when it had been open to
/// change `edits` times: once `f` has changed it, all is kept as without this. So is all that has
/// no such end.
pub(crate) fn refusing_ends_elsewhere<T>(
    body: &Body,
    edits: u64,
    f: impl FnOnce() -> T,
) -> (T, bool) {
    let of = OwnEndsOnly {
        key: body_key(body),
        edits,
        refused: false,
    };
    watching_ends(Some(of), f)
}

/// `f`, with nothing refused that [`refusing_ends_elsewhere`] refuses.
pub(crate) fn keeping_ends_elsewhere<T>(f: impl FnOnce() -> T) -> T {
    watching_ends(None, f).0
}

fn watching_ends<T>(of: Option<OwnEndsOnly>, f: impl FnOnce() -> T) -> (T, bool) {
    struct Restore(Option<OwnEndsOnly>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            OWN_ENDS_ONLY.with(|c| c.set(before));
        }
    }
    let _restore = Restore(OWN_ENDS_ONLY.with(|c| c.replace(of)));
    let made =
        solidcore::blend::fillet_executive::session::watching_ends_elsewhere(of.is_some(), f);
    let refused = OWN_ENDS_ONLY.with(|c| c.get().is_some_and(|of| of.refused));
    (made, refused)
}

/// Whether the change of `body` about to be kept, its lock held with the count `edits` from before
/// that change, is one [`refusing_ends_elsewhere`] refuses, noted there if so.
pub(crate) fn refused_for_its_ends(body: &Body, edits: u64) -> bool {
    OWN_ENDS_ONLY.with(|c| {
        let Some(of) = c.get() else {
            return false;
        };
        let refused = of.key == body_key(body)
            && of.edits == edits
            && (of.refused || solidcore::blend::fillet_executive::session::ends_elsewhere());
        if refused {
            c.set(Some(OwnEndsOnly {
                refused: true,
                ..of
            }));
        }
        refused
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

impl Body {
    /// How many times this body's B-rep has been open to change ([`Held::edits`]).
    pub(crate) fn edits_now(&self) -> u64 {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).edits
    }
}

impl BodyGuard<'_> {
    /// How many times the B-rep has been open to change ([`Held::edits`]).
    pub(crate) fn edits(&self) -> u64 {
        self.0.edits
    }

    /// Not upstream: after an edit that was rolled back, the B-rep exactly as it was
    /// when the lock was taken with the count `edits`: the count as it was, so a copy or an
    /// expectation read before the edit still finds the body unchanged. The proof and the kept
    /// ray structure the edit dropped stay dropped.
    pub(crate) fn reset_edits(&mut self, edits: u64) {
        self.0.edits = edits;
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

    /// The B-rep for a ray fire, with the slot of its kept search structure ([`RayCache`]): the
    /// proof and the template dropped, as any mutable access drops them, the kept structure
    /// kept (#24499).
    pub(crate) fn for_rays(&mut self) -> (&mut Brep, &mut Option<RayCache>) {
        let held = &mut *self.0;
        held.outward = None;
        held.primitive = None;
        held.edits = held.edits.wrapping_add(1);
        (&mut held.brep, &mut held.rays)
    }

    /// The B-rep for an edit that takes the body's proof and template with it
    /// ([`crate::session::with_body_proof`]): both taken out (so neither stays beside a B-rep
    /// the edit changes), the kept ray structure dropped, as any mutable access drops them.
    pub(crate) fn take_proof(&mut self) -> (&mut Brep, Proof) {
        let held = &mut *self.0;
        held.rays = None;
        let proof = Proof {
            outward: held.outward.take(),
            primitive: held.primitive.take(),
        };
        (&mut held.brep, proof)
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

    /// Notes the B-rep as it is now as the one the body's record gave ([`Held::as_made`]).
    fn set_as_made(&mut self) {
        self.0.as_made = Some(Box::new(self.0.brep.write_stamps()));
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
        held.edits = held.edits.wrapping_add(1);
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
        BodyStamp(self.lock().write_stamps())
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
            as_made: None,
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
            as_made: None,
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
        held.edits = held.edits.wrapping_add(1);
        (std::mem::replace(&mut held.brep, Brep::new()), proof)
    }

    /// `other`'s B-rep, proof and template put in this body's place (its own dropped), under
    /// one lock: for an operation whose result was built as another body.
    pub(crate) fn take_from(&self, other: &Body) {
        let (brep, proof) = other.take_held();
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        expected_change_kept(self);
        held.brep = brep;
        held.outward = proof.outward;
        held.primitive = proof.primitive;
        held.rays = None;
        held.edits = held.edits.wrapping_add(1);
    }

    /// [`Body::take_from`] only while this body is as [`Body::copy_counted`] found it: nothing
    /// has opened its B-rep to change since `seen`. Checked and installed under one lock, so no
    /// edit can come between. False, both bodies untouched, where something did: the newer
    /// body stays and the result built on the older one is not installed.
    pub(crate) fn take_from_unchanged(&self, other: &Body, seen: u64) -> bool {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if held.edits != seen
            || changed_since_expected(self, held.edits)
            || refused_for_its_ends(self, held.edits)
        {
            return false;
        }
        expected_change_kept(self);
        let (brep, proof) = other.take_held();
        held.brep = brep;
        held.outward = proof.outward;
        held.primitive = proof.primitive;
        held.rays = None;
        held.edits = held.edits.wrapping_add(1);
        true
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
        let (brep, outward, primitive, trusted_record, edits) =
            read_held("SmApiBrepCopy", self, |k, held| {
                Ok(Some((
                    brep_copy(k, held)?,
                    held.0.outward.clone(),
                    held.0.primitive,
                    held.0.trusted_record,
                    held.0.edits,
                )))
            })?
            .ok_or(Error::Exception)?;
        let copy = Body(Mutex::new(Held {
            brep,
            outward,
            primitive,
            trusted_record,
            rays: None,
            edits: 0,
            as_made: None,
        }));
        Ok((copy, edits))
    }

    /// The order of the body's own lists: record face, edge and vertex `i` is the kernel's
    /// `i`th, as the kernel holds them now (no edges split). An operation's result numbers its
    /// entities afresh, so an order is the body's as it is when this is called; picks by point
    /// ([`crate::pick::edges`], [`crate::pick::vertices`]) give indices into these lists.
    #[must_use]
    pub fn own_order(&self) -> Order {
        let g = self.lock();
        Order {
            split_edges: 0,
            faces: g.face_list().to_vec(),
            edges: g.edge_list().to_vec(),
            vertices: g.vertex_list().to_vec(),
        }
    }

    /// A deep copy with `order` mapped to the copy's own entity IDs. The ordering of each
    /// vector is preserved, including an importer's order that differs from the body's lists.
    /// No correspondence by numeric ID or list position is assumed.
    ///
    /// # Errors
    /// Those of [`Self::copy`]; [`Error::Record`] when an entity in `order` has no copy.
    pub fn copy_with_order(&self, order: &Order) -> Result<(Body, Order)> {
        self.copy_counted_with_order(order)
            .map(|(copy, order, _)| (copy, order))
    }

    /// [`Body::copy_with_order`], with how many times this body's B-rep had been open to change
    /// when the copy was made, read under the same lock ([`Body::copy_counted`]).
    ///
    /// # Errors
    /// Those of [`Body::copy_with_order`].
    pub(crate) fn copy_counted_with_order(&self, order: &Order) -> Result<(Body, Order, u64)> {
        self.copy_with_order_where(order, |_| true)?
            .ok_or(Error::Exception)
    }

    /// [`Body::copy_with_order`] of a body made from a record, as the record gave it: `None`
    /// when something was written to its B-rep since (a question that made missing trims and
    /// raised edge tolerances with them, solidcraft#45447), or when it was not made by
    /// [`Body::from_record_unchecked`]. Looked at and copied under one lock.
    ///
    /// # Errors
    /// Those of [`Body::copy_with_order`].
    pub fn copy_as_made(&self, order: &Order) -> Result<Option<(Body, Order)>> {
        let copied = self.copy_with_order_where(order, Held::is_as_made)?;
        Ok(copied.map(|(copy, order, _)| (copy, order)))
    }

    /// [`Body::copy_counted_with_order`] where `wanted` says so of the body, asked under the lock
    /// the copy is made under; else `None`.
    fn copy_with_order_where(
        &self,
        order: &Order,
        wanted: impl FnOnce(&Held) -> bool,
    ) -> Result<Option<(Body, Order, u64)>> {
        let copied = read_held("SmApiBrepCopy", self, |k, held| {
            if !wanted(&held.0) {
                return Ok(Ok(None));
            }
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
            let Some(vertices) = copies_of(&map, &order.vertices, EntityRef::Vertex, |e| match e {
                EntityRef::Vertex(v) => Some(v),
                _ => None,
            }) else {
                return Ok(Err(Error::Record(
                    "copy record order names a vertex without a copy".to_owned(),
                )));
            };
            Ok(Ok(Some((
                copy,
                Order {
                    split_edges: 0,
                    faces,
                    edges,
                    vertices,
                },
                held.0.trusted_record,
                held.0.edits,
            ))))
        })??;
        let Some((copy, order, trusted_record, edits)) = copied else {
            return Ok(None);
        };
        let out = Body::new(copy);
        if trusted_record {
            out.lock().set_trusted_record();
        }
        Ok(Some((out, order, edits)))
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
                // last: a write after it would make the body look written to
                body.lock().set_as_made();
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
    /// which is why the body is edited.
    ///
    /// # Errors
    /// [`Error::Unsupported`] for what the record cannot carry (yet); [`Error::Record`] for
    /// kernel data that does not make a valid record; the kernel's error by its type.
    pub fn to_record(&self) -> Result<(Record, Order)> {
        self.with_record("brep::to_record", |_, record, order| Ok((record, order)))
    }

    /// [`Body::to_record`] of a sheet made only to read a file's trims from
    /// ([`crate::pcurve::KernelTrims`]): the trims it builds raise their edges' tolerances by a
    /// sampled distance, not a proved one ([`Kernel::with_sampled_trim_raise`]).
    ///
    /// # Errors
    /// Those of [`Body::to_record`].
    pub(crate) fn to_record_sampled(&self) -> Result<(Record, Order)> {
        with_body("brep::to_record", self, |k, b| {
            match k.with_sampled_trim_raise(|k| to_record(k, b)) {
                Ok(made) => Ok(Ok(made)),
                Err(Unsupported::Kernel(e)) => Err(e),
                Err(e) => Ok(Err(refused(e))),
            }
        })?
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
    /// What the validity check at level 2 says of the input ([`Expect::with_valid`]).
    input_check: InputCheck,
    /// Who judges that the result passes the check `valid` asks for: the caller's
    /// [`FinishJudge`] where it gave one ([`Expect::judged_by`]), else the level-2 check of
    /// the result.
    judge: Option<FinishJudge>,
}

/// What the validity check at level 2 says of an operation's input ([`Expect::with_valid`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InputCheck {
    /// Nothing: not asked, or not run (an input that is no solid, or one the check cannot be
    /// run on, [`level2`]).
    Unasked,
    /// The input is a solid that passes it, so the result must too.
    Passes,
    /// The input is a solid that fails it: the result is not checked here, and its vertices
    /// cover their gaps to the ends of their edges all the same ([`invalid_as_held`]).
    Fails,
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
                input_check: InputCheck::Unasked,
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
            input_check: InputCheck::Unasked,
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
            input_check: InputCheck::Unasked,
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
                input_check: InputCheck::Unasked,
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
                    input_check: InputCheck::Unasked,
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
    /// passes the validity check at level 2, the result must pass it too ([`finish_under`]);
    /// where the check fails it, that is noted, and the result covers its vertices' gaps to the
    /// ends of their edges ([`invalid_as_held`]).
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
        let input_check = match self.solid.then(|| level2(k, input)).transpose()?.flatten() {
            Some(check) if check.is_valid() => InputCheck::Passes,
            Some(_) => InputCheck::Fails,
            None => InputCheck::Unasked,
        };
        Ok(Expect {
            input_check,
            ..self
        })
    }

    /// [`Expect::with_valid`] of an input whose level-2 check its caller already passed
    /// (`crate::BlendOptions::input_checked`): what `with_valid` gives a passing input.
    pub(crate) fn checked_valid(self) -> Expect {
        Expect {
            input_check: if self.solid {
                InputCheck::Passes
            } else {
                InputCheck::Unasked
            },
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
            input_check: held.input_check,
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
        input_check: InputCheck::Unasked,
        judge: None,
    };

    /// A result of an operation with no solid input (a primitive, a sheet's).
    pub(crate) const FACES: Expect = Expect {
        solid: false,
        touching: false,
        input_check: InputCheck::Unasked,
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
        if let Some((test, at)) = invalid_as_held(k, &mut b, expect)? {
            return Ok(Err((Error::NotSolidBecause(test, at), b)));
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
            Err(test) => return Ok(Err((Error::NotSolidBecause(test, None), b))),
        }
    } else {
        // the topology test failed first, so it is the one named
        return Ok(Err((
            Error::NotSolidBecause(
                if expect.touching {
                    SolidTest::NotClosedSolids
                } else {
                    SolidTest::NotManifold
                },
                None,
            ),
            b,
        )));
    };
    if let Some((test, at)) = invalid_as_held(k, &mut b, expect)? {
        return Ok(Err((Error::NotSolidBecause(test, at), b)));
    }
    Ok(Ok((b, Some(outward))))
}

/// The validity check of `b` at level 2, or `None` where it cannot be run: `b` records no
/// naming scheme, or a test it reaches is not ported (as [`Body::check`] refuses those,
/// ops' check of a body).
///
/// # Errors
/// The kernel's other errors from the check, a cancellation among them.
pub(crate) fn level2(k: &mut Kernel, b: &mut Brep) -> solidcore::Result<Option<BrepCheck>> {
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
/// a check, never refuse a result the check passes. Two results it fails are not taken
/// all the same: a blend at a size a refusal would name, and one built only with a seam turned
/// after the blend was refused (solidcraft#43145).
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
                    crate::session::with_thread_fixes(Some(fixes), || {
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

/// The test a result fails, with the point of [`failing_edge_point`].
type FailedTest = (SolidTest, Option<[f64; 3]>);

/// Where `expect` holds the result to its input's validity ([`Expect::with_valid`]), the test
/// of the level-2 check that `b` fails: [`SolidTest::PointersInvalid`] where the pointer check
/// fails (and `AssertValid` does not run), else [`SolidTest::Invalid`]. `None` where `b`
/// passes, where the check cannot be run on it ([`level2`]), or where nothing is asked. With
/// a judge ([`Expect::judged_by`]), a result it passes passes without the check.
///
/// A result that fails has its vertices cover their gaps to the ends of the edges they bound
/// where each edge ends at its vertex within their two tolerances
/// ([`cover_vertex_edge_gaps`](solidcore::topology::brep::validation::cover_vertex_edge_gaps)),
/// and is checked again: a blend that cuts back an edge whose curve lies off its faces (an
/// imported one, its tolerance raised over the file's gap) puts its new vertex on the faces,
/// off that curve by the edge's own gap there. A result that passes keeps its tolerances, and
/// so does the result of a blend's first try that left a corner or a trace short: refused, it
/// is tried again with them grown and closed, as before
/// ([`first_try_left_short`](crate::blend::first_try_left_short)). The result of an input
/// that already fails the check ([`Expect::with_valid`]) is not checked here and covers its
/// gaps all the same: what holds it is the application's check, which refuses a failure its
/// input does not have.
///
/// # Errors
/// The kernel's, from the check, the judge's copy and the gap measurement.
fn invalid_as_held(
    k: &mut Kernel,
    b: &mut Brep,
    expect: Expect,
) -> solidcore::Result<Option<FailedTest>> {
    match expect.input_check {
        InputCheck::Passes => {}
        InputCheck::Fails => {
            solidcore::topology::brep::validation::cover_vertex_edge_gaps(k, b)?;
            return Ok(None);
        }
        InputCheck::Unasked => return Ok(None),
    }
    let mut failed = held_check(k, b, expect)?;
    if failed.is_some()
        && !crate::blend::first_try_left_short(k)
        && solidcore::topology::brep::validation::cover_vertex_edge_gaps(k, b)?
    {
        failed = held_check(k, b, expect)?;
    }
    Ok(failed.map(|(test, lines)| {
        crate::session::keep_findings(&lines);
        test
    }))
}

/// The check [`invalid_as_held`] holds `b` to, its judge's where it has one: the test it fails,
/// with the check's lines; `None` where it passes or cannot be run.
///
/// # Errors
/// The kernel's, from the check and the judge's copy.
fn held_check(
    k: &mut Kernel,
    b: &mut Brep,
    expect: Expect,
) -> solidcore::Result<Option<(FailedTest, Vec<String>)>> {
    // (only where the check runs on `b`: a body that records no naming scheme passes as before)
    if let Some(judge) = expect.judge.filter(|_| b.naming() != NamingScheme::Unknown) {
        if judged(k, b, judge)? == Some(true) {
            return Ok(None);
        }
    }
    let Some(c) = level2(k, b)? else {
        return Ok(None);
    };
    if c.is_valid() {
        return Ok(None);
    }
    let test = if !c.pointers.is_passed() || c.assert_valid.is_none() {
        SolidTest::PointersInvalid
    } else {
        SolidTest::Invalid
    };
    let at = failing_edge_point(k, b, &c);
    Ok(Some(((test, at), c.lines())))
}

/// The middle of the first edge that `c`, the check of `b`, names in a failure (the edge, one
/// of its uses, or its curve on a face). `None` where no failure names an edge, or its curve has
/// no point there.
fn failing_edge_point(k: &Kernel, b: &Brep, c: &BrepCheck) -> Option<[f64; 3]> {
    let e = c.failures().find_map(|r| {
        [r.owner, r.reporter]
            .into_iter()
            .flatten()
            .find_map(|key| edge_of_report_key(b, key))
    })?;
    let edge = b.edge(e).ok()?;
    let (_, p) = curve_length_and_midpoint(k, edge.curve.as_ref()?, &edge.interval).ok()??;
    Some([p.x, p.y, p.z])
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
    if let Some((test, at)) = invalid_as_held(k, &mut b, expect)? {
        return Ok(Err((Error::NotSolidBecause(test, at), b)));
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

/// The tetrahedron with its corners at `corners`, in either order round.
///
/// # Errors
/// [`Error::Argument`] for a corner that is not finite; [`Error::Refused`] for corners in one
/// plane.
pub fn make_tetrahedron(corners: [[f64; 3]; 4]) -> Result<Body> {
    let [p, q, r, s] = corners;
    let corners = [point(p)?, point(q)?, point(r)?, point(s)?];
    run("create_tetrahedron", |k| {
        primitives::create_tetrahedron(k, corners)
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
        assert!(body.take_from_unchanged(&built, seen));
        assert_eq!(faces(&body), built_faces);

        // another call opens the body to change after the copy: the stale result is refused
        let (_, seen) = body.copy_counted().unwrap();
        {
            let mut g = body.lock();
            let _: &mut Brep = &mut g;
        }
        let stale =
            Body::from_kernel(primitives::create_box(&mut k, Vec3::ZERO, 1.0, 1.0, 1.0).unwrap());
        assert!(!body.take_from_unchanged(&stale, seen));
        assert_eq!(faces(&body), built_faces);
        assert_eq!(faces(&stale), 6);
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
        assert!(body.take_from_unchanged(&built, seen));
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
        assert!(!body.take_from_unchanged(&stale, seen));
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
        let r: Result<()> = expecting_unchanged(&body, expected, || {
            with_body("the retry", &body, |_, _| Ok(()))
        });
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
        assert!(!expecting_unchanged(&body, expected, || body.take_from_unchanged(&other, seen)));
        assert_eq!(body.lock().face_list().len(), 6);

        // on the body as expected: kept, and nothing more is expected after the first kept edit
        let now = body.edits_now();
        let r: Result<()> = expecting_unchanged(&body, now, || {
            with_body("first", &body, |_, _| Ok(()))?;
            with_body("second", &body, |_, _| Ok(()))
        });
        assert_eq!(r, Ok(()));
    }

    /// A question about a body ([`crate::session::ask_body`]) leaves its count of changes, its
    /// write stamps and an expectation of it as they were; a round or chamfer that is refused
    /// leaves the count too. A body another call changed meanwhile is answered
    /// [`Error::ChangedMeanwhile`].
    #[test]
    fn a_question_and_a_refused_blend_leave_the_count_of_changes() {
        use crate::session::ask_body;
        use crate::{blend, Blend, Corners};
        let mut k = Kernel::default();
        let body = Body::from_kernel(
            primitives::create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap(),
        );
        let (now, stamps) = (body.edits_now(), body.lock().write_stamps());
        let faces = ask_body("asked", &body, |_, b| Ok(b.face_list().len()));
        assert_eq!((faces, body.edits_now()), (Ok(6), now));
        assert_eq!(
            body.lock().write_stamps(),
            stamps,
            "a check of it still holds"
        );
        for kind in [Blend::Round, Blend::Chamfer] {
            let r = blend(&body, kind, &[0], &[50.0], &[], Corners::Filled);
            assert!(r.is_err(), "{kind:?}: {r:?}");
            assert_eq!(body.edits_now(), now, "{kind:?}: refused");
        }
        // the question does not use the expectation up: the edit after it is still held to it
        let r: Result<()> = expecting_unchanged(&body, now.wrapping_add(1), || {
            let asked = ask_body("asked", &body, |_, _| Ok(()));
            assert_eq!(asked, Err(Error::ChangedMeanwhile));
            with_body("the retry", &body, |_, _| Ok(()))
        });
        assert_eq!((r, body.edits_now()), (Err(Error::ChangedMeanwhile), now));
        // as expected: asked, then built
        let r = expecting_unchanged(&body, now, || {
            ask_body("asked", &body, |_, _| Ok(()))?;
            blend(&body, Blend::Round, &[0], &[1.0], &[], Corners::Filled)
        });
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(body.lock().face_list().len(), 7);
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

    /// A point asked on a face over the B-rep lent copy on write, as [`Body::point_on_face`] and
    /// [`Body::point_within_face_outline`] lend it, answers as over the B-rep snapshotted first
    /// ([`Brep::with_rollback`], before #43728) and leaves it as that does, kept and refused.
    /// Once every face has been asked, asking again writes nothing, so nothing is copied. The
    /// body's own two questions go that way: they leave the structure its rays walk, which
    /// [`crate::session::with_body`] drops.
    #[test]
    fn a_point_on_a_face_lent_copy_on_write_answers_as_one_snapshotted_first() {
        use solidcore::query::face::p1::{point_on_face_edit, point_within_face_outline_edit};
        use solidcore::topology::BrepEdit;
        // the B-rep's value, its caches left out (a snapshot's start empty)
        fn value(b: &Brep) -> String {
            format!("{:?}", b.snapshot().unwrap())
        }
        fn ask(
            k: &Kernel,
            mut b: BrepEdit<'_>,
            f: FaceId,
            p: Vec3,
            outline: bool,
        ) -> solidcore::Result<(Option<Vec3>, bool)> {
            let found = if outline {
                point_within_face_outline_edit(k, b.reborrow(), f, p, 1e-6)?
            } else {
                point_on_face_edit(k, b.reborrow(), f, p, 1e-6)?
            };
            Ok((found, b.wrote()))
        }
        // a point of a plate with three blind holes, and how many faces it lies on and how many
        // have it within their outline
        let points = [
            ("on the top", [30.0, 4.0, 8.0], 1, 1),
            ("over the mouth of a hole", [6.0, 10.0, 8.0], 0, 1),
            ("on the bottom of a hole", [6.0, 10.0, 3.0], 1, 1),
            ("at a corner", [0.0, 0.0, 0.0], 3, 3),
            ("beside the top", [70.0, 4.0, 8.0], 0, 0),
        ];
        let mut k = Kernel::default();
        let plate = holed_plate(&mut k, 3);
        let faces = plate.face_list().to_vec();
        let mut wrote_some = false;
        for (outline, keep) in [(false, true), (false, false), (true, true), (true, false)] {
            let mut cow = plate.clone_standing_for_self().unwrap();
            let mut snap = plate.clone_standing_for_self().unwrap();
            let start = value(&cow);
            for pass in 0..2 {
                for (place, p, on, within) in points {
                    let p = Vec3::new(p[0], p[1], p[2]);
                    let at = format!("{place}, outline {outline}, keep {keep}, pass {pass}");
                    let mut found = 0;
                    for &f in &faces {
                        let (lazy, wrote) = cow
                            .with_rollback_on_write(|b| ask(&k, b, f, p, outline), |_| keep)
                            .unwrap();
                        let (first, _) = snap
                            .with_rollback(|b| ask(&k, BrepEdit::new(b), f, p, outline), |_| keep)
                            .unwrap();
                        assert_eq!(lazy, first, "{at}, {f:?}");
                        assert!(!(keep && pass == 1 && wrote), "{at}, {f:?}: wrote again");
                        wrote_some |= wrote;
                        found += usize::from(lazy.is_some());
                    }
                    assert_eq!(found, if outline { within } else { on }, "{at}");
                    assert_eq!(value(&cow), value(&snap), "{at}: the B-reps differ");
                    assert!(keep || value(&cow) == start, "{at}: not put back");
                }
            }
        }
        assert!(
            wrote_some,
            "no question made a lazy edit: that way is untested"
        );

        let body = Body::new(plate);
        let order = body.own_order();
        let hit = body.fire_ray(&order, [30.0, 4.0, 20.0], [0.0, 0.0, -1.0]);
        assert!(hit.unwrap().is_some() && body.keeps_rays());
        for f in 0..faces.len() {
            body.point_on_face(&order, f, [6.0, 10.0, 8.0], 1e-6)
                .unwrap();
            assert!(body.keeps_rays(), "face {f}: point_on_face");
            body.point_within_face_outline(&order, f, [6.0, 10.0, 8.0], 1e-6)
                .unwrap();
            assert!(body.keeps_rays(), "face {f}: point_within_face_outline");
        }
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

    /// `b` with every UV trim curve dropped: the solves of its rays and points make them.
    fn without_trims(mut b: Brep) -> Brep {
        let uses: Vec<_> = b.edgeuses().ids().collect();
        for eu in uses {
            b.edgeuse_mut(eu).unwrap().uv_trim_curve = None;
        }
        b
    }

    /// The body's B-rep, its caches left out, as a copy of it holds it.
    fn written_out(body: &Body) -> String {
        let copy = body.lock().clone_standing_for_self().unwrap();
        format!("{:?}", copy.snapshot().unwrap())
    }

    /// A copy of the body as it stands, with nothing kept beside it.
    fn as_it_stands(body: &Body) -> Body {
        Body::new(body.lock().clone_standing_for_self().unwrap())
    }

    /// Hits to the bit: each one's face, point and distance.
    type HitBits = Vec<(usize, [u64; 3], u64)>;

    /// The hits of a ray by the kernel's one-ray query, which keeps nothing from any other ray,
    /// in the order [`Body::face_hits_by_ray`] gives them.
    fn hits_of_one_ray(body: &Body, o: [f64; 3], d: [f64; 3]) -> HitBits {
        use solidcore::query::brep::{face_hits, Ray};
        let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
        let ray = Ray::new(v(o), v(d)).unwrap();
        let order = body.own_order();
        let mut hits: Vec<_> = with_body("one ray", body, |k, b| face_hits(k, b, ray))
            .unwrap()
            .into_iter()
            .map(|h| {
                let face = order.faces.iter().position(|&f| f == h.face).unwrap();
                (face, [h.point.x, h.point.y, h.point.z], h.distance)
            })
            .collect();
        hits.sort_by(|p, q| p.2.total_cmp(&q.2).then(p.0.cmp(&q.0)));
        hits.into_iter()
            .map(|(face, point, distance)| (face, point.map(f64::to_bits), distance.to_bits()))
            .collect()
    }

    fn hit_bits(hits: &[crate::measure::FaceHit]) -> HitBits {
        hits.iter()
            .map(|h| (h.face, h.point.map(f64::to_bits), h.distance.to_bits()))
            .collect()
    }

    /// Rays and points asked of one body in turn through [`BodyQueries`] answer, to the bit, as
    /// each does alone of a copy of the body as it stands with nothing kept, and leave the same
    /// B-rep: on a box, a cylinder and a plate with three blind holes, and on the plate without
    /// its UV trims, which the rays then make. A refused question between two others changes
    /// neither. The distances and classes are the shapes' own: the plate is 60 x 20 x 8 with
    /// holes of radius 2 at x = 6, 14 and 22 down to z = 3.
    #[test]
    fn queries_of_one_body_answer_as_each_alone_to_the_bit() {
        use crate::{BodyQueries, PointClass, PointClass::*};
        type Asked = (
            Vec<([f64; 3], [f64; 3], Vec<f64>)>,
            Vec<([f64; 3], PointClass)>,
        );
        let mut k = Kernel::default();
        let (down, along) = ([0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
        let plate_asked: Asked = (
            vec![
                ([6.0, 10.0, 20.0], down, vec![17.0, 20.0]),
                ([10.0, 10.0, 20.0], down, vec![12.0, 20.0]),
                (
                    [-5.0, 10.0, 6.0],
                    along,
                    vec![5.0, 9.0, 13.0, 17.0, 21.0, 25.0, 29.0, 65.0],
                ),
                ([10.0, 10.0, 6.0], along, vec![2.0, 6.0, 10.0, 14.0, 50.0]),
                ([30.0, 50.0, 20.0], down, vec![]),
            ],
            vec![
                ([6.0, 10.0, 5.0], Outside),
                ([6.0, 10.0, 1.0], Inside),
                ([6.0, 10.0, 3.0], OnBoundary),
                ([10.0, 10.0, 5.0], Inside),
                ([8.0, 10.0, 5.0], OnBoundary),
            ],
        );
        let plate = holed_plate(&mut k, 3);
        let bodies: Vec<(&str, Brep, Asked)> = vec![
            (
                "box",
                primitives::create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap(),
                (
                    vec![
                        ([3.0, 4.0, 20.0], down, vec![10.0, 20.0]),
                        ([5.0, 5.0, 5.0], along, vec![5.0]),
                        // down the side x = 10: a stretch along a face is no hit
                        ([10.0, 4.0, 20.0], down, vec![10.0, 20.0]),
                        ([50.0, 50.0, 20.0], down, vec![]),
                    ],
                    vec![
                        ([3.0, 4.0, 5.0], Inside),
                        ([3.0, 4.0, 10.0], OnBoundary),
                        ([3.0, 4.0, 11.0], Outside),
                    ],
                ),
            ),
            (
                "cylinder",
                primitives::create_cylinder(&mut k, Vec3::ZERO, 5.0, 10.0).unwrap(),
                (
                    vec![
                        ([-20.0, 3.0, 4.0], along, vec![16.0, 24.0]),
                        ([-20.0, 0.0, 4.0], along, vec![15.0, 25.0]),
                        ([1.0, 2.0, 20.0], down, vec![10.0, 20.0]),
                        ([9.0, 9.0, 20.0], down, vec![]),
                    ],
                    vec![
                        ([1.0, 2.0, 5.0], Inside),
                        ([3.0, 4.0, 5.0], OnBoundary),
                        ([4.0, 4.0, 5.0], Outside),
                    ],
                ),
            ),
            (
                "plate",
                plate.clone_standing_for_self().unwrap(),
                plate_asked.clone(),
            ),
            ("plate without trims", without_trims(plate), plate_asked),
        ];
        for (name, brep, (rays, points)) in bodies {
            let body = Body::new(brep);
            let order = body.own_order();
            let mut queries = BodyQueries::new(&body);
            for pass in 0..2 {
                for (i, (o, d, distances)) in rays.iter().enumerate() {
                    let at = format!("{name}, pass {pass}, ray {i}");
                    let alone = as_it_stands(&body);
                    let hits = queries.face_hits_by_ray(&order, *o, *d).unwrap();
                    assert_eq!(hit_bits(&hits), hits_of_one_ray(&alone, *o, *d), "{at}");
                    assert_eq!(written_out(&body), written_out(&alone), "{at}: the body");
                    assert_eq!(hits.len(), distances.len(), "{at}: {hits:?}");
                    for (hit, want) in hits.iter().zip(distances) {
                        assert!((hit.distance - want).abs() < 1e-6, "{at}: {hits:?}");
                    }
                    // refused, between two that are answered
                    assert_eq!(
                        queries.face_hits_by_ray(&order, *o, [0.0; 3]),
                        Err(Error::Argument)
                    );
                    assert_eq!(
                        queries.classify_point([f64::NAN, 0.0, 0.0]),
                        Err(Error::Argument)
                    );
                    for (p, want) in points.iter().cycle().skip(i).take(2) {
                        let class = queries.classify_point(*p);
                        assert_eq!(class, as_it_stands(&body).classify_point(*p), "{at}, {p:?}");
                        assert_eq!(class, Ok(*want), "{at}, {p:?}");
                    }
                }
            }
        }
    }

    /// A question cancelled part way leaves the body as it was, and the questions after it answer
    /// as if it had not been asked: at doubling numbers of the kernel's checks for a cancel, on a
    /// plate without its UV trims, which the ray makes.
    #[test]
    fn queries_of_one_body_go_on_as_before_after_a_cancelled_one() {
        use crate::cancel::{within, CancelToken};
        use crate::{BodyQueries, PointClass};
        let mut k = Kernel::default();
        let plate = without_trims(holed_plate(&mut k, 1));
        let (o, d) = ([-5.0, 10.0, 6.0], [1.0, 0.0, 0.0]);
        let p = [6.0, 10.0, 1.0];
        let (mut rays, mut points) = (0, 0);
        for polls in (0..=14).map(|n| 1_u64 << n) {
            let body = Body::new(plate.clone_standing_for_self().unwrap());
            let order = body.own_order();
            let before = written_out(&body);
            let mut queries = BodyQueries::new(&body);
            let stopped = within(&CancelToken::after_polls(polls), || {
                queries.face_hits_by_ray(&order, o, d)
            });
            if stopped == Err(Error::Cancelled) {
                rays += 1;
                assert_eq!(written_out(&body), before, "{polls} checks: the body");
            }
            let alone = as_it_stands(&body);
            let hits = queries.face_hits_by_ray(&order, o, d).unwrap();
            assert_eq!(hit_bits(&hits), hits_of_one_ray(&alone, o, d), "{polls}");
            assert_eq!(written_out(&body), written_out(&alone), "{polls}: after");
            let stopped = within(&CancelToken::after_polls(polls), || {
                queries.classify_point(p)
            });
            points += usize::from(stopped == Err(Error::Cancelled));
            assert_eq!(queries.classify_point(p), Ok(PointClass::Inside), "{polls}");
        }
        assert!(
            rays > 0 && points > 0,
            "{rays} rays, {points} points cancelled"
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
            body.take_from_unchanged(&stale_empty, seen_empty),
            "empty attach should not bump edits"
        );
        assert!(body.lock().proof().primitive.is_some());

        // Build an order whose second face is a FaceId missing from `body`.
        let mut bad_order = order.clone();
        bad_order.faces.push(FaceId::from_index(999_999));
        let (stale, seen) = body.copy_counted().unwrap();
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
            !body.take_from_unchanged(&stale, seen),
            "stale copy overwrote a partially applied attach batch"
        );
        let carried_after = body.carried::<EditTag>(&order).unwrap();
        assert_eq!(carried_after.faces[0], Some(EditTag(42)));
    }

    /// A non-uniform scale is no similarity, so it covers the trims of a trusted body as it
    /// does any body's: its edges end at the tolerances the same body, not trusted, ends at.
    /// The edges lie 3e-5 off their trims and state far less, so the cover raises them: a B-rep
    /// that only validates, which takes no cover, ends at others.
    #[test]
    fn a_trusted_body_keeps_its_trim_covers_under_a_non_uniform_scale() {
        use solidcore::geom::axis2_placement::Axis2Placement;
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
        #[allow(clippy::disallowed_methods)] // sets the test's edges aside, not ops geometry
        let aside = Axis2Placement::new(Vec3::new(3.0e-5, 0.0, 0.0), Vec3::X, Vec3::Y);
        let moved = |trusted: bool, validate_only: bool| -> Vec<f64> {
            let (body, _) = Body::from_record(&rec, true).unwrap();
            let mut guard = body.lock();
            for e in guard.edge_list().to_vec() {
                let edge = guard.edge_mut(e).unwrap();
                edge.tolerance = 1.0e-9;
                edge.curve
                    .as_mut()
                    .unwrap()
                    .transform(&k, &aside, None)
                    .unwrap();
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

    /// #43919: a non-uniform scale raises no edge of a cylinder whose edges lie within 1e-9 of
    /// their trims. A bisection that asks whether a trim 9e-10 off lies within 5e-10 runs out of
    /// pieces, and the bound of the pieces it leaves open, 5.5e-5, raised the edge that far.
    #[test]
    fn a_non_uniform_scale_leaves_edges_on_their_trims_at_the_body_tolerance() {
        let mut k = Kernel::default();
        let body =
            Body::from_kernel(primitives::create_cylinder(&mut k, Vec3::ZERO, 4.0, 10.0).unwrap());
        let mut guard = body.lock();
        for e in guard.edge_list().to_vec() {
            guard.edge_mut(e).unwrap().tolerance = 1.0e-9;
        }
        drop(guard);
        let stretch = [
            [1.2, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 0.5, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        body.transform(&stretch).unwrap();
        let guard = body.lock();
        for &e in guard.edge_list() {
            assert_eq!(guard.edge(e).unwrap().tolerance, guard.tolerance());
        }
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

    /// A copy as made is the body its record gave, at the same tolerances. There is none once
    /// something raised an edge tolerance of the B-rep, and none of a copy, which no record gave
    /// (solidcraft#45447).
    #[test]
    fn a_copy_as_made_is_given_only_until_the_brep_is_written_to() {
        let mut k = Kernel::default();
        let src =
            Body::from_kernel(primitives::create_cylinder(&mut k, Vec3::ZERO, 4.0, 10.0).unwrap());
        let (rec, _) = src.to_record().unwrap();
        let (made, order) = Body::from_record(&rec, true).unwrap();
        let tolerances = |body: &Body, order: &Order| -> Vec<u64> {
            let guard = body.lock();
            let edges = order.edges.iter().map(|&e| guard.edge(e).unwrap());
            edges.map(|e| e.tolerance.to_bits()).collect()
        };

        let (copy, copy_order) = made.copy_as_made(&order).unwrap().expect("as made");
        assert!(!order.edges.is_empty());
        assert_eq!(tolerances(&copy, &copy_order), tolerances(&made, &order));
        assert!(copy.copy_as_made(&copy_order).unwrap().is_none());
        let again = made.copy_as_made(&order).unwrap();
        assert!(again.is_some(), "copying writes nothing");

        made.lock().edge_mut(order.edges[0]).unwrap().tolerance *= 2.0;
        assert!(made.copy_as_made(&order).unwrap().is_none());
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
