use cad_geom::det::DetMath;
use solidcore_ops::form_clearance;
use solidcore_record::brep::{self, Brep, Curve, Loop, Shell, Surface};
use solidcore_record::{Plane, Vec2, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_geom::{Aabb3, Mesh};
use solidcraft_kernel_api::BodyQueries as _;
use solidcraft_kernel_api::body_values::{UseCurveInfo, UseCurveKind};

use crate::form_cell::FormCell;
use crate::history::BodyHistory;
use crate::{Contact, EdgeCurveKind, EdgeLines, EdgeOnFace, KernelError, OpenStretch, Result, SeamExtreme, SeamExtremes, SideEdges, guard};

/// What [`Body::nearest_in_section`] finds: the faces' points and their distance, or why there
/// are none (solidcore-ops' own).
pub use solidcraft_kernel_api::op_values::SectionNearest;

#[path = "planar_regularize.rs"]
pub(crate) mod planar_regularize;
#[path = "planar_sources.rs"]
mod planar_sources;
#[path = "shell_groups.rs"]
pub(crate) mod shell_groups;

struct TrimmedFace<'a, 'kernel>(&'a mut solidcore_ops::measure::TrimmedFace<'kernel>);

impl solidcraft_kernel_api::TrimmedFace for TrimmedFace<'_, '_> {
    fn uv_bounds(&self) -> [[f64; 2]; 2] {
        self.0.uv_bounds()
    }

    fn v_spans(&mut self, u: f64) -> Option<Vec<[f64; 2]>> {
        self.0.v_spans(u)
    }

    fn sample(&self, uv: [f64; 2]) -> Option<solidcraft_kernel_api::FaceSurfaceSample> {
        let sample = self.0.sample(uv)?;
        Some(solidcraft_kernel_api::FaceSurfaceSample { point: sample.point, normal: sample.normal, jacobian: sample.jacobian })
    }

    fn boundary_samples(&mut self, samples_per_curve: u16) -> Option<Vec<[f64; 2]>> {
        self.0.boundary_samples(samples_per_curve)
    }
}

/// A body's record ([`Body::record`]): its own, or another body's record moved by a rigid motion,
/// moved the first time it is read ([`crate::ops::transform_matrix`]). A part placed many times
/// keeps one record until a placement's own geometry is needed (an operation on it, a measure,
/// an export): moved for every placement as it was placed, the copies of a large assembly placed
/// a hundred times took tens of gigabytes. Or a body another kernel holds in its own form, its
/// record made the first time it is read ([`crate::held`]; every read counted). Reads as the
/// record either way.
#[derive(Clone, Debug)]
pub(crate) enum RecordCell {
    Ready(std::sync::Arc<Brep>),
    Moved(std::sync::Arc<LazyMove>),
    Held(std::sync::Arc<crate::held::HeldCell>),
}

/// How a record moves by a rigid motion ([`crate::placement::moved`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Movable {
    /// It does not: it is moved by mapping it, or in SMLib.
    No,
    /// By a motion orthonormal to rounding only: a blend face by its definition moves with its
    /// net only then.
    Exactly,
    /// By any rigid motion: no face is a blend by its definition (an imported part's are not).
    Any,
}

impl Movable {
    /// Whether the record moves by `motion`.
    fn by(self, motion: &crate::placement::Rigid) -> bool {
        match self {
            Movable::No => false,
            Movable::Exactly => motion.is_exact(),
            Movable::Any => true,
        }
    }
}

/// What placing a record needs, worked out once for the record and every copy placed from it:
/// how it moves ([`Movable`]) and the history of a move, which only its topology gives.
#[derive(Debug, Default)]
pub(crate) struct Placing {
    movable: std::sync::OnceLock<Movable>,
    identity: std::sync::OnceLock<std::sync::Arc<crate::history::History>>,
    /// The record last asked for [`crate::placement::near_origin`], with its answer: the placed
    /// copies of a part are all placed from the same record.
    near: std::sync::Mutex<Option<(std::sync::Weak<Brep>, bool)>>,
    /// The faces (indices in the record's face order, sorted) the kernel built with
    /// [`crate::rigor::Rigor::Fast`] and has not proved ([`Body::unchecked_faces`]); empty: every
    /// face is proved, as every body was before the setting. Kept here, on the application's
    /// side and not in the record, with what else a body's placed copies share: they have its
    /// faces. Handed to the kernel whenever the record goes in again, so the kernel takes those
    /// faces as built and never refuses them for want of a proof.
    pub(crate) fast: Vec<usize>,
}

impl Placing {
    /// [`crate::placement::near_origin`] of `source`, walked once for each record asked.
    fn near_origin(&self, source: &std::sync::Arc<Brep>) -> bool {
        let this = std::sync::Arc::downgrade(source);
        let mut kept = self.near.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((record, near)) = kept.as_ref()
            && record.ptr_eq(&this)
        {
            return *near;
        }
        let near = crate::placement::near_origin(source);
        *kept = Some((this, near));
        near
    }

    /// A record's placing, nothing worked out yet, its faces `fast` unchecked.
    pub(crate) fn unchecked(fast: Vec<usize>) -> Placing {
        Placing { fast, ..Placing::default() }
    }
}

/// A record moved by a rigid motion when first read ([`RecordCell::Moved`]).
#[derive(Debug)]
pub(crate) struct LazyMove {
    source: std::sync::Arc<Brep>,
    /// Exact tight bounds of `source`, shared with the unmoved body and all its lazy copies so
    /// pattern copies reuse one template measurement instead of re-measuring SMLib bounds per copy.
    source_bounds: std::sync::Arc<std::sync::Mutex<Option<Aabb3>>>,
    /// Weak handle to `source`'s SMLib form so the first copy measuring `source_bounds` reuses it
    /// if alive without pinning it past [`Body::release_kernel_form`].
    source_smlib: std::sync::Weak<FormCell<solidcraft_smlib::Brep, Refusal>>,
    motion: crate::placement::Rigid,
    matrix: [[f64; 4]; 4],
    made: std::sync::OnceLock<std::sync::Arc<Brep>>,
}

impl LazyMove {
    pub(crate) fn new(
        source: std::sync::Arc<Brep>,
        source_bounds: std::sync::Arc<std::sync::Mutex<Option<Aabb3>>>,
        source_smlib: std::sync::Weak<FormCell<solidcraft_smlib::Brep, Refusal>>,
        motion: crate::placement::Rigid,
        matrix: [[f64; 4]; 4],
    ) -> LazyMove {
        LazyMove { source, source_bounds, source_smlib, motion, matrix, made: std::sync::OnceLock::new() }
    }

    fn record(&self) -> &std::sync::Arc<Brep> {
        self.made.get_or_init(|| {
            // The record was checked to move exactly before it was placed this way; should that
            // fail after all, it is mapped, and as a last resort kept where it is (logged).
            let moved = crate::placement::moved(&self.source, &self.motion).or_else(|| crate::placement::mapped(&self.source, &self.matrix));
            match moved {
                Some(r) => std::sync::Arc::new(r),
                None => {
                    log::error!("a lazily placed record could not be moved; it is drawn where its part is");
                    self.source.clone()
                }
            }
        })
    }

    /// The record it moves (the part's), for what a rigid motion leaves as it is: its topology,
    /// its counts, its size.
    pub(crate) fn source(&self) -> &std::sync::Arc<Brep> {
        &self.source
    }

    pub(crate) fn source_bounds(&self) -> &std::sync::Arc<std::sync::Mutex<Option<Aabb3>>> {
        &self.source_bounds
    }

    pub(crate) fn source_smlib(&self) -> &std::sync::Weak<FormCell<solidcraft_smlib::Brep, Refusal>> {
        &self.source_smlib
    }

    pub(crate) fn motion(&self) -> &crate::placement::Rigid {
        &self.motion
    }
}

impl RecordCell {
    /// The record as an `Arc` (moved first, when it is moved lazily; exported first, and the
    /// read counted where it was asked, when another kernel holds the body).
    #[track_caller]
    pub(crate) fn arc(&self) -> &std::sync::Arc<Brep> {
        match self {
            RecordCell::Ready(r) => r,
            RecordCell::Moved(m) => m.record(),
            RecordCell::Held(h) => h.record(std::panic::Location::caller()),
        }
    }

    /// The record whose topology this one has, without moving it: the record itself, or the
    /// part's a lazily moved one moves. Faces, edges and vertices, their order and counts are
    /// the same; positions are not.
    #[track_caller]
    pub(crate) fn topology(&self) -> &Brep {
        match self {
            RecordCell::Ready(r) => r,
            RecordCell::Moved(m) => m.source(),
            RecordCell::Held(h) => h.record(std::panic::Location::caller()),
        }
    }

    /// For a record moved lazily and not moved yet: a copy of it moved now, each offset face's
    /// bound as it was, not proved for the moved numbers, and the record itself still unmoved.
    /// For what reads surfaces, curves and points only, never a bound (#26513); its numbers are
    /// the moved record's bit for bit. `None` for any other record.
    pub(crate) fn moved_to_look_at(&self) -> Option<Brep> {
        match self {
            RecordCell::Moved(m) if m.made.get().is_none() => crate::placement::moved_record(&m.source, &m.motion),
            _ => None,
        }
    }

    /// The very same record: the same `Arc`, or the same part's record by the same motion,
    /// decided without moving either.
    pub(crate) fn same(&self, other: &RecordCell) -> bool {
        match (self, other) {
            (RecordCell::Ready(a), RecordCell::Ready(b)) => std::sync::Arc::ptr_eq(a, b),
            (RecordCell::Moved(a), RecordCell::Moved(b)) => {
                std::sync::Arc::ptr_eq(a, b) || (std::sync::Arc::ptr_eq(&a.source, &b.source) && a.motion == b.motion)
            }
            (RecordCell::Moved(m), RecordCell::Ready(r)) | (RecordCell::Ready(r), RecordCell::Moved(m)) => {
                m.made.get().is_some_and(|made| std::sync::Arc::ptr_eq(made, r))
            }
            (RecordCell::Held(a), RecordCell::Held(b)) => std::sync::Arc::ptr_eq(a, b),
            (RecordCell::Held(_), _) | (_, RecordCell::Held(_)) => false,
        }
    }

    /// An address naming the record while it lives, without moving it.
    pub(crate) fn key(&self) -> usize {
        match self {
            RecordCell::Ready(r) => std::sync::Arc::as_ptr(r) as usize,
            RecordCell::Moved(m) => std::sync::Arc::as_ptr(m) as *const u8 as usize,
            RecordCell::Held(h) => std::sync::Arc::as_ptr(h) as *const u8 as usize,
        }
    }

    /// Hashable keys implied by [`RecordCell::same`], without materializing a lazy move:
    /// - `ready`: the `Arc<Brep>` address for a ready record or an already-materialized lazy move,
    ///   so a materialized `Moved` record and the `Ready` record sharing its `Arc<Brep>` collide.
    /// - `moved`: a hash of `(source_ptr, motion)` for a `Moved` record, so two distinct `Moved`
    ///   wrappers sharing a source record and rigid motion collide.
    pub(crate) fn shape_keys(&self) -> (Option<usize>, Option<u64>) {
        match self {
            RecordCell::Ready(r) => (Some(std::sync::Arc::as_ptr(r) as usize), None),
            RecordCell::Moved(m) => {
                use std::hash::{Hash, Hasher};
                let ready = m.made.get().map(|r| std::sync::Arc::as_ptr(r) as usize);
                let mut h = std::collections::hash_map::DefaultHasher::new();
                (std::sync::Arc::as_ptr(&m.source) as usize).hash(&mut h);
                let canon = |x: f64| if x == 0.0 { 0.0f64.to_bits() } else { x.to_bits() };
                for row in m.motion.rotation {
                    for v in row {
                        canon(v).hash(&mut h);
                    }
                }
                for v in m.motion.translation {
                    canon(v).hash(&mut h);
                }
                (ready, Some(h.finish()))
            }
            RecordCell::Held(h) => (Some(std::sync::Arc::as_ptr(h) as *const u8 as usize), None),
        }
    }

    /// Whether the record is moved lazily and not moved yet.
    pub(crate) fn lazy(&self) -> Option<&LazyMove> {
        match self {
            RecordCell::Moved(m) => Some(m),
            RecordCell::Ready(_) | RecordCell::Held(_) => None,
        }
    }

    /// Whether the record is moved lazily and not moved yet.
    pub(crate) fn pending(&self) -> bool {
        matches!(self, RecordCell::Moved(m) if m.made.get().is_none())
    }
}

impl std::ops::Deref for RecordCell {
    type Target = Brep;
    #[track_caller]
    fn deref(&self) -> &Brep {
        self.arc()
    }
}

impl From<std::sync::Arc<Brep>> for RecordCell {
    fn from(r: std::sync::Arc<Brep>) -> RecordCell {
        RecordCell::Ready(r)
    }
}

/// What one SMLib integration of a body's record gives, kept in one slot so a clone shares both
/// and a body with a slot of its own (made anew, or rigidly moved) has neither: `(volume, area,
/// centroid)`, and the inertia tensor about the centroid at unit density (mm⁵, world axes, row by
/// row). The tensor is empty when the values were seeded from a saved cache, which keeps none.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct MassKept {
    pub(crate) values: Option<(f64, f64, Vec3)>,
    pub(crate) inertia: Option<[[f64; 3]; 3]>,
}

/// What a body's faces measured, by face index (`None`: not measured yet), measured once and
/// kept (#23681).
#[derive(Debug, Default)]
pub(crate) struct FaceMeasures {
    /// Each face's exact area ([`Body::face_area`]), shared with rigidly moved copies too: a rigid
    /// motion keeps every face's area.
    areas: std::sync::Arc<std::sync::Mutex<Vec<Option<f64>>>>,
    /// Each face's area and centroid ([`Body::face_centroid`]). A moved copy's centroids are
    /// elsewhere, so it starts with none.
    centroids: std::sync::Mutex<Vec<Option<(f64, Vec3)>>>,
}

impl FaceMeasures {
    /// What a rigidly moved copy of the body starts with.
    fn moved(&self) -> FaceMeasures {
        FaceMeasures { areas: self.areas.clone(), centroids: std::sync::Mutex::default() }
    }
}

/// How closely [`Body::rough_volume`] measures, as a share of the volume.
pub(crate) const ROUGH: f64 = 1e-4;

/// A solid body (one or more closed shells), or a mesh body (triangles only, like an imported
/// 3MF or STL: it renders, measures and exports, but B-rep features cannot use it). Cheap to
/// clone; never mutated in place.
///
/// A solid body is its schema 4 record ([`solidcraft_geom::brep`]): faces, edges and vertices
/// in the record's canonical order are the body's own, everywhere (history, naming, meshes).
/// SMLib works on the same body built from that record, made once and shared by clones.
#[derive(Clone, Debug)]
pub struct Body {
    pub(crate) record: RecordCell,
    /// What placing the record needs, worked out once and shared by clones and lazily placed
    /// copies because they share its topology ([`Placing`]).
    pub(crate) placing: std::sync::Arc<Placing>,
    /// The body in SMLib, built from `record` on first use and shared by clones because they
    /// share the record ([`FormCell`]).
    pub(crate) smlib: std::sync::Arc<FormCell<solidcraft_smlib::Brep, Refusal>>,
    /// The record as solidcore-ops' body, for the kernel's answers about its faces
    /// ([`Body::flat_spline_face`]): made on first use, shared by clones as `smlib` is.
    pub(crate) ops: std::sync::Arc<FormCell<(solidcore_ops::Body, solidcore_ops::Order), OpsRefusal>>,
    /// The record prepared for its outline ([`Body::outline_prepared`]): made on first use,
    /// shared by clones as `smlib` is.
    pub(crate) outline: std::sync::Arc<OutlinePrep>,
    /// Bounding-box diagonal of the vertices, measured when the body was made; 0 means "not
    /// measured, walk the geometry". Every kernel tolerance is a fraction of it.
    pub(crate) size: f64,
    /// The volume measured for this record, shared by clones because they share the record, and
    /// how closely: 0 in full ([`Body::measured_volume`]), else [`ROUGH`]'s bits
    /// ([`Body::rough_volume`]), which a full one replaces.
    pub(crate) volume: Option<std::sync::Arc<std::sync::Mutex<Option<(u64, f64)>>>>,
    /// SMLib mass properties measured on first use and shared by clones because they share the
    /// record; reset on rigid moves because the centroid moves and a turn turns the tensor
    /// ([`MassKept`]).
    pub(crate) mass: std::sync::Arc<std::sync::Mutex<MassKept>>,
    /// The exact box ([`Body::exact_bounds`]), measured on first use and shared by clones
    /// because they share the record.
    pub(crate) bounds: std::sync::Arc<std::sync::Mutex<Option<Aabb3>>>,
    /// What a ray's culling reads besides the exact box ([`RayKept`]): worked out on first use
    /// and shared by clones because they share the record. One field, so the body does not
    /// grow (it is held by value in large enums).
    pub(crate) ray_kept: std::sync::Arc<RayKept>,
    /// The record's faces as a ray's hit reads them ([`Body::fire_rays`]): read on first use and
    /// shared by clones because they share the record (#24499).
    pub(crate) ray_faces: std::sync::Arc<RayFaces>,
    /// Each face's measures once taken ([`FaceMeasures`]), shared by clones because they share
    /// the record.
    pub(crate) faces_measured: std::sync::Arc<FaceMeasures>,
    /// Set for mesh bodies (`record` is then empty).
    pub(crate) mesh: Option<std::sync::Arc<crate::meshbody::TriMesh>>,
    /// Display colour (linear RGB 0..1) from an imported file; operations drop it.
    pub(crate) color: Option<[f32; 3]>,
    /// What the file import could not make of this body, which its measurement says in its
    /// notes; a rigid move keeps it, operations drop it.
    pub(crate) import_note: Option<std::sync::Arc<str>>,
    /// Opacity and face colours for export (set by the document; operations drop it).
    pub(crate) paint: Option<std::sync::Arc<Paint>>,
    /// The physical material a STEP export states for the body ([`Body::with_material`]).
    pub(crate) material: Option<std::sync::Arc<PhysicalMaterial>>,
    /// Lines the user split faces along (Split Face), as polylines: export keeps the faces on
    /// either side apart where it would otherwise join pieces of one surface.
    pub(crate) splits: Option<std::sync::Arc<Vec<Vec<Vec3>>>>,
    /// Exact construction/import source identities, in this body's face order.
    pub(crate) face_sources: Option<std::sync::Arc<Vec<Option<FaceSource>>>>,
    /// Sticky transient veto: authored face boundaries must survive later rebuilds.
    pub(crate) regularization_protected: bool,
    /// The axes of the cylinders, cones, spheres and tori Offset Face extended beside the faces it
    /// moved to make this body ([`crate::extended_rounds`]); any other operation drops it, and it is not saved.
    pub(crate) rounds_extended: Option<std::sync::Arc<Vec<([f64; 3], [f64; 3])>>>,
    /// Exact history of the operation that made this body, relative to that operation's
    /// operands; `None` when the operation does not report one.
    pub(crate) history: Option<std::sync::Arc<crate::history::History>>,
    /// A placed copy of a body that another body shows already (an instance of a part a STEP
    /// assembly lists many times): its display mesh is that body's, placed by the matrix, so the
    /// part is meshed once rather than once per instance. Dropped by anything that changes what
    /// the body shows (its geometry is never changed in place).
    pub(crate) display_of: Option<std::sync::Arc<(std::sync::Arc<SharedDisplay>, [[f64; 4]; 4])>>,
    /// Meshes of this record kept for reuse, set by [`Body::keeping_meshes`]: a check that
    /// intersects one large body with many small ones meshes it at the same tolerance each time.
    pub(crate) meshes: Option<std::sync::Arc<MeshMemo>>,
    /// The SMLib result this body was decoded from, when the step that made it left SMLib's
    /// check to the end of its feature ([`crate::validation`]): checked there as the step's own
    /// check would have, then let go. Answers only for this record.
    pub(crate) unchecked: Option<std::sync::Arc<crate::validation::Unchecked>>,
    /// The constant-radius rounds that made this body from another, when they did
    /// ([`crate::blend_corner::Rounds`]): a later round at a corner where they meet blends them
    /// again with it. A move that keeps lengths carries them ([`crate::blend_corner::moved_rounds`]);
    /// anything else that makes a body leaves them out, and so does every new history: the rounds
    /// are over the body its history is over, unless they carry their own step.
    pub(crate) rounds: Option<std::sync::Arc<crate::blend_corner::RoundsOf>>,
    /// What is known of this record ([`crate::validation::Known`]): SMLib's check of it and the
    /// heals tried on it that kept nothing, made once and shared by clones, which share the
    /// record. A body made of another record starts with nothing known.
    pub(crate) known: std::sync::Arc<std::sync::Mutex<crate::validation::Known>>,
}

/// A body's record as solidcore-ops' body, with the order of its entities ([`Body::ops_body`]).
pub type OpsForm = std::sync::Arc<(solidcore_ops::Body, solidcore_ops::Order)>;

type EdgeSamples = Vec<(Vec<u32>, Vec<Vec3>)>;

/// What a body keeps beside its exact box for rays and edge reads, each worked out on first use;
/// a moved copy starts with none (each depends on where the body is).
#[derive(Debug, Default)]
pub(crate) struct RayKept {
    /// The largest of the record's own tolerance and its edges' ([`Body::ray_tolerance`]): how
    /// far a hit may stand off the body's box.
    tolerance: std::sync::OnceLock<f64>,
    /// The box rays are culled and ordered by while the exact box is not measured
    /// ([`Body::ray_box`]); kept only once worked out, so a failure (a cancellation) is tried again.
    bounds: std::sync::OnceLock<Aabb3>,
    /// Each edge's faces and polyline points ([`Body::edge_faces_and_points`]): weld picks read
    /// them many times a build (item 20: most of a weld's time on the part-37 frame).
    edges: std::sync::OnceLock<std::sync::Arc<EdgeSamples>>,
    /// The points clear of a face's edges found so far ([`Body::face_point_clear_of_edges`]): a
    /// feature on picked faces asks for the same ones at every edit of its other values.
    clear_points: std::sync::Mutex<std::collections::BTreeMap<ClearAsk, Vec3>>,
    /// For tests: how many of those the kernel was asked for.
    #[cfg(test)]
    pub(crate) clear_points_made: std::sync::atomic::AtomicUsize,
}

/// What [`Body::face_point_clear_of_edges`] is asked: the face, the bits of the point and the
/// reach, and whether the work certifies.
type ClearAsk = (usize, [u64; 4], bool);

fn clear_ask(face: usize, near: Vec3, reach: f64) -> ClearAsk {
    let bits = [near.x, near.y, near.z, reach].map(f64::to_bits);
    (face, bits, crate::rigor::rigor() == crate::rigor::Rigor::Certified)
}

/// Which kernel forms (`smlib`, `ops`) a [`Body`] held at a point in time, returned by
/// [`Body::kernel_forms_snapshot`] and consumed by [`Body::release_kernel_forms_since`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KernelFormMask {
    smlib: bool,
    ops: bool,
}

/// Why `solidcore_ops::Body::from_record` refused a B-rep body's record.
#[derive(Clone, Debug)]
pub(crate) struct OpsRefusal {
    pub(crate) why: String,
    pub(crate) internal: bool,
}

impl OpsRefusal {
    fn of(e: &solidcore_ops::Error) -> Self {
        Self { why: e.to_string(), internal: matches!(e, solidcore_ops::Error::Internal(_)) }
    }

    fn error(&self, what: &str) -> KernelError {
        if self.internal {
            KernelError::Internal(format!("{what}: solidcore: {}", self.why))
        } else {
            KernelError::Failed(format!("{what}: solidcore: {}", self.why))
        }
    }
}

/// Weak counterpart to [`RecordCell`] for cache keys that compare body identity without pinning
/// the B-rep record or lazy-move wrapper alive after the owning model drops.
#[derive(Clone, Debug)]
enum WeakRecord {
    Ready(std::sync::Weak<Brep>),
    Moved { cell: std::sync::Weak<LazyMove>, source: std::sync::Weak<Brep>, made: Option<std::sync::Weak<Brep>>, motion: crate::placement::Rigid },
    Held(std::sync::Weak<crate::held::HeldCell>),
}

impl WeakRecord {
    fn of(record: &RecordCell) -> Self {
        match record {
            RecordCell::Ready(r) => Self::Ready(std::sync::Arc::downgrade(r)),
            RecordCell::Moved(m) => Self::Moved {
                cell: std::sync::Arc::downgrade(m),
                source: std::sync::Arc::downgrade(&m.source),
                made: m.made.get().map(std::sync::Arc::downgrade),
                motion: m.motion,
            },
            RecordCell::Held(h) => Self::Held(std::sync::Arc::downgrade(h)),
        }
    }

    fn matches(&self, other: &RecordCell) -> bool {
        match (self, other) {
            (Self::Ready(a), RecordCell::Ready(b)) => std::ptr::eq(a.as_ptr(), std::sync::Arc::as_ptr(b)),
            (Self::Moved { cell, source, motion, .. }, RecordCell::Moved(b)) => {
                std::ptr::eq(cell.as_ptr(), std::sync::Arc::as_ptr(b))
                    || (std::ptr::eq(source.as_ptr(), std::sync::Arc::as_ptr(&b.source)) && *motion == b.motion)
            }
            (Self::Moved { cell, made, .. }, RecordCell::Ready(r)) => {
                made.as_ref().is_some_and(|m| std::ptr::eq(m.as_ptr(), std::sync::Arc::as_ptr(r)))
                    || cell.upgrade().is_some_and(|m| m.made.get().is_some_and(|m| std::sync::Arc::ptr_eq(m, r)))
            }
            (Self::Ready(r), RecordCell::Moved(m)) => m.made.get().is_some_and(|made| std::ptr::eq(r.as_ptr(), std::sync::Arc::as_ptr(made))),
            (Self::Held(a), RecordCell::Held(b)) => std::ptr::eq(a.as_ptr(), std::sync::Arc::as_ptr(b)),
            (Self::Held(_), _) | (_, RecordCell::Held(_)) => false,
        }
    }

    fn is_alive(&self) -> bool {
        match self {
            Self::Ready(r) => r.strong_count() > 0,
            Self::Moved { cell, source, made, .. } => {
                cell.strong_count() > 0 || source.strong_count() > 0 || made.as_ref().is_some_and(|m| m.strong_count() > 0)
            }
            Self::Held(h) => h.strong_count() > 0,
        }
    }
}

/// A weak identity for a [`Body`] ([`Body::weak_identity`]): matches the same body as
/// [`Body::same`] without keeping its B-rep record, display mesh, or kernel forms alive, while
/// preventing pointer reuse (ABA) as long as this key lives.
#[derive(Clone, Debug)]
pub struct WeakBodyIdentity {
    record: WeakRecord,
    mesh: Option<std::sync::Weak<crate::meshbody::TriMesh>>,
    color: Option<[f32; 3]>,
    paint: Option<std::sync::Weak<Paint>>,
    splits: Option<std::sync::Weak<Vec<Vec<Vec3>>>>,
    face_sources: Option<std::sync::Weak<Vec<Option<FaceSource>>>>,
    regularization_protected: bool,
}

impl WeakBodyIdentity {
    /// Whether the referenced body's geometry (record or mesh) is still alive anywhere.
    pub fn is_alive(&self) -> bool {
        self.record.is_alive() && self.mesh.as_ref().is_none_or(|m| m.strong_count() > 0)
    }

    /// Whether `body` is the same body as the one this identity came from ([`Body::same`]).
    pub fn matches(&self, body: &Body) -> bool {
        self.record.matches(&body.record)
            && match (&self.mesh, &body.mesh) {
                (Some(a), Some(b)) => std::ptr::eq(a.as_ptr(), std::sync::Arc::as_ptr(b)),
                (None, None) => true,
                _ => false,
            }
            && self.color == body.color
            && same_weak_shared(&self.paint, &body.paint)
            && same_weak_shared(&self.splits, &body.splits)
            && same_weak_shared(&self.face_sources, &body.face_sources)
            && self.regularization_protected == body.regularization_protected
    }
}

/// Heap bytes a record curve holds: kernel-api's plain read.
pub use solidcraft_kernel_api::brep_values::record_curve_heap_bytes;

/// A body's kernel forms as they were kept ([`Body::held_kernel_forms`]): held, so a release of
/// the body's forms meanwhile frees neither, and [`Body::restore_kernel_forms`] keeps them again.
#[derive(Clone, Default)]
pub(crate) struct HeldKernelForms {
    smlib: Option<std::sync::Arc<solidcraft_smlib::Brep>>,
    ops: Option<std::sync::Arc<(solidcore_ops::Body, solidcore_ops::Order)>>,
}

/// A body's kernel forms ([`Body::kernel_forms`]) without the body: what lets them go once the
/// body is only kept somewhere to find its result again. It keeps neither the body nor its forms.
#[derive(Clone, Debug)]
pub struct KernelForms {
    smlib: std::sync::Weak<FormCell<solidcraft_smlib::Brep, Refusal>>,
    ops: std::sync::Weak<FormCell<(solidcore_ops::Body, solidcore_ops::Order), OpsRefusal>>,
    /// Holds the body's heal ([`crate::validation::healed_once`]), which has forms of its own.
    known: std::sync::Weak<std::sync::Mutex<crate::validation::Known>>,
}

impl KernelForms {
    /// Lets the forms go, as [`Body::release_kernel_form`] does. Nothing when the body is gone.
    pub fn release(&self) {
        if let Some(cell) = self.smlib.upgrade() {
            cell.release();
        }
        if let Some(cell) = self.ops.upgrade() {
            cell.release();
        }
        if let Some(known) = self.known.upgrade() {
            drop(crate::validation::take_healed(&known));
        }
    }

    /// Whether a form is kept now, the body's or its heal's.
    pub fn held(&self) -> bool {
        self.smlib.upgrade().is_some_and(|cell| cell.holds())
            || self.ops.upgrade().is_some_and(|cell| cell.holds())
            || self.known.upgrade().is_some_and(|known| crate::validation::keeps_healed(&known))
    }

    /// Whether the body, with every clone of it, is gone: nothing is left to let go.
    pub fn gone(&self) -> bool {
        self.smlib.strong_count() == 0 && self.ops.strong_count() == 0
    }

    /// Has `count` go up whenever one of the forms is kept after it was let go: the body is in
    /// use again, and holds a form until it is let go once more.
    pub fn tell(&self, count: &std::sync::Arc<std::sync::atomic::AtomicU64>) {
        if let Some(cell) = self.smlib.upgrade() {
            cell.tell(count);
        }
        if let Some(cell) = self.ops.upgrade() {
            cell.tell(count);
        }
    }

    /// Whether these are `body`'s forms.
    pub fn of(&self, body: &Body) -> bool {
        std::ptr::eq(self.smlib.as_ptr(), std::sync::Arc::as_ptr(&body.smlib)) && std::ptr::eq(self.ops.as_ptr(), std::sync::Arc::as_ptr(&body.ops))
    }
}

/// A kernel form a body let go of ([`Body::take_kernel_form`]), of either kind: it is freed when
/// this is dropped, unless an operation is still using it.
pub type LetGoForm = std::sync::Arc<dyn std::any::Any + Send + Sync>;

/// The meshes made of one record (see [`Body::keeping_meshes`]), or its plans (see
/// [`Body::keeping_plans`]), by tolerance and angle. They answer only for that record: a copy
/// whose record was replaced makes its own.
#[derive(Debug)]
pub(crate) struct MeshMemo {
    record: std::sync::Arc<Brep>,
    made: Remembered,
    /// Meshes are kept ([`Body::keeping_meshes`]).
    meshes: bool,
    /// Plans are kept ([`Body::keeping_plans`]).
    pub(crate) plans: Option<Remembered<MadePlan>>,
}

/// A display plan solidcore-tess makes, its faces in trouble named in the log.
fn planned(make: impl FnOnce() -> solidcore_tess::Result<(solidcore_tess::TessPlan, solidcore_tess::PlanStats)>) -> Result<solidcore_tess::TessPlan> {
    let (plan, stats) = guard("mesh", || make().map_err(crate::tess_error))?;
    // A face filled leniently has no hole on screen, but its pcurves or seams are still wrong:
    // it is reported, never silent.
    for f in &stats.lenient {
        log::warn!("display plan: face {} filled leniently in (u, v), a defect in its pcurves or seams: {}", f.face, f.reason);
    }
    // A face no method plans is left out (no triangles; `unmeshed_faces` counts it) and named.
    for f in &stats.unmeshed {
        log::warn!("display plan: face {} left out of the mesh: {}", f.face, f.reason);
    }
    Ok(plan)
}

/// A display plan a body made: solidcore-tess's plan, which the body evaluates, and the plain
/// data handed out for it ([`Body::mesh_plan_shared`]), copied from it once when first asked
/// for. [`Body::mesh_of`] given that data evaluates this plan, without copying it back.
#[derive(Debug)]
pub(crate) struct MadePlan {
    plan: solidcore_tess::TessPlan,
    data: std::sync::OnceLock<std::sync::Arc<solidcraft_kernel_api::TessPlan>>,
}

impl MadePlan {
    fn new(plan: solidcore_tess::TessPlan) -> Self {
        MadePlan { plan, data: std::sync::OnceLock::new() }
    }

    /// The plan as plain data, the same allocation every time.
    fn data(&self) -> std::sync::Arc<solidcraft_kernel_api::TessPlan> {
        self.data.get_or_init(|| std::sync::Arc::new(self.plan.to_data())).clone()
    }

    /// Whether `data` is the plain data this plan handed out.
    fn handed_out(&self, data: &solidcraft_kernel_api::TessPlan) -> bool {
        self.data.get().is_some_and(|d| std::ptr::eq(&**d, data))
    }

    /// [`MadePlan::data`] of a plan nothing else holds (not kept): moved into plain data,
    /// not copied.
    fn into_data(made: std::sync::Arc<Self>) -> std::sync::Arc<solidcraft_kernel_api::TessPlan> {
        match std::sync::Arc::try_unwrap(made) {
            Ok(MadePlan { plan, data }) => data.into_inner().unwrap_or_else(|| std::sync::Arc::new(plan.into_data())),
            Err(kept) => kept.data(),
        }
    }
}

/// `plan` moved by the rotation and translation `m` (by columns, the translation in `m[3]`):
/// solidcore-tess's [`solidcore_tess::TessPlan::transformed_data`], so a part placed many times
/// is planned once. Only for proper rigid motions (a reflection would turn the triangles inside
/// out; the caller checks).
pub fn transformed_plan(plan: &solidcraft_kernel_api::TessPlan, m: &[[f64; 4]; 4]) -> solidcraft_kernel_api::TessPlan {
    solidcore_tess::TessPlan::transformed_data(plan, m)
}

/// Meshes a [`MeshMemo`] keeps at most (the finest other than the newest goes first): a display plan and the four
/// finer ones view-dependent refinement makes of it (the application's `MAX_REFINE`), so a
/// refinement never pushes out the plan every copy of a part is drawn from (#32123). Each step
/// halves the chord, so a plan at most about doubles per step and the four refinements weigh at
/// most about 30 display plans, which four places could hold before; the fifth adds one plan.
const MEMO_MESHES: usize = 5;

/// Meshes (or their plans) kept for reuse, by tolerance (see [`remembered`]). It reads as the
/// list of those made, locked only to find or keep one, never while one is made.
#[derive(Debug)]
pub(crate) struct Remembered<T = Mesh> {
    made: std::sync::Mutex<Vec<((u64, u64), std::sync::Arc<T>)>>,
    /// A cell for each tolerance being made: its maker holds the cell while making it, and
    /// threads asking for that tolerance wait on the cell, not on the list.
    making: std::sync::Mutex<Vec<((u64, u64), std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<T>>>>)>>,
}

impl<T> Default for Remembered<T> {
    fn default() -> Self {
        Remembered { made: std::sync::Mutex::new(Vec::new()), making: std::sync::Mutex::new(Vec::new()) }
    }
}

impl<T> Remembered<T> {
    /// What is kept now, in a list of its own: the same allocations, not copies.
    fn share(&self) -> Self {
        let made = self.made.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        Remembered { made: std::sync::Mutex::new(made), making: std::sync::Mutex::new(Vec::new()) }
    }
}

impl<T> std::ops::Deref for Remembered<T> {
    type Target = std::sync::Mutex<Vec<((u64, u64), std::sync::Arc<T>)>>;
    fn deref(&self) -> &Self::Target {
        &self.made
    }
}

/// The mesh (or plan) at `t` from `kept`, made by `make` and kept if it isn't there (at most
/// [`MEMO_MESHES`], the finest other than the newest left out, so the next copy asking for it finds it). Threads asking for the same mesh wait for it rather
/// than make it too; making it holds neither `kept`'s list nor another tolerance's making, so a
/// thread asking for another tolerance (the window, for a copy's display plan, while a
/// refinement plans the part finer) does not wait for it (#32123).
fn remembered<T>(kept: &Remembered<T>, t: &MeshTolerance, make: impl FnOnce() -> Result<T>) -> Result<std::sync::Arc<T>> {
    let key = t.key();
    let cell = {
        let Ok(made) = kept.made.lock() else { return make().map(std::sync::Arc::new) };
        if let Some((_, m)) = made.iter().find(|(k, _)| *k == key) {
            return Ok(m.clone());
        }
        let Ok(mut making) = kept.making.lock() else { return make().map(std::sync::Arc::new) };
        if let Some((_, cell)) = making.iter().find(|(k, _)| *k == key) {
            cell.clone()
        } else {
            let cell = std::sync::Arc::default();
            making.push((key, std::sync::Arc::clone(&cell)));
            cell
        }
    };
    // The first thread to take the cell makes it; one whose maker failed makes it in turn.
    let mut slot = cell.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(m) = slot.as_ref() {
        return Ok(m.clone());
    }
    let m = std::sync::Arc::new(make()?);
    *slot = Some(m.clone());
    if let Ok(mut made) = kept.made.lock() {
        made.push((key, m.clone()));
        if made.len() > MEMO_MESHES
            && let Some(finest) = made.iter().enumerate().filter(|(_, (k, _))| *k != key).min_by_key(|(_, (k, _))| *k).map(|(i, _)| i)
        {
            made.remove(finest);
        }
        if let Ok(mut making) = kept.making.lock() {
            making.retain(|(_, c)| !std::sync::Arc::ptr_eq(c, &cell));
        }
    }
    Ok(m)
}

#[cfg(test)]
std::thread_local! {
    /// Plans solidcore made on this thread, not those found kept ([`plans_made`]).
    static PLANS_MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Run `f`; its answer and how many times it had a body planned on this thread.
#[cfg(test)]
pub(crate) fn plans_made<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let before = PLANS_MADE.with(std::cell::Cell::get);
    let answer = f();
    (answer, PLANS_MADE.with(std::cell::Cell::get) - before)
}

/// The display mesh of a body that several placed copies show (see `Body::display_of`): the
/// body, and its mesh and plan once made.
#[derive(Debug)]
pub(crate) struct SharedDisplay {
    pub(crate) original: Body,
    meshes: Remembered,
    plans: Remembered<MadePlan>,
}

impl SharedDisplay {
    /// The display of `original`, starting from the plans it keeps ([`Body::keeping_plans`]): an
    /// imported part placed many times is drawn from the plan its import's check made.
    pub(crate) fn new(original: Body) -> Self {
        let plans = original.memo().and_then(|memo| memo.plans.as_ref()).map(Remembered::share).unwrap_or_default();
        SharedDisplay { original: Body { display_of: None, meshes: None, ..original }, meshes: Remembered::default(), plans }
    }

    /// The original's mesh at `t`. When its plan at `t` is made already (the viewport asks for
    /// a copy's display plan before its mesh), the mesh is that plan's, to the bit the one
    /// planning the original again gives: the part is planned once, not a second time for its
    /// mesh. A plan being made meanwhile (its lock held) is not waited for.
    fn original_mesh(&self, t: &MeshTolerance) -> Result<Mesh> {
        let key = t.key();
        let planned = self.plans.try_lock().ok().and_then(|made| made.iter().find(|(k, _)| *k == key).map(|(_, plan)| plan.clone()));
        match planned {
            Some(plan) => crate::mesh_cache::mesh(&self.original, t, || self.original.mesh_of_made(&plan)),
            None => self.original.mesh_untimed(t),
        }
    }
}

/// The display one body shares with its placed copies (see [`Body::display_share`]), so a
/// saved design can store the part once and give its copies the same display again.
#[derive(Clone, Debug)]
pub struct DisplayShare(std::sync::Arc<SharedDisplay>);

impl DisplayShare {
    pub fn new(original: Body) -> Self {
        DisplayShare(std::sync::Arc::new(SharedDisplay::new(original)))
    }
    /// The body whose display the copies show.
    pub fn original(&self) -> &Body {
        &self.0.original
    }
    /// Identity: copies that show the same display have the same id.
    pub fn id(&self) -> usize {
        std::sync::Arc::as_ptr(&self.0) as usize
    }
}

/// `m` placed by the rigid matrix `t` (by columns, translation in `t[3]`, as the kernel's
/// transforms take it): positions, normals and edge polylines move, everything indexed stays.
/// `None` for anything but a rotation and translation (a reflection would turn the triangles
/// inside out).
pub fn placed_mesh(m: &Mesh, t: &[[f64; 4]; 4]) -> Option<Mesh> {
    let r = |v: Vec3, w: f64| {
        Vec3::new(
            t[0][0] * v.x + t[1][0] * v.y + t[2][0] * v.z + w * t[3][0],
            t[0][1] * v.x + t[1][1] * v.y + t[2][1] * v.z + w * t[3][1],
            t[0][2] * v.x + t[1][2] * v.y + t[2][2] * v.z + w * t[3][2],
        )
    };
    crate::placement::Rigid::of_matrix(t)?;
    Some(Mesh {
        positions: m.positions.iter().map(|p| r(*p, 1.0)).collect(),
        normals: m.normals.iter().map(|n| r(*n, 0.0)).collect(),
        edges: m.edges.iter().map(|e| e.iter().map(|p| r(*p, 1.0)).collect()).collect(),
        ..m.clone()
    })
}

/// Where each face of a body came from, for its name: kernel-api's values, the application's words.
pub use solidcraft_kernel_api::face_sources::{CapSignature, FaceSource};
type FaceSources = std::sync::Arc<Vec<Option<FaceSource>>>;

/// How a body looks beyond its colour, and its faces and edges as the application sees them:
/// kernel-api's values, moved unchanged so a build with no kernel names them too.
pub use solidcraft_kernel_api::body_values::{EdgeInfo, FaceInfo};
pub use solidcraft_kernel_api::look::{COLOUR_NAME_MAX, FacePaint, Paint, colour_name};

/// A physical material as a STEP file states it: kernel-api's value, so a build with no kernel
/// names it too.
pub use solidcraft_kernel_api::body_values::PhysicalMaterial;

/// How closely [`Body::mesh`] follows the exact surfaces, and the facet angle a viewport draws
/// at: the mesher's own (solidcore-tess).
pub use solidcore_tess::{DISPLAY_ANGLE, MeshTolerance};
/// How [`Body::export_mesh`] meshes (the mesh path's spec and its default smallest angle), and what it reports.
pub use solidcraft_kernel_api::mesh_export::{CurvedFaces, FaceModes, MESH_MIN_ANGLE, MeshSpec, PlanStats, PlanarFaces, ShapeLimit, Unshaped};

pub(crate) fn v3(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

pub(crate) fn polyline_mid(pts: &[Vec3]) -> (Vec3, f64) {
    let len: f64 = pts.windows(2).map(|w| w.first().zip(w.get(1)).map(|(a, b)| a.dist(*b)).unwrap_or(0.0)).sum();
    let mut acc = 0.0;
    for w in pts.windows(2) {
        if let (Some(a), Some(b)) = (w.first(), w.get(1)) {
            let l = a.dist(*b);
            if acc + l >= len * 0.5 && l > 0.0 {
                return (a.lerp(*b, (len * 0.5 - acc) / l), len);
            }
            acc += l;
        }
    }
    (pts.first().copied().unwrap_or_default(), len)
}

/// Deflection of the coarse mesh `unmeshed_faces` counts on: coarse enough for a large body,
/// fine enough that a small one still meshes.
fn coarse_tolerance(span: f64) -> f64 {
    (span * 0.01).clamp(1e-3, 1.0)
}

/// The tolerance a body of size `size` is displayed at: a chord of a thousandth of it, at least
/// a micron, and [`DISPLAY_ANGLE`]. The display mesh (`ModelBody::mesh`) and the viewport's plan
/// at Normal quality are made at it.
pub fn display_tolerance(size: f64) -> MeshTolerance {
    MeshTolerance { chord: (size * 1e-3).max(1e-3), angle: Some(DISPLAY_ANGLE) }
}

/// How far [`Body::planar_edges`] lets a piece lie from its edge's curve on a part of size
/// `size` (mm): `(size * 1e-7).max(1e-9) * 10`. The three numbers are this kernel's
/// conventions, set when exact edge projection came in, not derived from one bound:
/// - `1e-7` of the size is the relative resolution the kernel treats as one point on a part of
///   that size (the same fraction sets `blend_variable`'s edge tolerance and `delete_face`'s
///   point match), far above f64 rounding (about 2e-16 of the size) so that evaluating,
///   intersecting and refitting a curve stays inside it;
/// - `1e-9` mm is the floor for a size that gives no scale (an empty or degenerate box), so the
///   tolerance is never zero;
/// - `10` is the margin over that resolution for a projected or fitted piece, whose ends come
///   from separate evaluations of the curve and of its fit, so that an exact edge is not refused
///   (solidcore's `planar_edges_tolerance` uses the same factor).
pub(crate) fn planar_edges_tolerance_at(size: f64) -> f64 {
    (size * 1e-7).max(1e-9) * 10.0
}

/// How far an edge held as a spline may keep from a circle and still be read as round, on a part
/// of size `size` (mm): `(size * 1e-7).max(1e-9) * 100`, ten times [`planar_edges_tolerance_at`].
/// [`crate::edge_circle`] takes a curve whose points lie this near the circle through its start,
/// middle and end as that circle, and [`Body::end_tangent_circle_projection`] takes an edge that
/// keeps this near the circle its ends and end directions give as that one. Only the tolerance is
/// shared: on a variable round's end, which bulges off the ball it ends on, the two are different
/// circles (R2.998451 and R3 on the R3 end of a round along 80 mm that holds 5 to halfway, then
/// shrinks to 3).
pub(crate) fn round_edge_tolerance_at(size: f64) -> f64 {
    (size * 1e-7).max(1e-9) * 100.0
}

/// Box diagonal of a record's vertices and points along its edges (0 when it has none or no
/// finite extent). The edges count: SMLib closes a sphere, a cylinder or a torus along seams, so
/// its vertices alone can be two poles or a single point (a torus came out 1 mm across, and its
/// display mesh at a hundredth of that took 214 720 triangles). Points on the edges, not their
/// control hulls: a rational edge's control points can lie far off it.
fn span_of(record: &Brep) -> f64 {
    let mut bounds: Aabb3 = record.vertices.iter().map(|v| v3(v.point)).collect();
    for e in &record.edges {
        if let Ok(c) = solidcore_ops::eval_curve::ExactCurve::read(e.parameters()) {
            let [t0, t1] = e.interval;
            for i in 1..4 {
                if let Some(p) = c.point(t0 + (t1 - t0) * f64::from(i) / 4.0)
                    && p.is_finite()
                {
                    bounds.add(p);
                }
            }
        }
    }
    let d = if bounds.is_empty() { 0.0 } else { bounds.diagonal() };
    if d.is_finite() && d > 0.0 { d } else { 0.0 }
}

/// [`span_of`] of a body another kernel holds, from what its kernel gives: its topology's
/// vertices and three points along each edge's curve. `None` when the kernel gives no topology,
/// or no point or curve where it is asked (the record's would have to be made); an edge whose
/// curve it cannot evaluate is passed over, as [`span_of`] passes over one in a record.
fn held_span(body: &dyn solidcraft_kernel_api::HeldBody) -> Option<f64> {
    use solidcraft_kernel_api::{HeldLoop, HeldShell};
    let topology = body.topology()?.ok()?;
    let mut vertices: std::collections::BTreeSet<u64> = topology.edges.iter().flat_map(|e| e.vertices).collect();
    for face in &topology.faces {
        vertices.extend(face.loops.iter().filter_map(|l| match l {
            HeldLoop::Vertex(v) => Some(*v),
            HeldLoop::Edges(_) => None,
        }));
    }
    for region in &topology.regions {
        vertices.extend(region.shells.iter().filter_map(|s| match s {
            HeldShell::Vertex { vertex } => Some(*vertex),
            HeldShell::Faces { .. } | HeldShell::Wire { .. } => None,
        }));
    }
    let mut bounds = Aabb3::EMPTY;
    for v in vertices {
        bounds.add(v3(body.vertex_point(v)?.ok()?));
    }
    for e in &topology.edges {
        let Ok(c) = body.edge_curve(e.id)? else { continue };
        let [t0, t1] = c.interval();
        for i in 1..4 {
            if let Some(p) = c.point(t0 + (t1 - t0) * f64::from(i) / 4.0).map(v3)
                && p.is_finite()
            {
                bounds.add(p);
            }
        }
    }
    let d = if bounds.is_empty() { 0.0 } else { bounds.diagonal() };
    Some(if d.is_finite() && d > 0.0 { d } else { 0.0 })
}

/// Equal shared values: the same allocation (a clone of the body), else equal contents.
fn same_shared<T: PartialEq>(a: &Option<std::sync::Arc<T>>, b: &Option<std::sync::Arc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b) || a == b,
        (None, None) => true,
        _ => false,
    }
}

/// Weak counterpart to [`same_shared`]: same allocation without touching refcounts, else upgrade
/// and compare contents if still alive.
fn same_weak_shared<T: PartialEq>(a: &Option<std::sync::Weak<T>>, b: &Option<std::sync::Arc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => std::ptr::eq(a.as_ptr(), std::sync::Arc::as_ptr(b)) || a.upgrade().is_some_and(|a| &a == b),
        (None, None) => true,
        _ => false,
    }
}

/// `record`, checked to be a body's: valid structure (references, loops, regions,
/// canonical order) and at least one face. A solid's faces bound material; a surface body's lie
/// in open shells.
pub(crate) fn solid_record(record: Brep) -> Result<Brep> {
    #[cfg(test)]
    path_counts::SOLID_RECORD.with(|c| c.set(c.get() + 1));
    // The record validator exposes its reason as a static string. Identify the
    // ceiling check here so pattern evaluation can give advice for that failure.
    solidcore_ops::record_check::validate_built(&record).map_err(|e| match e.0 {
        crate::BREP_COORDINATE_CEILING => KernelError::CoordinateCeiling,
        _ => KernelError::Invalid(e.to_string()),
    })?;
    if record.faces.is_empty() {
        return Err(KernelError::Failed("empty result".into()));
    }
    Ok(record)
}

/// Counts of the work an import of linked bodies does ([`Body::own_record_and_body`]), for the
/// tests that pin them: a count, not a time. Per thread, so tests do not mix.
#[cfg(test)]
pub(crate) mod path_counts {
    use std::cell::Cell;
    thread_local! {
        /// Calls of [`super::solid_record`].
        pub(crate) static SOLID_RECORD: Cell<usize> = const { Cell::new(0) };
        /// Clones of a [`super::Brep`] made on the import path.
        pub(crate) static BREP_CLONES: Cell<usize> = const { Cell::new(0) };
    }
    /// The two counts (record checks, record clones), then both back to zero.
    pub(crate) fn take() -> (usize, usize) {
        (SOLID_RECORD.with(|c| c.replace(0)), BREP_CLONES.with(|c| c.replace(0)))
    }
}

/// The record of no solid: only the infinite region.
pub(crate) fn empty_record() -> Brep {
    Brep {
        version: brep::VERSION,
        tolerance: 1e-6,
        regions: vec![brep::Region { shells: Vec::new(), void: false }],
        shells: Vec::new(),
        faces: Vec::new(),
        edges: Vec::new(),
        vertices: Vec::new(),
    }
}

/// Why SMLib refuses a body, and the face it refuses on its own when one does: kernel-api's value,
/// so a build with no kernel names it too ([`refusal_of`] finds it).
pub use solidcraft_kernel_api::body_values::Refusal;

/// One seam's extremes from solidcore's report, judged at `tolerances` as solidcore judges the
/// stations (each largest value at most its tolerance), for the angle and the curvature only;
/// `None` when no station measured them.
pub(crate) fn seam_extreme(
    seam: &solidcore_ops::continuity::SeamReport,
    tolerances: &solidcore_ops::continuity::ContinuityTolerances,
) -> Option<SeamExtreme> {
    let worst = |order: usize| seam.worst.get(order).and_then(|&i| seam.stations.get(i));
    let (angle, jump) = (worst(1)?, worst(2)?);
    Some(SeamExtreme {
        edge: seam.edge,
        normal_angle_deg: angle.normal_angle_deg,
        curvature_jump_per_mm: jump.curvature_jump_per_mm,
        // a value that is not a number fails, as it fails solidcore's order
        smooth_at_stations: angle.normal_angle_rad <= tolerances.angle_rad && jump.curvature_jump_per_mm <= tolerances.curvature_per_mm,
        kink_proved: seam.g1_all_along == solidcore_ops::continuity::G1AllAlong::NotTangent,
    })
}

/// The record's faces as a ray's hit reads them, with how far a hit may lie off a face's surface
/// ([`Body::fire_rays`]): read at the first hit on the body and kept (#24499). The faces share
/// the body's record rather than copy it, so what is kept beside it is each face's side in its
/// shell and the distance. A failed read is not kept.
#[derive(Default)]
pub(crate) struct RayFaces(std::sync::Mutex<Option<std::sync::Arc<(crate::blend::Faces, f64)>>>);

impl std::fmt::Debug for RayFaces {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RayFaces")
    }
}

pub use solidcraft_kernel_api::body_values::{PointClass, RayPick};

/// SMLib's class of a point as the kernel's.
fn point_class(c: solidcraft_smlib::PointClass) -> PointClass {
    match c {
        solidcraft_smlib::PointClass::Inside => PointClass::Inside,
        solidcraft_smlib::PointClass::Outside => PointClass::Outside,
        solidcraft_smlib::PointClass::OnBoundary => PointClass::OnBoundary,
    }
}

/// solidcore's location of a point, a region it is unsure of named as that and never read as
/// material or as outside.
pub(crate) fn point_location(l: solidcore_ops::PointLocation) -> solidcraft_kernel_api::points::PointLocation {
    use solidcore_ops::PointLocation as Found;
    use solidcraft_kernel_api::points::PointLocation;
    match l {
        Found::Inside => PointLocation::Inside,
        Found::Outside => PointLocation::Outside,
        Found::OnBoundary => PointLocation::On,
        Found::Unsure { .. } => PointLocation::Undecided,
    }
}

/// Refuses a point to classify with a coordinate that is not finite.
fn finite_point(p: Vec3) -> Result<()> {
    if p.x.is_finite() && p.y.is_finite() && p.z.is_finite() {
        return Ok(());
    }
    Err(KernelError::Invalid(format!("point classification: the point {p} is not finite")))
}

/// A body's retained exact form as the holder of its [`solidcore_ops::BodyQueries`].
#[derive(Debug)]
struct FormBody(OpsForm);

impl std::borrow::Borrow<solidcore_ops::Body> for FormBody {
    fn borrow(&self) -> &solidcore_ops::Body {
        &self.0.0
    }
}

/// The body behind [`Body::queries`]. [`Body::face_hits_by_ray`] and [`Body::classify_point`] are
/// this for one question; what a call sets up of the kernel's forms of the body (its search
/// structures, its faces' caches, the classifier) is kept for the next.
#[derive(Debug)]
struct QueriesOf<'a> {
    body: &'a Body,
    /// The form the rays are cast at, with the kernel's session on it, which keeps the rays'
    /// search structures and face caches.
    rays: Option<(OpsForm, solidcore_ops::BodyQueries<FormBody>)>,
    points: Option<solidcraft_smlib::PointQueries>,
}

impl<'a> QueriesOf<'a> {
    fn new(body: &'a Body) -> QueriesOf<'a> {
        QueriesOf { body, rays: None, points: None }
    }
}

impl solidcraft_kernel_api::BodyQueries for QueriesOf<'_> {
    fn face_hits_by_ray(&mut self, origin: [f64; 3], direction: [f64; 3]) -> Result<Vec<solidcraft_kernel_api::FaceHit>> {
        let body = self.body;
        if body.held_body().is_some() {
            let finite = origin.iter().chain(&direction).all(|v| v.is_finite());
            if !finite || direction.iter().all(|v| *v == 0.0) {
                return Err(KernelError::Invalid("faces along a ray: the ray is not a finite point and direction".into()));
            }
        }
        if let Some(hits) = body.held_answer(|h| h.ray(origin, direction)) {
            // Nearest first, finite only, as solidcore's answer is.
            let mut hits: Vec<_> = hits
                .map_err(KernelError::from)?
                .into_iter()
                .filter(|h| h.distance.is_finite() && h.point.iter().all(|v| v.is_finite()))
                .map(|h| {
                    let face = body
                        .held_face_index(h.face)
                        .ok_or_else(|| KernelError::Invalid(format!("a ray met face {}, which the body does not have", h.face)))?;
                    Ok(solidcraft_kernel_api::FaceHit { face, ..h })
                })
                .collect::<Result<_>>()?;
            hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
            return Ok(hits);
        }
        // a ray past the body's box meets no face of it: no exact form is made to say so (a spot's line
        // through its stack is asked of every part of the model)
        let usable = origin.iter().chain(&direction).all(|v| v.is_finite()) && direction.iter().any(|v| *v != 0.0);
        if usable && !body.is_mesh() && !body.ray_meets_exact_bounds(Vec3::from(origin), Vec3::from(direction)) {
            return Ok(Vec::new());
        }
        let (form, queries) = match &mut self.rays {
            Some(rays) => rays,
            none => {
                let form = body.exact_form("faces along a ray")?;
                none.insert((form.clone(), solidcore_ops::BodyQueries::new(FormBody(form))))
            }
        };
        // (under the job's stop token: a direct ops call has none of its own)
        let hits =
            crate::watch::under_stop(|| queries.face_hits_by_ray(&form.1, origin, direction)).map_err(|e| ops_failure("faces along a ray", e))?;
        Ok(hits
            .into_iter()
            .map(|h| solidcraft_kernel_api::FaceHit { face: h.face, point: h.point, distance: h.distance, enters: h.enters })
            .collect())
    }

    fn classify_point(&mut self, p: Vec3) -> Result<PointClass> {
        let body = self.body;
        if body.mesh.is_some() {
            return body.classify_point(p);
        }
        let _span = solidcraft_profile::span("kernel", "classify_point");
        finite_point(p)?;
        if let Some(class) = body.held_answer(|h| h.classify([p.x, p.y, p.z])) {
            return Ok(match class? {
                solidcraft_kernel_api::ClassifiedPoint::Inside => PointClass::Inside,
                solidcraft_kernel_api::ClassifiedPoint::Outside => PointClass::Outside,
                solidcraft_kernel_api::ClassifiedPoint::On { .. } => PointClass::OnBoundary,
            });
        }
        // Its kernel's side of the point, with no face named, before its record is made.
        if let Some(class) = body.held_answer(|h| h.point_class([p.x, p.y, p.z])) {
            return class.map_err(KernelError::from);
        }
        let points = match &mut self.points {
            Some(points) => points,
            none => none.insert(solidcraft_smlib::PointQueries::of_body(body.smlib()?)),
        };
        let class = points.classify_point([p.x, p.y, p.z]).map_err(|e| crate::smlib_error("SMLib point classification", e))?;
        Ok(point_class(class))
    }
}

/// The kind of surface a face lies on, as a person modelling would name it: the interface's.
pub use solidcraft_kernel_api::op_values::SurfaceKind;

/// Whether a face lies in a plane, for a sketch on it ([`Body::sketch_plane_of_face`]):
/// kernel-api's value.
pub use solidcraft_kernel_api::body_values::SketchPlane;

/// Most faces sent into SMLib one by one to find the one it refuses.
const MAX_REFUSAL_PROBES: usize = 20_000;

/// The refusal of `record` for `error`, with the face SMLib refuses on its own.
pub(crate) fn refusal_of(record: &Brep, error: &solidcraft_smlib::Error) -> Refusal {
    if let solidcraft_smlib::Error::Internal(why) = error {
        return Refusal { face: None, surface: None, why: why.clone(), internal: true };
    }
    let _span = solidcraft_profile::span("kernel", "smlib_refusal_face");
    // It is kept with the body for every later reader: a stopped job's probes must not decide it.
    let face = solidcraft_smlib::stop::unstoppable(|| {
        let alone = |f: usize| crate::surfaces::Parts::of(record, &[(f, false)]).and_then(|p| p.canonical()).map(|c| c.brep);
        (record.faces.len() <= MAX_REFUSAL_PROBES)
            .then(|| (0..record.faces.len()).find(|&f| alone(f).is_ok_and(|r| solidcraft_smlib::Brep::from_record(&r, true).is_err())))
            .flatten()
    });
    let surface = face.and_then(|f| record.faces.get(f)).map(|f| surface_kind(&f.surface));
    Refusal { face, surface, why: error.to_string(), internal: false }
}

/// The kind of surface `surface` is, as a person modelling would name it.
pub(crate) fn surface_kind(surface: &solidcore_record::brep::Surface) -> SurfaceKind {
    use solidcore_record::brep::Surface as S;
    match surface {
        S::Plane { .. } | S::PlaneThrough { .. } => SurfaceKind::Plane,
        S::Cylinder { .. } => SurfaceKind::Cylinder,
        S::Cone { .. } => SurfaceKind::Cone,
        S::Sphere { .. } | S::BallPatch { .. } => SurfaceKind::Sphere,
        S::Torus { .. } => SurfaceKind::Torus,
        S::Spline { .. } | S::RationalSpline { .. } | S::PlacedRevolution { .. } | S::Blend { .. } | S::Sweep { .. } => SurfaceKind::Freeform,
    }
}

/// A record prepared for hidden lines with [`OUTLINE_TRIM_SAMPLES`].
#[derive(Default)]
pub(crate) struct OutlinePrep {
    /// All of it, or `None` when it could not be ([`Body::outline_prepared`]).
    whole: std::sync::OnceLock<Option<std::sync::Arc<crate::hlr::Prepared>>>,
    /// The faces asked for one by one so far ([`Body::outline_prepared_for`]).
    faces: std::sync::Mutex<Option<std::sync::Arc<crate::hlr::Prepared>>>,
}

/// How a record is prepared for its outline: with [`OUTLINE_TRIM_SAMPLES`] on one thread.
fn outline_options() -> crate::hlr::Options {
    crate::hlr::Options { trim_samples: OUTLINE_TRIM_SAMPLES, threads: 1, ..crate::hlr::Options::default() }
}

impl std::fmt::Debug for OutlinePrep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.whole.get().is_some() { "OutlinePrep(made)" } else { "OutlinePrep" })
    }
}

/// Boundary samples per curve piece of the faces' trims when a body is prepared for its outline
/// ([`Body::outline_prepared`]): kernel-api's, so a build without solidcore names it too.
pub use solidcraft_kernel_api::hlr::OUTLINE_TRIM_SAMPLES;

/// Points measured per kernel pass by [`Body::faces_at_points`] and [`Body::faces_and_dists_at`]:
/// a pass holds a distance per face for each of its points, so this bounds its memory.
const NEAR_POINTS_PER_PASS: usize = 64;

/// The nearest of the faces answered near a point, as `(distance, face)`; the first in face order
/// on a tie.
fn nearest(near: impl IntoIterator<Item = (usize, f64)>) -> Option<(f64, usize)> {
    near.into_iter().map(|(f, d)| (d, f)).min_by(|a, b| a.0.total_cmp(&b.0))
}

/// The face holding a point within `tolerance`, from the faces answered near it
/// ([`Body::face_at_point`]).
fn holding(near: Vec<(usize, f64)>, tolerance: f64) -> Option<usize> {
    nearest(near).filter(|(d, _)| *d <= tolerance).map(|(_, face)| face)
}

/// The nearest face within `tol` of a point, from the faces answered near it
/// ([`Body::face_and_dist_at`]).
fn nearest_within(near: Vec<(usize, f64)>, tol: f64) -> Option<(f64, usize)> {
    nearest(near.into_iter().filter(|(_, d)| *d <= tol))
}

/// The relative accuracy [`Body::face_area`] asks solidcore for. Its estimate is cautious: on a
/// cut sphere 1e-6 already lands within 1e-15 of the exact area; 1e-8 keeps a margin for other
/// surfaces at about 2 ms for a sphere face (#22556).
pub const FACE_AREA_ACCURACY: f64 = 1e-8;

/// The relative accuracy [`Body::face_centroid`], and so [`Body::faces`], asks solidcore for.
/// The face list integrates every face of a body, so this one is coarser than
/// [`FACE_AREA_ACCURACY`]: on a plate with four modeled M6x0.5 threads (258 faces, 108 of them
/// cylinder strips between helical trims), every face's area and centroid at 1e-6 matched the
/// 1e-8 values within 3e-15 relative and 4e-15 mm, in a seventh of the time (0.73 s against
/// 4.9 s for all of them); 1e-5 to 1e-3 were no faster (#34711).
pub const FACE_CENTROID_ACCURACY: f64 = 1e-6;

/// solidcore's answer for a face's area and centroid as [`Body::face_centroid`] gives it: `None`
/// for a face of no area or one the kernel refuses to measure.
fn read_centroid(found: solidcore_ops::Result<solidcore_ops::FaceCentroid>) -> Result<Option<(f64, Vec3)>> {
    match found {
        Ok(c) if c.area > 0.0 => Ok(Some((c.area, Vec3::new(c.centroid[0], c.centroid[1], c.centroid[2])))),
        Ok(_) | Err(solidcore_ops::Error::Argument | solidcore_ops::Error::Refused { .. }) => Ok(None),
        Err(e) => Err(ops_failure("face centroid", e)),
    }
}

/// Most pairs of pieces [`Body::apart_by`] splits before it gives the question up.
const APART_SPLITS: usize = 1 << 13;

impl Body {
    /// Whether this body's lazily placed record has been moved: a placement's geometry was
    /// needed exactly ([`crate::ops::transform_matrix`]). Derived from the move's own state, so
    /// a body's answer is its own, whatever else the process moves beside it (#19922).
    pub fn lazy_move_made(&self) -> bool {
        matches!(&self.record, RecordCell::Moved(m) if m.made.get().is_some())
    }

    /// The record prepared for hidden lines ([`crate::hlr::prepare`] with
    /// [`OUTLINE_TRIM_SAMPLES`] on one thread), as a whole-body projection traces its outline:
    /// made the first time it is asked for and shared by clones, which share the record. None
    /// for a mesh body and when the record cannot be prepared.
    pub fn outline_prepared(&self) -> Option<&crate::hlr::Prepared> {
        self.outline
            .whole
            .get_or_init(|| {
                if self.is_mesh() {
                    return None;
                }
                crate::hlr::prepare(self.record(), &outline_options()).ok().map(std::sync::Arc::new)
            })
            .as_deref()
    }

    /// The record prepared for the silhouettes of `face` ([`crate::hlr::prepare_face`]), for a
    /// sketch that follows one face: the whole record when that is made already
    /// ([`Body::outline_prepared`]), else this face with those asked for before, which are not made
    /// ready again. Shared by clones as the whole is. `face` is one of the body's. None for a mesh
    /// body and when the record cannot be prepared.
    pub fn outline_prepared_for(&self, face: usize) -> Option<std::sync::Arc<crate::hlr::Prepared>> {
        if let Some(whole) = self.outline.whole.get() {
            return whole.clone();
        }
        if self.is_mesh() {
            return None;
        }
        let record = self.record();
        let mut faces = self.outline.faces.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(made) = faces.as_ref().filter(|p| p.prepared_face(face)) {
            return Some(made.clone());
        }
        let made = std::sync::Arc::new(crate::hlr::prepare_face(record, face, faces.as_deref(), &outline_options()).ok()?);
        *faces = Some(made.clone());
        Some(made)
    }

    /// A body with `record` and nothing else set.
    pub(crate) fn bare(record: Brep, mesh: Option<std::sync::Arc<crate::meshbody::TriMesh>>) -> Body {
        let size = span_of(&record);
        Body {
            record: std::sync::Arc::new(record).into(),
            placing: std::sync::Arc::default(),
            smlib: std::sync::Arc::default(),
            ops: std::sync::Arc::default(),
            outline: std::sync::Arc::default(),
            size,
            volume: Some(std::sync::Arc::new(std::sync::Mutex::new(None))),
            mass: std::sync::Arc::default(),
            bounds: std::sync::Arc::new(std::sync::Mutex::new(None)),
            ray_kept: std::sync::Arc::default(),
            ray_faces: std::sync::Arc::default(),
            faces_measured: std::sync::Arc::default(),
            mesh,
            color: None,
            import_note: None,
            paint: None,
            material: None,
            splits: None,
            face_sources: None,
            regularization_protected: false,
            rounds_extended: None,
            history: None,
            display_of: None,
            meshes: None,
            unchecked: None,
            rounds: None,
            known: std::sync::Arc::default(),
        }
    }

    /// This body with the step `what` (and `operands`) it was decoded from, whose check that step
    /// left to the end of its feature ([`crate::validation::check_kept`]).
    pub(crate) fn left_unchecked(self, what: &str, operands: &[&Body]) -> Body {
        let unchecked = crate::validation::Unchecked::new(&self.record, what, operands);
        Body { unchecked: Some(std::sync::Arc::new(unchecked)), ..self }
    }

    /// This body, its check left to the feature's end, with the reason `fold` to give should that
    /// check refuse it. A body with no check left is as it was.
    pub(crate) fn noting_fold(mut self, fold: String) -> Body {
        if let Some(unchecked) = self.unchecked.as_mut().and_then(std::sync::Arc::get_mut) {
            unchecked.fold = Some(fold);
        }
        self
    }

    /// [`Body::left_unchecked`] for a result valid by construction ([`crate::validation::Unchecked::proved`]):
    /// the feature's end makes its SMLib form beside the evaluation, as its check would have,
    /// and checks it only where SMLib's import refuses its record.
    pub(crate) fn left_proved(self, what: &str) -> Body {
        let mut unchecked = crate::validation::Unchecked::new(&self.record, what, &[]);
        unchecked.proved = true;
        Body { unchecked: Some(std::sync::Arc::new(unchecked)), ..self }
    }

    /// Leave the subtract's check for the feature, preserving its target identity.
    pub(crate) fn left_cut_unchecked(self, what: &str, operands: &[&Body], target_id: usize) -> Body {
        let mut unchecked = crate::validation::Unchecked::new(&self.record, what, operands);
        unchecked.cut_target = Some(target_id);
        Body { unchecked: Some(std::sync::Arc::new(unchecked)), ..self }
    }

    /// The body of a schema 4 record (a solid, or a surface body of open shells): checked for
    /// structure (references, loops, regions, canonical order; a record from a file is checked
    /// against the file budgets where it is read). Its faces face as the
    /// record says.
    pub fn from_record(record: Brep) -> Result<Body> {
        Ok(Body::made(Body::bare(solid_record(record)?, None)))
    }

    /// The body of `record`, which MUST already have passed [`solid_record`] unchanged: it is not
    /// checked again. Only [`Body::own_record_and_body`] calls it, with a copy of the record of a
    /// body that is ready (a ready record was checked when its body was made).
    fn from_validated_record(record: Brep) -> Body {
        Body::made(Body::bare(record, None))
    }

    /// A copy of this body's record, and the body [`Body::from_record`] makes of another copy of
    /// it (nothing else set: no colour, paint, face sources or unchecked faces), as a linked
    /// design is imported as records. The copies are equal to the bit to the record read.
    ///
    /// The check [`solid_record`] makes is skipped when this body's record is ready
    /// ([`RecordCell::Ready`], not a mesh body): every ready record of a body that has faces was
    /// checked when its body was made (`Body::bare` is called only after `solid_record`, and the
    /// record is immutable behind its `Arc`), and the check only reads the record (it neither
    /// normalizes nor caches), so a second one over the same bits can only say the same. A record
    /// moved lazily or held by another kernel has not been checked as it is, so it is checked as
    /// before.
    pub(crate) fn own_record_and_body(&self) -> Result<(Brep, Body)> {
        let record = self.record();
        #[cfg(test)]
        path_counts::BREP_CLONES.with(|c| c.set(c.get() + 2));
        let (kept, owned) = (record.clone(), record.clone());
        let body = match self.record {
            RecordCell::Ready(_) if !self.is_mesh() => Body::from_validated_record(owned),
            _ => Body::from_record(owned)?,
        };
        Ok((kept, body))
    }

    /// [`Body::from_record`] as solidcore holds it, whatever kernel the build holds the bodies
    /// solidcore makes with: a solidcore body's file read back as it was written
    /// ([`crate::decode_native_body`]), and what the loopback kernel holds
    /// ([`crate::loopback::restore`]).
    pub(crate) fn from_record_unheld(record: Brep) -> Result<Body> {
        Ok(Body::bare(solid_record(record)?, None))
    }

    /// The body of SMLib's export of a B-rep (its record, in canonical order). The SMLib body
    /// the export came from is not kept: the export is not exact to the bit (its parameters,
    /// radians, pcurves), so that body measures and operates a little differently from the
    /// record's import, and a body evaluated afresh would then differ from the same body read
    /// back from a file. Every operation starts from the record's import ([`Body::smlib`]).
    pub(crate) fn from_smlib_record(record: Brep) -> Result<Body> {
        Body::from_smlib_record_unchecked(record, Vec::new())
    }

    /// [`Body::from_smlib_record`], the faces `fast` (record face indices) built with
    /// [`crate::rigor::Rigor::Fast`] and not proved ([`Body::unchecked_faces`]): kept with the
    /// body as the build keeps it, held or not.
    pub(crate) fn from_smlib_record_unchecked(record: Brep, fast: Vec<usize>) -> Result<Body> {
        Ok(Body::made(Body::bare(solid_record(record)?, None).with_unchecked_faces(fast)))
    }

    /// This body, just made from `operands`, holding the geometry it kept from them once with
    /// them ([`Brep::share_geometry_with`]): each step of a feature chain then costs what it
    /// changed, not the whole body again. Only ready records are read, so none is made for this.
    pub(crate) fn sharing_geometry_with(mut self, operands: &[&Body]) -> Body {
        if let RecordCell::Ready(record) = &mut self.record
            && let Some(record) = std::sync::Arc::get_mut(record)
        {
            let ready = |b: &&Body| matches!(b.record, RecordCell::Ready(_));
            let sources: Vec<&Brep> = operands.iter().copied().filter(ready).map(|b| &**b.kernel_record()).collect();
            record.share_geometry_with(&sources);
        }
        self
    }

    /// A body solidcore made, as the build keeps it: itself, or held by the loopback kernel
    /// when a build with it asks for it ([`crate::loopback`]).
    #[cfg(feature = "backend-loopback")]
    fn made(body: Body) -> Body {
        crate::loopback::maybe_hold(body)
    }

    /// A body solidcore made, as the build keeps it: itself.
    #[cfg(not(feature = "backend-loopback"))]
    fn made(body: Body) -> Body {
        body
    }

    /// A mesh body of `mesh`.
    pub(crate) fn of_mesh(mesh: crate::meshbody::TriMesh) -> Body {
        Body::bare(empty_record(), Some(std::sync::Arc::new(mesh)))
    }

    /// The body's record: faces, edges and vertices in the body's own order. Empty for a mesh body.
    /// For a body another kernel holds, made from it the first time it is read, and every read
    /// counted where it was asked ([`crate::record_reads`]).
    #[track_caller]
    pub fn record(&self) -> &Brep {
        self.record.arc()
    }

    /// The body's record ([`Body::record`]), read the same way and counted where it was asked,
    /// under the name every build has: a build with no record of its own (the stub kernel's)
    /// refuses here, so a caller that can do without the record says so in one place.
    ///
    /// # Errors
    /// None in this build.
    #[track_caller]
    pub fn try_record(&self) -> Result<&Brep> {
        Ok(self.record())
    }

    /// A body another kernel holds in its own form ([`solidcraft_kernel_api::HeldBody`]): it
    /// stays there, and its record is made only when something reads it ([`Body::record`]).
    /// Its box is the kernel's when it gives one ([`solidcraft_kernel_api::HeldBody::bounds`]).
    /// Its size is measured as a solidcore body's is (the box of its vertices and of three
    /// points along each edge, [`span_of`]) from what its kernel gives, so the same shape has the
    /// same size, and so the same tolerances and display mesh, on any kernel; that box's
    /// diagonal when its kernel gives no topology or curves.
    pub fn held(body: std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>) -> Body {
        let bounds =
            body.bounds().map(|[lo, hi]| Aabb3 { min: v3(lo), max: v3(hi) }).filter(|b| b.min.is_finite() && b.max.is_finite() && !b.is_empty());
        let size = held_span(&*body).unwrap_or_else(|| bounds.map_or(0.0, |b| b.diagonal()).max(0.0));
        Body {
            record: RecordCell::Held(std::sync::Arc::new(crate::held::HeldCell::new(body))),
            size: if size.is_finite() { size } else { 0.0 },
            bounds: std::sync::Arc::new(std::sync::Mutex::new(bounds)),
            ..Body::bare(empty_record(), None)
        }
    }

    /// The held body's own answer to `ask`, when another kernel holds this body and answers it;
    /// `None`: the record answers.
    fn held_answer<T>(&self, ask: impl FnOnce(&dyn solidcraft_kernel_api::HeldBody) -> Option<T>) -> Option<T> {
        self.held_body().and_then(ask)
    }

    /// The canonical index of face `id` as a held body's kernel names it in a ray or a point it
    /// answers: through the numbering of its topology when it gives one (its own ids), else the
    /// id itself (a kernel with no topology numbers faces as its record does). `None` for an id
    /// its topology does not have.
    fn held_face_index(&self, id: usize) -> Option<usize> {
        let RecordCell::Held(cell) = &self.record else { return Some(id) };
        match cell.numbering() {
            Some(numbering) => numbering.faces.get(&u64::try_from(id).ok()?).map(|&i| i as usize),
            None => Some(id),
        }
    }

    /// The ids kernel `kernel` gives faces `faces` (canonical indices) by: when it holds the body
    /// and gives a topology to find them by, or imported the body for an operation on it
    /// ([`crate::held::imports`]); `None` otherwise, or for a face past the body's faces.
    pub(crate) fn held_face_ids(&self, kernel: &str, faces: &[usize]) -> Option<Vec<u64>> {
        let numbering = match &self.record {
            RecordCell::Held(cell) if cell.body.backend().0 == kernel => cell.numbering()?,
            // A body `kernel` imported for an operation on it (solidcore's, or another kernel's):
            // that kernel's ids of its record's faces; none when it did not import it.
            RecordCell::Held(_) | RecordCell::Ready(_) | RecordCell::Moved(_) => {
                return crate::held::imports::of(kernel, &self.record).and_then(|own| faces.iter().map(|&f| own.numbering.face_id(f)).collect());
            }
        };
        faces.iter().map(|&f| numbering.face_id(f)).collect()
    }

    /// The held body's triangles at `t`, as a mesh, when its kernel gives them: checked as
    /// any mesh from outside is, an error when they do not hold together. Its edges carry the
    /// seams and smooth joins its kernel flags.
    pub(crate) fn held_mesh(&self, t: &MeshTolerance) -> Option<Result<Mesh>> {
        let made = self.held_answer(|h| h.tessellate(t.chord, t.angle))?;
        let faces = self.held_answer(|h| h.counts()).map(|(faces, _)| faces);
        let numbering = match &self.record {
            RecordCell::Held(cell) => cell.numbering(),
            RecordCell::Ready(_) | RecordCell::Moved(_) => None,
        };
        Some(made.map_err(KernelError::from).and_then(|m| crate::held::mesh_of(m, faces, numbering)))
    }

    /// Faces of a held body with no triangles at `t`, when its kernel gives its triangles and
    /// its face count; every face when it gives the count and fails to mesh.
    fn held_unmeshed(&self, t: &MeshTolerance) -> Option<usize> {
        let (faces, _) = self.held_answer(|h| h.counts())?;
        match self.held_mesh(t)? {
            Ok(m) => {
                let mut has = vec![false; faces];
                for &f in &m.tri_face {
                    if let Some(h) = has.get_mut(f as usize) {
                        *h = true;
                    }
                }
                Some(has.iter().filter(|h| !**h).count())
            }
            Err(e) => {
                log::warn!("a held body did not mesh: {e}");
                Some(faces)
            }
        }
    }

    /// The body as its kernel holds it, when another kernel holds it ([`Body::held`]).
    pub fn held_body(&self) -> Option<&dyn solidcraft_kernel_api::HeldBody> {
        match &self.record {
            RecordCell::Held(h) => Some(&*h.body),
            RecordCell::Ready(_) | RecordCell::Moved(_) => None,
        }
    }

    /// Whether this thread's work is held to the very kernel that holds the body
    /// ([`solidcraft_kernel_api::asked::held_to`]): SMLib has no say on it, its kernel's own check is
    /// the check of it, and it is kept in that kernel's form. Not so on the program's route.
    pub(crate) fn its_kernels_alone(&self) -> bool {
        self.held_body().is_some_and(|held| solidcraft_kernel_api::asked::held_to().is_some_and(|kernel| kernel.name() == held.backend().0))
    }

    /// The body made ready for exact queries by the kernel holding it
    /// ([`solidcraft_kernel_api::HeldBody::queries`]), asked in the body's own indices: what the
    /// router's `Query` answers it with, no record made. `None` when no other kernel holds it, or
    /// its kernel gives no topology to number its ids by (they are never guessed) or no queries,
    /// or refuses or panics making them (logged): the record answers.
    pub fn held_query(&self) -> Option<crate::held_query::HeldQuery<'_>> {
        let RecordCell::Held(cell) = &self.record else { return None };
        let numbering = cell.numbering()?;
        let backend = cell.body.backend().0;
        let made = crate::guard("held queries", || cell.body.queries().transpose().map_err(KernelError::from));
        match made {
            Ok(Some(queries)) => Some(crate::held_query::HeldQuery::new(queries, numbering, backend, self.face_count())),
            Ok(None) => None,
            Err(e) => {
                log::warn!("the body {backend} holds gives no queries: {e}; its record answers");
                None
            }
        }
    }

    /// What its kernel answers about face `face` (canonical index) with `ask`, when another kernel
    /// holds the body and answers; `past` for a face past the body's faces (no record is read to
    /// say there is none). `None` when no other kernel holds it, its kernel gives no topology to
    /// find the face's id by or gives no answer, or the answer is an error or a panic (logged):
    /// the caller reads the record then.
    fn held_face_answer<T>(
        &self,
        what: &str,
        face: usize,
        past: T,
        ask: impl FnOnce(&dyn solidcraft_kernel_api::HeldBody, u64) -> Option<std::result::Result<T, solidcraft_kernel_api::BackendError>>,
    ) -> Option<T> {
        self.held_item_answer(what, face, crate::topology::Numbering::face_id, ask).unwrap_or(Some(past))
    }

    /// Where vertex `vertex` (canonical index) is; `None` past the body's vertices. A body
    /// another kernel holds asks its kernel ([`solidcraft_kernel_api::HeldBody::vertex_point`]),
    /// finding the vertex's id through its topology, and reads its record (counted here) only
    /// when its kernel gives no topology or no answer (an error or a panic is logged).
    #[track_caller]
    pub fn vertex_point(&self, vertex: usize) -> Option<Vec3> {
        match self.held_item_answer("vertex point", vertex, crate::topology::Numbering::vertex_id, |b, id| b.vertex_point(id)) {
            Err(()) => None,
            Ok(Some(p)) => Some(Vec3::from(p)),
            Ok(None) => self.record().vertices.get(vertex).map(|v| Vec3::from(v.point)),
        }
    }

    /// How many corners face `face` has, where face `other_face` of `other` has as many and each
    /// corner of this one lies within `tol` of one of that one's
    /// ([`cad_geom::close_points::each_within`]): the two faces stand on the same points, however
    /// their surfaces run between them. A corner is an end of one of the face's own edges
    /// ([`Body::vertex_point`]). `None` where the corners differ, for a face past either body's
    /// faces, and where a corner has no point.
    #[track_caller]
    pub fn face_corners_match(&self, face: usize, other: &Body, other_face: usize, tol: f64) -> Option<usize> {
        let (here, there) = (self.face_corners(face)?, other.face_corners(other_face)?);
        cad_geom::close_points::each_within(&here, &there, tol).then_some(here.len())
    }

    /// The points of the ends of face `face`'s own edges, each once, in vertex order; `None` past
    /// the body's faces or where a vertex has no point.
    #[track_caller]
    fn face_corners(&self, face: usize) -> Option<Vec<Vec3>> {
        let record = self.try_record().ok()?;
        if face >= record.faces.len() {
            return None;
        }
        let own = record.edges.iter().filter(|e| e.uses.iter().any(|u| u.face as usize == face));
        let ends: std::collections::BTreeSet<usize> = own.flat_map(|e| e.vertices).map(|v| v as usize).collect();
        ends.into_iter().map(|v| self.vertex_point(v)).collect()
    }

    /// For each of `edges` (canonical indices), whether its faces meet within `angle` all along
    /// it, as the kernel holding this body answers ([`solidcraft_kernel_api::HeldBody::edges_within`]);
    /// `None` when no other kernel holds it, its kernel gives no topology or no answer (an error
    /// or a panic is logged), or an edge is past the body's edges: the record answers then.
    pub(crate) fn held_edges_within(&self, edges: &[usize], angle: f64) -> Option<Vec<Option<bool>>> {
        let RecordCell::Held(cell) = &self.record else { return None };
        let numbering = cell.numbering()?;
        let ids: Vec<u64> = edges.iter().map(|&e| numbering.edge_id(e)).collect::<Option<_>>()?;
        match crate::guard("edges within an angle", || cell.body.edges_within(&ids, angle).transpose().map_err(KernelError::from)) {
            Ok(Some(given)) if given.len() == edges.len() => Some(given),
            Ok(Some(given)) => {
                log::warn!(
                    "the body {} holds answers {} of {} edges within an angle; its record answers",
                    cell.body.backend(),
                    given.len(),
                    edges.len()
                );
                None
            }
            Ok(None) => None,
            Err(e) => {
                log::warn!("the body {} holds gives no edges within an angle ({e}); its record answers", cell.body.backend());
                None
            }
        }
    }

    /// The tangent chain of `seeds` (canonical edge indices, each once) as the kernel holding
    /// this body walks it ([`solidcraft_kernel_api::HeldBody::edge_chain`]), in canonical
    /// indices, seeds first; `passed_over` the edges a pick passed over. `None` when no other
    /// kernel holds it, its kernel gives no topology or no answer (an error or a panic is
    /// logged), an edge is past the body's edges, or the answer is not the seeds then other
    /// edges of the body, each once: the record answers then.
    pub(crate) fn held_tangent_chain(
        &self,
        seeds: &[usize],
        passed_over: &[usize],
        angles: solidcraft_kernel_api::ChainAngles,
    ) -> Option<Vec<usize>> {
        let RecordCell::Held(cell) = &self.record else { return None };
        let numbering = cell.numbering()?;
        let ids = |edges: &[usize]| edges.iter().map(|&e| numbering.edge_id(e)).collect::<Option<Vec<u64>>>();
        let (seed_ids, passed_ids) = (ids(seeds)?, ids(passed_over)?);
        let given =
            match crate::guard("tangent chain", || cell.body.edge_chain(&seed_ids, &passed_ids, angles).transpose().map_err(KernelError::from)) {
                Ok(given) => given?,
                Err(e) => {
                    log::warn!("the body {} holds gives no tangent chain ({e}); its record answers", cell.body.backend());
                    return None;
                }
            };
        let chain: Option<Vec<usize>> = given.iter().map(|id| numbering.edges.get(id).map(|&e| e as usize)).collect();
        let fits = |chain: &[usize]| {
            let mut seen = std::collections::BTreeSet::new();
            chain.starts_with(seeds) && chain.iter().all(|&e| seen.insert(e))
        };
        match chain {
            Some(chain) if fits(&chain) => Some(chain),
            _ => {
                log::warn!(
                    "the body {} holds gives a tangent chain that is not its seeds then other edges of it; its record answers",
                    cell.body.backend()
                );
                None
            }
        }
    }

    /// The exact area of face `face` (canonical index) to within `accuracy` as the kernel holding
    /// the body answers ([`solidcraft_kernel_api::HeldBody::face_area`]): `Some(None)` when it
    /// cannot tell, or the face is past the body's. `None` when no other kernel holds it, or it
    /// gives no topology or no answer (an error or a panic is logged): the record answers then.
    pub(crate) fn held_face_area(&self, face: usize, accuracy: f64) -> Option<Option<f64>> {
        self.held_item_answer("face area", face, crate::topology::Numbering::face_id, |b, id| b.face_area(id, accuracy)).unwrap_or(Some(None))
    }

    /// [`Body::held_face_answer`] for a query whose kernel's refusal is the answer (a face with no
    /// normal at a point): `Some(Err(_))` for the kernel's error or a panic, not the record's
    /// answer. `None` when no other kernel holds the body or its kernel gives no topology or no
    /// answer; `Some(Ok(past))` for a face past the body's faces.
    fn held_face_result<T>(
        &self,
        what: &str,
        face: usize,
        past: T,
        ask: impl FnOnce(&dyn solidcraft_kernel_api::HeldBody, u64) -> Option<std::result::Result<T, solidcraft_kernel_api::BackendError>>,
    ) -> Option<Result<T>> {
        let RecordCell::Held(cell) = &self.record else { return None };
        let numbering = cell.numbering()?;
        let Some(id) = crate::topology::Numbering::face_id(numbering, face) else { return Some(Ok(past)) };
        crate::guard(what, || {
            ask(&*cell.body, id).transpose().map_err(|e| match e.into_kind() {
                solidcraft_kernel_api::BackendError::Cancelled(message) => KernelError::Stopped(message),
                e => KernelError::from(e),
            })
        })
        .transpose()
    }

    /// The kernel's answer `ask` about canonical item `index` whose id `id_of` finds in the held
    /// body's numbering, when another kernel holds the body: `Ok(Some(_))` its answer, `Ok(None)`
    /// no answer (no other kernel holds it, its kernel gives no topology or no answer, or the
    /// answer is an error or a panic, logged), `Err(())` past the body's items (no record is read
    /// to say there is none).
    fn held_item_answer<T>(
        &self,
        what: &str,
        index: usize,
        id_of: impl FnOnce(&crate::topology::Numbering, usize) -> Option<u64>,
        ask: impl FnOnce(&dyn solidcraft_kernel_api::HeldBody, u64) -> Option<std::result::Result<T, solidcraft_kernel_api::BackendError>>,
    ) -> std::result::Result<Option<T>, ()> {
        let RecordCell::Held(cell) = &self.record else { return Ok(None) };
        let Some(numbering) = cell.numbering() else { return Ok(None) };
        let id = id_of(numbering, index).ok_or(())?;
        match crate::guard(what, || ask(&*cell.body, id).transpose().map_err(KernelError::from)) {
            Ok(given) => Ok(given),
            Err(e) => {
                log::warn!("the body {} holds gives no {what} for {index} ({e}); its record answers", cell.body.backend());
                Ok(None)
            }
        }
    }

    /// Edge `edge` (canonical index) as a datum ([`solidcraft_kernel_api::EdgeDatum`]), as the
    /// kernel holding the body reads it ([`solidcraft_kernel_api::HeldBody::edge_datum`]).
    /// `None` when no other kernel holds it or its kernel gives no answer (an error or a panic is
    /// logged), or past the body's edges: the record answers then.
    pub fn held_edge_datum(&self, edge: usize) -> Option<solidcraft_kernel_api::EdgeDatum> {
        self.held_item_answer("edge datum", edge, crate::topology::Numbering::edge_id, |b, id| b.edge_datum(id)).ok().flatten()
    }

    /// The curve edge `edge` (canonical index) runs on, over the edge ([`EdgeCurve`]); `None`
    /// past the body's edges, or for a curve that does not evaluate. A body another kernel holds
    /// asks its kernel ([`solidcraft_kernel_api::HeldBody::edge_curve`]), finding the edge's id
    /// through its topology, and reads its record (counted here) only when its kernel gives no
    /// topology or no answer (an error or a panic is logged).
    #[track_caller]
    pub fn edge_curve(&self, edge: usize) -> Option<EdgeCurve> {
        match self.held_item_answer("edge curve", edge, crate::topology::Numbering::edge_id, |b, id| b.edge_curve(id)) {
            Err(()) => return None,
            Ok(Some(curve)) => return Some(EdgeCurve(EdgeCurveForm::Held(curve))),
            Ok(None) => {}
        }
        let record = self.record.arc();
        let e = record.edges.get(edge)?;
        let curve = solidcore_ops::eval_curve::ExactCurve::read(e.parameters()).ok()?;
        Some(EdgeCurve(EdgeCurveForm::Record { curve, interval: e.interval, record: record.clone(), edge }))
    }

    /// What kind of curve edge `edge` (canonical index) runs on ([`EdgeCurveKind`]), with no
    /// curve built or copied: the record's label for a body solidcore holds. A body another
    /// kernel holds asks its kernel ([`solidcraft_kernel_api::HeldCurve::kind`]) and reads its
    /// record (counted here) only when its kernel gives no topology or no curve.
    /// [`EdgeCurveKind::Other`] past the body's edges.
    #[track_caller]
    pub fn edge_curve_kind(&self, edge: usize) -> EdgeCurveKind {
        match self.held_item_answer("edge curve", edge, crate::topology::Numbering::edge_id, |b, id| b.edge_curve(id)) {
            Err(()) => EdgeCurveKind::Other,
            Ok(Some(curve)) => EdgeCurve(EdgeCurveForm::Held(curve)).kind(),
            Ok(None) => self.record().edges.get(edge).map_or(EdgeCurveKind::Other, edge_kind_of_record),
        }
    }

    /// A rigid placement leaves the UV curves unchanged. Never export a held body for one.
    fn native_use_curve(&self, face: usize, loop_index: usize, use_index: usize) -> Option<(&brep::Curve2, [f64; 2])> {
        let record = match &self.record {
            RecordCell::Ready(record) => record,
            RecordCell::Moved(moved) => moved.source(),
            RecordCell::Held(_) => return None,
        };
        let Loop::Edges { edges } = record.faces.get(face)?.loops.get(loop_index)? else { return None };
        let usage = edges.get(use_index)?;
        let interval = record.edges.get(usage.edge as usize)?.interval;
        if !interval[0].is_finite() || !interval[1].is_finite() || interval[0] >= interval[1] {
            return None;
        }
        // A collapsed degree-one trim cannot locate an edge on its face.
        if let brep::Curve2::Spline { points, .. } = &*usage.pcurve
            && matches!(points.as_slice(), [a, b] if a == b)
        {
            return None;
        }
        Some((&usage.pcurve, interval))
    }

    /// The UV curve's stored kind, size and interval for one use in face topology order.
    pub fn use_curve_info(&self, face: usize, loop_index: usize, use_index: usize) -> Option<UseCurveInfo> {
        if let RecordCell::Held(cell) = &self.record {
            let id = cell.numbering()?.face_id(face)?;
            return guard("edge use curve", || Ok(cell.body.use_curve_info(id, loop_index, use_index))).ok()?;
        }
        let (curve, edge_interval) = self.native_use_curve(face, loop_index, use_index)?;
        let kind = match curve {
            brep::Curve2::Spline { knots, points } => UseCurveKind::Spline { knots: knots.len(), controls: points.len(), rational: false },
            brep::Curve2::RationalSpline { knots, homogeneous } => {
                UseCurveKind::Spline { knots: knots.len(), controls: homogeneous.len(), rational: true }
            }
        };
        Some(UseCurveInfo { kind, edge_interval, interval: curve.interval() })
    }

    /// Evaluate just this use at the supplied edge parameter, even on a reversed loop.
    pub fn use_curve_uv(&self, face: usize, loop_index: usize, use_index: usize, parameter: f64) -> Option<[f64; 2]> {
        if !parameter.is_finite() {
            return None;
        }
        if let RecordCell::Held(cell) = &self.record {
            let id = cell.numbering()?.face_id(face)?;
            return guard("edge use UV", || Ok(cell.body.use_curve_uv(id, loop_index, use_index, parameter))).ok()?;
        }
        let (curve, _) = self.native_use_curve(face, loop_index, use_index)?;
        guard("edge use UV", || Ok(solidcore_ops::pcurve::eval(curve, parameter))).ok()?
    }

    /// Face `face`'s loops (canonical index) with the pcurve of each edge use, in stored order
    /// ([`solidcraft_kernel_api::body_values::UsePcurve`]); a loop of one vertex has no uses.
    /// Read from the record (counted here for a body another kernel holds: no kernel gives
    /// pcurves).
    ///
    /// # Errors
    /// [`KernelError::Invalid`] past the body's faces.
    #[track_caller]
    pub fn face_pcurves(&self, face: usize) -> Result<Vec<Vec<solidcraft_kernel_api::body_values::UsePcurve>>> {
        let f = self.record().faces.get(face).ok_or_else(|| KernelError::Invalid(format!("face {face} is past the body's faces")))?;
        Ok(f.loops
            .iter()
            .map(|l| match l {
                Loop::Edges { edges } => edges
                    .iter()
                    .map(|e| solidcraft_kernel_api::body_values::UsePcurve {
                        edge: e.edge,
                        forward: e.forward,
                        pcurve: e.pcurve.clone().into_inner(),
                    })
                    .collect(),
                Loop::Vertex { .. } => Vec::new(),
            })
            .collect())
    }

    /// Inspect the same curve, optional parameter form and interval as [`Self::edge_exact`].
    /// Borrow solidcore's coefficients so callers can bound their work before copying any.
    /// For a held body, use only its kernel's exact answer.
    pub fn with_edge_exact<T>(&self, edge: usize, read: impl FnOnce(&Curve, Option<&Curve>, [f64; 2]) -> T) -> Option<T> {
        if self.held_body().is_some() {
            let curve = self.held_item_answer("edge curve", edge, crate::topology::Numbering::edge_id, |b, id| b.edge_curve(id)).ok()??;
            let exact = EdgeCurve(EdgeCurveForm::Held(curve)).exact()?;
            return Some(read(&exact.curve, exact.form.as_ref(), exact.interval));
        }
        let e = self.record.edges.get(edge)?;
        Some(read(&e.curve, e.nurbs.as_deref(), e.interval))
    }

    /// Inspect the surface and optional parameter form of [`Self::face_exact`], borrowing
    /// solidcore's control net. For a held body, use only its kernel's exact answer.
    pub fn with_face_exact<T>(&self, face: usize, read: impl FnOnce(&Surface, Option<&Surface>) -> T) -> Option<T> {
        if self.held_body().is_some() {
            let exact = self.held_item_answer("face exact", face, crate::topology::Numbering::face_id, |b, id| b.face_exact(id)).ok()??;
            return Some(read(&exact.surface, exact.form.as_ref()));
        }
        let f = self.record.faces.get(face)?;
        Some(read(&f.surface, f.nurbs.as_deref()))
    }

    /// Edge `edge`'s curve exactly (canonical index), in the exchange form
    /// ([`solidcraft_kernel_api::EdgeExact`]): what reading the edge exactly in a plane takes.
    /// `None` past the body's edges. A body another kernel holds asks its kernel
    /// ([`solidcraft_kernel_api::HeldCurve::exact`]) and reads its record (counted here) only
    /// when its kernel gives no topology, no curve or no exact form of it.
    #[track_caller]
    pub fn edge_exact(&self, edge: usize) -> Option<solidcraft_kernel_api::EdgeExact> {
        let given = match self.held_item_answer("edge curve", edge, crate::topology::Numbering::edge_id, |b, id| b.edge_curve(id)) {
            Err(()) => return None,
            Ok(curve) => curve.and_then(|c| EdgeCurve(EdgeCurveForm::Held(c)).exact()),
        };
        given.or_else(|| self.record().edges.get(edge).map(edge_exact_of))
    }

    /// Edge `edge` (canonical index) when its curve is one straight line
    /// ([`crate::point_path::edge_line`]): its ends and unit direction. `None` past the body's
    /// edges, for a mesh body, and for a curved or degenerate edge. A body another kernel holds
    /// reads the exact curve its kernel gives ([`Body::edge_exact`]), and its record (counted
    /// there) only when its kernel gives none.
    #[track_caller]
    pub fn edge_line(&self, edge: usize) -> Option<crate::point_path::EdgeLine> {
        if self.is_mesh() {
            return None;
        }
        if self.held_body().is_some() {
            return crate::point_path::record_edge_line(&edge_of_exact(self.edge_exact(edge)?));
        }
        crate::point_path::edge_line(&self.record, edge)
    }

    /// Face `face`'s surface exactly (canonical index), in the exchange form
    /// ([`solidcraft_kernel_api::FaceExact`]): what comparing a free-form face with another
    /// takes. `None` past the body's faces. A body another kernel holds asks its kernel
    /// ([`solidcraft_kernel_api::HeldBody::face_exact`]) and reads its record (counted here) only
    /// when its kernel gives no topology or no answer.
    #[track_caller]
    pub fn face_exact(&self, face: usize) -> Option<solidcraft_kernel_api::FaceExact> {
        match self.held_item_answer("face exact", face, crate::topology::Numbering::face_id, |b, id| b.face_exact(id)) {
            Err(()) => None,
            Ok(Some(exact)) => Some(exact),
            Ok(None) => self
                .record()
                .faces
                .get(face)
                .map(|f| solidcraft_kernel_api::FaceExact { surface: f.surface.clone(), form: f.nurbs.as_deref().cloned() }),
        }
    }

    /// A box `[[u0, u1], [v0, v1]]` that holds the whole of face `face` (canonical index) on the
    /// parameters of its surface as [`Body::face_exact`] gives it (`form` where there is one,
    /// else `surface`). It may be larger than the face, or fit it tightly; solidcore's own is the
    /// record's `domain`. [`crate::face_parameter_span`] works out the tight one. `None` past the
    /// body's faces. A body another kernel holds asks its kernel
    /// ([`solidcraft_kernel_api::HeldBody::face_domain`]) and reads its record (counted here)
    /// only when its kernel gives no topology or no answer.
    #[track_caller]
    pub fn face_domain(&self, face: usize) -> Option<[[f64; 2]; 2]> {
        match self.held_item_answer("face domain", face, crate::topology::Numbering::face_id, |b, id| b.face_domain(id)) {
            Err(()) => None,
            Ok(Some(domain)) => Some(domain),
            Ok(None) => self.record().faces.get(face).map(|f| f.domain),
        }
    }

    /// Which way face `face` (canonical index) faces: `true` when its normal out of the
    /// material is the normal of its surface ([`Body::face_exact`]'s `surface`), `false` when
    /// the reverse. `None` past the body's faces, or when the side cannot be read. A body
    /// another kernel holds asks its kernel ([`solidcraft_kernel_api::HeldBody::face_sense`])
    /// and reads its record (counted here) only when its kernel gives no topology or no answer.
    #[track_caller]
    pub fn face_sense(&self, face: usize) -> Option<bool> {
        match self.held_item_answer("face sense", face, crate::topology::Numbering::face_id, |b, id| b.face_sense(id)) {
            Err(()) => None,
            Ok(Some(sense)) => Some(sense),
            Ok(None) => crate::offset::record_face_sense(self.record(), face),
        }
    }

    /// The record to read edge `edge` (canonical index) exactly in a plane from, and the edge's
    /// index in it: the body's own record for a body solidcore holds. For a body another kernel
    /// holds, a record of that edge alone, made from the exact curve, vertices, tolerance and
    /// face surfaces its kernel gives ([`Body::edge_exact`], [`Body::vertex_point`]), when its
    /// kernel names the surface of every face the edge bounds. Its record (counted here)
    /// otherwise.
    #[track_caller]
    fn projection_record(&self, edge: usize) -> (std::sync::Arc<Brep>, usize) {
        if let Some(alone) = self.held_edge_record(edge) {
            return (std::sync::Arc::new(alone), 0);
        }
        // An edge past a held body's edges is in no record: an empty one says so, unread.
        if let RecordCell::Held(cell) = &self.record
            && cell.topology().is_some_and(|t| edge >= t.edges.len())
        {
            return (std::sync::Arc::new(empty_record()), edge);
        }
        (self.record.arc().clone(), edge)
    }

    /// A record of edge `edge` of a body another kernel holds alone ([`Body::projection_record`]):
    /// the edge's vertices (one for a closed edge), the edge on its exact curve, and the
    /// cylinders it bounds as faces with no loops, which the edge uses: an edge of a cylinder is
    /// read along the cylinder's axis by that face ([`Body::cylinder_edge_projection`]). The
    /// other faces it bounds are left out (only a cylinder is read). `None` when no other kernel
    /// holds the body, or its kernel does not give all of it.
    fn held_edge_record(&self, edge: usize) -> Option<Brep> {
        use solidcraft_kernel_api::HeldSurface;
        let RecordCell::Held(cell) = &self.record else { return None };
        let topology = crate::topology::BodyTopology::Held(cell.topology()?);
        let mut faces = Vec::new();
        let mut uses = Vec::new();
        for face in topology.edge_faces(edge) {
            match self.held_face_surface(face)? {
                HeldSurface::Plane { .. }
                | HeldSurface::Cone { .. }
                | HeldSurface::Sphere { .. }
                | HeldSurface::Torus { .. }
                | HeldSurface::Spline => {}
                HeldSurface::Cylinder { origin, axis, radius } => {
                    // Only the axis (x × y) and a point on it are read of the frame.
                    let [x_axis, y_axis] = solidcore_ops::affine::frame_axes(axis, [1.0, 0.0, 0.0])
                        .or_else(|_| solidcore_ops::affine::frame_axes(axis, [0.0, 1.0, 0.0]))
                        .ok()?;
                    uses.push(brep::EdgeUseRef { face: u32::try_from(faces.len()).ok()?, r#loop: 0, position: 0, upper: false });
                    faces.push(brep::Face {
                        surface: Surface::Cylinder { frame: brep::Frame { origin, x_axis, y_axis }, radius },
                        nurbs: None,
                        domain: [[0.0, std::f64::consts::TAU], [0.0, 0.0]],
                        loops: Vec::new(),
                    });
                }
                // A surface its kernel holds by its definition (a blend, a sweep, a placed
                // revolution): its exact surface says whether it is a cylinder.
                HeldSurface::Other => {
                    if let Surface::Cylinder { frame, radius } = self.face_exact(face)?.surface {
                        uses.push(brep::EdgeUseRef { face: u32::try_from(faces.len()).ok()?, r#loop: 0, position: 0, upper: false });
                        faces.push(brep::Face {
                            surface: Surface::Cylinder { frame, radius },
                            nurbs: None,
                            domain: [[0.0, std::f64::consts::TAU], [0.0, 0.0]],
                            loops: Vec::new(),
                        });
                    }
                }
            }
        }
        let [v0, v1] = topology.edge_vertices(edge)?;
        let exact = match self.held_item_answer("edge curve", edge, crate::topology::Numbering::edge_id, |b, id| b.edge_curve(id)) {
            Ok(Some(curve)) => EdgeCurve(EdgeCurveForm::Held(curve)).exact()?,
            Ok(None) | Err(()) => return None,
        };
        let tolerance = cell.body.tolerance()?;
        let point =
            |v: u32| match self.held_item_answer("vertex point", v as usize, crate::topology::Numbering::vertex_id, |b, id| b.vertex_point(id)) {
                Ok(Some(p)) => Some(brep::Vertex { point: p, tolerance }),
                Ok(None) | Err(()) => None,
            };
        let mut vertices = vec![point(v0)?];
        if v1 != v0 {
            vertices.push(point(v1)?);
        }
        let ends = [0, u32::from(v1 != v0)];
        let solidcraft_kernel_api::EdgeExact { curve, form, interval } = exact;
        Some(Brep {
            version: brep::VERSION,
            tolerance,
            regions: Vec::new(),
            shells: Vec::new(),
            faces,
            edges: vec![brep::Edge { curve, nurbs: form.map(Into::into), interval, vertices: ends, tolerance, uses }],
            vertices,
        })
    }

    /// Edge `edge`'s tolerance (mm, canonical index); `None` past the body's edges. A body
    /// another kernel holds asks its kernel
    /// ([`solidcraft_kernel_api::HeldBody::edge_tolerance`]) and reads its record (counted here)
    /// only when its kernel gives no topology or no answer.
    #[track_caller]
    pub fn edge_tolerance(&self, edge: usize) -> Option<f64> {
        match self.held_item_answer("edge tolerance", edge, crate::topology::Numbering::edge_id, |b, id| b.edge_tolerance(id)) {
            Err(()) => None,
            Ok(Some(t)) => Some(t),
            Ok(None) => self.record().edges.get(edge).map(|e| e.tolerance),
        }
    }

    /// Vertex `vertex`'s tolerance (mm, canonical index); `None` past the body's vertices. A body
    /// another kernel holds asks its kernel
    /// ([`solidcraft_kernel_api::HeldBody::vertex_tolerance`]) and reads its record (counted here)
    /// only when its kernel gives no topology or no answer.
    #[track_caller]
    pub fn vertex_tolerance(&self, vertex: usize) -> Option<f64> {
        match self.held_item_answer("vertex tolerance", vertex, crate::topology::Numbering::vertex_id, |b, id| b.vertex_tolerance(id)) {
            Err(()) => None,
            Ok(Some(t)) => Some(t),
            Ok(None) => self.record().vertices.get(vertex).map(|v| v.tolerance),
        }
    }

    /// What its kernel says face `face` (canonical index) lies on, when another kernel holds the
    /// body and answers ([`solidcraft_kernel_api::HeldBody::face_surface`]); `None`: the caller
    /// reads the record ([`Body::held_face_answer`]).
    pub(crate) fn held_face_surface(&self, face: usize) -> Option<solidcraft_kernel_api::HeldSurface> {
        self.held_face_answer("face surface", face, solidcraft_kernel_api::HeldSurface::Other, |b, id| b.face_surface(id))
    }

    /// The body's tolerance (mm): how far apart two of its points may be and still be one. A
    /// body another kernel holds gives its own ([`solidcraft_kernel_api::HeldBody::tolerance`])
    /// and reads its record (counted here) only when its kernel gives none.
    #[track_caller]
    pub fn tolerance(&self) -> f64 {
        match &self.record {
            RecordCell::Held(h) => match h.body.tolerance() {
                Some(t) => t,
                None => h.record(std::panic::Location::caller()).tolerance,
            },
            RecordCell::Ready(r) => r.tolerance,
            RecordCell::Moved(m) => m.source().tolerance,
        }
    }

    /// How many bounded material regions (lumps) the body has, from its topology
    /// ([`Body::topology`]): no record read for a body another kernel holds that gives its
    /// topology.
    #[track_caller]
    pub fn material_region_count(&self) -> usize {
        self.topology().material_region_count()
    }

    /// The body's topology, no geometry: faces, edges, vertices and how they bound each other,
    /// in the body's own order. A body solidcore holds borrows its record's (a lazily placed
    /// copy its part's, unmoved); a body another kernel holds gives its own, numbered into the
    /// same order once and kept, and reads its record (counted here) only when its kernel gives
    /// none. Empty for a mesh body.
    #[track_caller]
    pub fn topology(&self) -> crate::topology::BodyTopology<'_> {
        use crate::topology::BodyTopology;
        match &self.record {
            RecordCell::Held(h) => match h.topology() {
                Some(t) => BodyTopology::Held(t),
                None => BodyTopology::Record(h.record(std::panic::Location::caller())),
            },
            RecordCell::Ready(_) | RecordCell::Moved(_) => BodyTopology::Record(self.record.topology()),
        }
    }

    /// The history its kernel gives for the operation that made this body, when another kernel
    /// holds it and gives one ([`solidcraft_kernel_api::HeldBody::history`]), renumbered into
    /// canonical indices through the walk of this body's topology and of each operand's
    /// ([`crate::topology::renumber_history`]). `operands`: the operation's operands, or `None`
    /// when every operand's ids are its record indices (a body solidcore made, or one the
    /// loopback kernel holds). An operand this body's kernel imported for the operation
    /// ([`crate::held::imports`]) is numbered through the ids its import gave each face and edge
    /// of the operand's record. An error when the history does not hold together, or this body or
    /// a held operand gives no topology to number its ids by; an origin on an id the import did
    /// not give is one too, never matched by guessing. Not yet checked against the operands
    /// ([`Body::with_history`] does that).
    pub fn kernel_history(&self, operands: Option<&[&Body]>) -> Option<Result<crate::history::History>> {
        let RecordCell::Held(cell) = &self.record else { return None };
        let given = cell.body.history()?;
        let no_topology = || KernelError::Invalid("a held body gives a history but no topology to number it by".into());
        Some((|| {
            let given = given.map_err(KernelError::from)?;
            let result = cell.numbering().ok_or_else(no_topology)?;
            let kernel = cell.body.backend().0;
            let bodies = operands.unwrap_or_default();
            // What each operand was imported as, kept alive while its ids are read.
            let imported: Vec<Option<std::sync::Arc<crate::held::Exchanged>>> = bodies
                .iter()
                .map(|b| match &b.record {
                    RecordCell::Held(h) if h.body.backend().0 == kernel => None,
                    _ => crate::held::imports::of(kernel, &b.record),
                })
                .collect();
            let numberings: Vec<Option<&crate::topology::Numbering>> = match operands {
                None => vec![None; given.operands],
                Some(bodies) => bodies
                    .iter()
                    .zip(&imported)
                    .map(|(b, imported)| match (imported, &b.record) {
                        (Some(imported), _) => Ok(Some(&imported.numbering)),
                        (None, RecordCell::Held(h)) => h.numbering().map(Some).ok_or_else(no_topology),
                        (None, RecordCell::Ready(_) | RecordCell::Moved(_)) => Ok(None),
                    })
                    .collect::<Result<_>>()?,
            };
            // The operands' own topologies, for a history that names faces only: its edges are
            // read from the faces on each side.
            let topologies: Vec<Option<crate::topology::BodyTopology<'_>>> = match operands {
                None => vec![None; given.operands],
                Some(bodies) => bodies.iter().map(|b| Some(b.topology())).collect(),
            };
            crate::topology::renumber_history(&given, result, self.topology(), &numberings, &topologies)
        })())
    }

    /// For tests: whether another kernel holds this body and its record was made, and how
    /// many times the record was read. `None` for a body no other kernel holds.
    #[doc(hidden)]
    pub fn held_record_reads(&self) -> Option<(bool, u64)> {
        match &self.record {
            RecordCell::Held(h) => Some((h.made(), h.reads())),
            RecordCell::Ready(_) | RecordCell::Moved(_) => None,
        }
    }

    /// The body solidcore's own operations and checks work on, when the kernel holding this body
    /// is solidcore itself (the loopback kernel, [`crate::loopback`]): its own form of the body,
    /// as any kernel's operations find their own form of a body they hold (no record is read).
    /// `None` for solidcore's own bodies and for another kernel's.
    #[cfg(feature = "backend-loopback")]
    pub(crate) fn own(&self) -> Option<&Body> {
        crate::loopback::own(self)
    }

    /// See the `backend-loopback` build's: no build without it holds solidcore's bodies as
    /// another kernel's.
    #[cfg(not(feature = "backend-loopback"))]
    pub(crate) fn own(&self) -> Option<&Body> {
        None
    }

    /// The record solidcore's own operations work on: the record of its own form of the body
    /// ([`Body::own`]), else the body's record (made and counted for a body another kernel
    /// holds, [`Body::record`]). Only solidcore's operation internals read it; what the
    /// application asks of a body goes through [`Body::record`] or the held queries.
    #[track_caller]
    pub(crate) fn kernel_record(&self) -> &std::sync::Arc<Brep> {
        match self.own() {
            Some(own) => own.record.arc(),
            None => {
                // Solidcore's operation on a body another kernel holds: its record is made and
                // the operation runs on solidcore, a fallback counted by where it was asked.
                if let RecordCell::Held(cell) = &self.record {
                    let at = std::panic::Location::caller();
                    crate::held_kernel::fell_back(&format!(
                        "a solidcore operation on a body of {} ({}:{})",
                        cell.body.backend(),
                        at.file(),
                        at.line()
                    ));
                }
                self.record.arc()
            }
        }
    }

    /// Share this immutable record with a query that outlives the body handle.
    pub fn shared_record(&self) -> std::sync::Arc<Brep> {
        self.record.arc().clone()
    }

    /// [`Body::shared_record`], under the name every build has: a build with no record of its
    /// own (the stub kernel's) refuses here.
    ///
    /// # Errors
    /// None in this build.
    pub fn try_shared_record(&self) -> Result<std::sync::Arc<Brep>> {
        Ok(self.shared_record())
    }

    /// Whether `other` has the same content: the same topology and the same geometry, item for
    /// item in canonical order, whatever its colour, paint or history. [`Body::same_shape`] is
    /// the quick yes; otherwise the two records are compared (read, and counted, for a body
    /// another kernel holds).
    pub fn same_content(&self, other: &Body) -> bool {
        self.same_shape(other) || *self.record() == *other.record()
    }

    /// Whether an open edge of the body (a sheet's rim) is a circle lying whole within `tol` of
    /// the plane through `point` with normal `outward`: solidcore's exact bound
    /// (`mid_joint::rim_on_plane`), no points sampled.
    ///
    /// # Errors
    /// The kernel's refusal of a plane that is not finite, a normal of zero length, or a
    /// tolerance that is not finite or is negative.
    pub fn rim_on_plane(&self, point: Vec3, outward: Vec3, tol: f64) -> Result<bool> {
        let on = solidcore_ops::face_pair::OutwardPlane { point: point.into(), outward: outward.into() };
        solidcore_ops::mid_joint::rim_on_plane(self.record(), &on, tol).map_err(|e| ops_failure("a rim on a plane", e))
    }

    /// Whether the body is one manifold solid, as SMLib checks its form ([`Body::smlib`]).
    ///
    /// # Errors
    /// SMLib's refusal of the record, or of the check, in its words.
    pub fn is_manifold_solid(&self) -> Result<bool> {
        self.smlib()?.is_manifold_solid().map_err(|error| KernelError::Failed(error.to_string()))
    }

    /// Whether the body's kernel reads it as it will for measuring and every step after: SMLib's
    /// form of it for a body solidcore holds ([`Body::smlib`], kept on the body), and nothing to
    /// read for a body another kernel holds, which that kernel measures and works on itself (no
    /// record of it is made). A shell's walls are checked this way before the body is kept.
    ///
    /// # Errors
    /// SMLib's refusal of the record, in its words.
    pub fn reads_back(&self) -> Result<()> {
        if self.held_body().is_some() && self.own().is_none() {
            return Ok(());
        }
        self.smlib().map(|_| ())
    }

    /// The body in SMLib, built from its record the first time it is asked for. The record is
    /// SMLib's own form (`SmBrepData`), imported as given: a record SMLib refuses is an error that
    /// names why, never repaired here.
    pub fn smlib(&self) -> Result<std::sync::Arc<solidcraft_smlib::Brep>> {
        if let Some(own) = self.own() {
            return own.smlib();
        }
        self.require_brep("an SMLib operation")?;
        // (also where the form is kept, made on another thread or for an earlier operation: what
        // this thread makes of it has the same unproved faces, and would be refused unmarked)
        crate::rigor::carries(&self.placing.fast);
        let refused = |r: &Refusal| {
            if r.internal { KernelError::Internal(format!("SMLib: {}", r.why)) } else { KernelError::Failed(format!("SMLib: {}", r.why)) }
        };
        // An operation tried again on the cylinders found (#38997) reads the record again so,
        // and does not keep that form: the body's own reading stays the written one.
        if solidcore_ops::session::cylinders_as_found() {
            return solidcraft_smlib::stop::unstoppable(|| self.smlib_import())
                .map(std::sync::Arc::new)
                .map_err(|e| refused(&refusal_of(&self.record, &e)));
        }
        let kept = || match self.smlib.refusal() {
            Some(r) => Some(Err(refused(r))),
            None => self.smlib.get().map(Ok),
        };
        if let Some(answer) = kept() {
            return answer;
        }
        // Threads asking for the same body wait for the one making its form rather than make it
        // too, then find it kept (or its refusal).
        let _turn = self.smlib.making();
        if let Some(answer) = kept() {
            return answer;
        }
        let releases = self.smlib.releases();
        match solidcraft_smlib::stop::unstoppable(|| self.smlib_import()) {
            Ok(b) => Ok(self.smlib.keep(b, releases)),
            Err(e) => {
                let why = refusal_of(&self.record, &e);
                // A record that gave its form before is not refused by this failure. It says
                // nothing of the record, so it is the kernel's own error: no feature keeps it
                // as its result, and the next use makes the form again.
                Err(self
                    .smlib
                    .refuse(why.clone())
                    .map_or_else(|| KernelError::Internal(format!("SMLib: {} (the body's form was made before)", why.why)), refused))
            }
        }
    }

    /// The body's SMLib form where it keeps one now; none is made.
    pub(crate) fn kept_smlib(&self) -> Option<std::sync::Arc<solidcraft_smlib::Brep>> {
        self.own().unwrap_or(self).smlib.get()
    }

    /// [`Body::smlib`] for an operation that consumes the form: the form the body keeps, when it
    /// keeps one, else one made from the record now and not kept, so that the operation may take
    /// it over rather than copy it. Made as [`Body::smlib`] makes it, so it is the same form; a
    /// record SMLib refuses is refused, and kept refused, as there.
    pub(crate) fn smlib_to_consume(&self) -> Result<std::sync::Arc<solidcraft_smlib::Brep>> {
        if let Some(own) = self.own() {
            return own.smlib_to_consume();
        }
        self.require_brep("an SMLib operation")?;
        if self.smlib.refusal().is_some() || self.smlib.get().is_some() || solidcore_ops::session::cylinders_as_found() {
            return self.smlib();
        }
        match solidcraft_smlib::stop::unstoppable(|| self.smlib_import()) {
            Ok(b) => Ok(std::sync::Arc::new(b)),
            // the refusal as [`Body::smlib`] gives it, and keeps it
            Err(_) => self.smlib(),
        }
    }

    /// Lets go of the body's kernel forms, its SMLib form ([`Body::smlib`]) and its
    /// solidcore-ops form ([`Body::ops_body`]): the kernel's own topology of it and everything
    /// its operations kept there (curve and surface caches, analyses), several times the
    /// record. The record gives each again on its next use, as a design opened again makes
    /// them. For a body that left the model and is only kept so that its result is found
    /// again. A caller that holds a form keeps it until it is done, and a form being made now
    /// goes to its caller and is not kept; a use after this keeps its form again.
    pub fn release_kernel_form(&self) {
        self.smlib.release();
        self.ops.release();
        drop(crate::validation::take_healed(&self.known));
    }

    /// [`Body::release_kernel_form`], the forms handed to `out` instead of freed here: freeing
    /// those of a large design takes a good part of a second, which a caller can spend elsewhere.
    pub fn take_kernel_form(&self, out: &mut Vec<LetGoForm>) {
        out.extend(self.smlib.take().map(|form| form as LetGoForm));
        out.extend(self.ops.take().map(|form| form as LetGoForm));
        out.extend(crate::validation::take_healed(&self.known).map(|healed| std::sync::Arc::new(healed) as LetGoForm));
    }

    /// Snapshot of which kernel forms (`smlib`, `ops`) this body currently holds, for pairing with
    /// [`Body::release_kernel_forms_since`] to release only transient forms created during a query.
    pub fn kernel_forms_snapshot(&self) -> KernelFormMask {
        KernelFormMask { smlib: self.smlib.holds(), ops: self.ops.holds() }
    }

    /// Releases whichever kernel forms were not already held when `before` was taken.
    pub fn release_kernel_forms_since(&self, before: KernelFormMask) {
        if !before.smlib {
            self.smlib.release();
        }
        if !before.ops {
            self.ops.release();
        }
    }

    /// The body's kernel forms kept now, held whatever lets them go meanwhile, for work that runs
    /// on the body later and must see the forms it has now ([`Body::restore_kernel_forms`]).
    pub(crate) fn held_kernel_forms(&self) -> HeldKernelForms {
        HeldKernelForms { smlib: self.smlib.get(), ops: self.ops.get() }
    }

    /// Keeps the forms `held` ([`Body::held_kernel_forms`]) again where the body let them go
    /// since: a form made again from the record is not always the form the body had (an import's
    /// part keeps the form SMLib made of the file).
    pub(crate) fn restore_kernel_forms(&self, held: &HeldKernelForms) {
        if let Some(form) = &held.smlib {
            self.smlib.restore(form);
        }
        if let Some(form) = &held.ops {
            self.ops.restore(form);
        }
    }

    /// The body's kernel forms, to let go later without keeping the body ([`KernelForms`]).
    pub fn kernel_forms(&self) -> KernelForms {
        KernelForms {
            smlib: std::sync::Arc::downgrade(&self.smlib),
            ops: std::sync::Arc::downgrade(&self.ops),
            known: std::sync::Arc::downgrade(&self.known),
        }
    }

    /// For tests: whether the body keeps a kernel form now, made by a use ([`Body::smlib`],
    /// [`Body::ops_body`]) and not let go since ([`Body::release_kernel_form`]).
    #[doc(hidden)]
    pub fn holds_kernel_form(&self) -> bool {
        self.smlib.holds() || self.ops.holds()
    }

    /// For tests: whether this body is a lazily placed copy whose moved B-rep record has not yet
    /// been materialized.
    #[doc(hidden)]
    pub fn has_pending_lazy_record(&self) -> bool {
        self.record.pending()
    }

    /// Why SMLib refuses the body, if it does: the body is sent into SMLib as an operation
    /// would send it (and kept there for the operations to come). `None` for a body SMLib takes,
    /// and for a mesh body (no operation sends one).
    pub fn smlib_refusal(&self) -> Option<&Refusal> {
        if self.is_mesh() || self.its_kernels_alone() {
            return None;
        }
        let _ = self.smlib();
        self.smlib_refused()
    }

    /// Why SMLib refused the body when it was last sent there (by an operation, or by
    /// [`Self::smlib_refusal`]); `None` when it took it or the body was not sent yet. Sends
    /// nothing.
    pub fn smlib_refused(&self) -> Option<&Refusal> {
        self.smlib.refusal()
    }

    /// Whether the body reads back in the kernel's own form (SMLib's, [`Self::smlib`]), made
    /// now if it was not made yet and kept on the body: the router's question for a caller that
    /// needs no SMLib type, which every build answers.
    ///
    /// # Errors
    /// As [`Self::smlib`]: the kernel's refusal of the body, naming why.
    pub fn native_form_check(&self) -> Result<()> {
        self.smlib().map(|_| ())
    }

    /// Why the kernel's own form (SMLib's) refused the body when it was last sent there
    /// ([`Self::smlib_refused`]'s reason); `None` when it took it or the body was not sent yet.
    /// Sends nothing.
    pub fn native_refusal_why(&self) -> Option<&str> {
        self.smlib_refused().map(|r| r.why.as_str())
    }

    /// The very same body (shared data), not just an equal-looking one. Its history (how an
    /// operation made it) is not part of it: an operation that leaves a body as it is (a cut by
    /// a tool clear of it) gives the same body, with that operation's history.
    pub fn same(&self, other: &Body) -> bool {
        self.same_shape(other)
            && self.color == other.color
            && same_shared(&self.paint, &other.paint)
            && same_shared(&self.splits, &other.splits)
            && same_shared(&self.face_sources, &other.face_sources)
            && self.regularization_protected == other.regularization_protected
    }

    /// A weak identity for caches ([`WeakBodyIdentity`]) that matches [`Body::same`] without
    /// retaining the body's B-rep record, display mesh, or kernel forms.
    pub fn weak_identity(&self) -> WeakBodyIdentity {
        WeakBodyIdentity {
            record: WeakRecord::of(&self.record),
            mesh: self.mesh.as_ref().map(std::sync::Arc::downgrade),
            color: self.color,
            paint: self.paint.as_ref().map(std::sync::Arc::downgrade),
            splits: self.splits.as_ref().map(std::sync::Arc::downgrade),
            face_sources: self.face_sources.as_ref().map(std::sync::Arc::downgrade),
            regularization_protected: self.regularization_protected,
        }
    }

    /// The very same shape (shared record or mesh), whatever its colour, paint or face splits.
    pub fn same_shape(&self, other: &Body) -> bool {
        let _span = solidcraft_profile::span("kernel", "same_shape");
        self.record.same(&other.record)
            && match (&self.mesh, &other.mesh) {
                (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }

    /// Whether this body is `source` where the rigid motion `m` puts it, read from the two records
    /// alone: so it holds for a body moved in several steps or read from a file, and for none whose
    /// shape was changed. `false` for a mesh body, and a matrix that is not a rigid motion.
    pub fn is_moved_from(&self, source: &Body, m: &[[f64; 4]; 4]) -> bool {
        !self.is_mesh()
            && !source.is_mesh()
            && crate::placement::Rigid::of_matrix(m).is_some_and(|motion| crate::placement::is_moved(&self.record, &source.record, &motion))
    }

    /// Whether face `index`'s normal in its body is its surface's natural normal (its first
    /// oriented face's `forward`, the side the record walks it by).
    pub fn face_forward(&self, index: usize) -> bool {
        self.record
            .shells
            .iter()
            .filter_map(|s| match s {
                Shell::Faces { faces, .. } => Some(faces),
                _ => None,
            })
            .flatten()
            .find(|f| f.face as usize == index)
            .is_none_or(|f| f.forward)
    }

    pub(crate) fn inherit_regularization_protection(mut self, input: &Body) -> Self {
        self.regularization_protected |= input.regularization_protected;
        self
    }

    /// This body with the lines `inputs`' faces were split along on purpose added to its own:
    /// an operation combining bodies keeps their authored splits (each line once), as it keeps
    /// their regularization protection.
    pub(crate) fn inherit_split_lines(self, inputs: &[&Body]) -> Self {
        let mut lines: Vec<Vec<Vec3>> = self.split_keep().to_vec();
        for line in inputs.iter().flat_map(|input| input.split_keep()) {
            if !lines.contains(line) {
                lines.push(line.clone());
            }
        }
        if lines.len() == self.split_keep().len() {
            return self;
        }
        self.with_split_lines(Some(std::sync::Arc::new(lines)))
    }

    /// Exact history of the operation that made this body, relative to that operation's
    /// operands (see [`crate::history`]); `None` when the operation does not report one.
    pub fn history(&self) -> Option<&crate::history::History> {
        self.history.as_deref()
    }

    /// The identity step over this body, shared by its unchanged and rigidly moved copies.
    fn kept_identity(&self) -> std::sync::Arc<crate::history::History> {
        self.placing.identity.get_or_init(|| std::sync::Arc::new(<crate::history::History as crate::history::BodyHistory>::identity(self))).clone()
    }

    /// A proved no-op: keep the geometry with identity history over this step's input.
    /// The preceding fillet's rounds refer to its own input, not to this one.
    pub(crate) fn unchanged_step(&self) -> Body {
        Body { history: Some(self.kept_identity()), rounds: None, ..self.clone() }
    }

    /// Attach the history of the operation that made this body from `operands`, after checking
    /// it describes this body.
    pub(crate) fn with_history(mut self, history: crate::history::History, operands: &[&Body]) -> Result<Self> {
        history.check(&self, operands)?;
        self.history = Some(std::sync::Arc::new(history));
        self.rounds = None;
        Ok(self)
    }

    /// [`Body::with_history`], given the operands' face and edge counts.
    pub(crate) fn with_history_counts(mut self, history: crate::history::History, operands: &[(usize, usize)]) -> Result<Self> {
        history.check_counts((self.face_count(), self.edge_count()), operands).map_err(crate::history::history_failed)?;
        self.history = Some(std::sync::Arc::new(history));
        self.rounds = None;
        Ok(self)
    }

    /// This body with `history` if it describes the body made from operands with these face
    /// and edge counts, else with none: an operation whose history could not be recorded still
    /// gives its result.
    pub(crate) fn with_checked_history(mut self, history: Option<crate::history::History>, operands: &[(usize, usize)]) -> Self {
        let counts = (self.face_count(), self.edge_count());
        self.history = history.and_then(|h| match h.check_counts(counts, operands) {
            Ok(()) => Some(std::sync::Arc::new(h)),
            Err(e) => {
                log::debug!("no history: {e}");
                None
            }
        });
        self.rounds = None;
        self
    }

    /// This body as the rounds of `edges` (each an edge of `before`, in its edge order, with its
    /// radius), turning at sharp side edges as `turn` says, made it from `before`
    /// ([`crate::blend_corner::Rounds`]).
    pub(crate) fn with_rounds(mut self, before: &Body, edges: Vec<(usize, f64)>, turn: crate::FilletTurn) -> Self {
        let rounds = crate::blend_corner::Rounds { before: before.clone(), edges, turn, step: None };
        self.rounds = Some(std::sync::Arc::new(crate::blend_corner::RoundsOf::Made(Box::new(rounds))));
        self
    }

    /// The constant-radius rounds that made this body, when they did: the body they were made
    /// on, each edge they rounded (its index in that body's edge order) with its radius, and how
    /// they turn at sharp side edges. A later round at a corner where they meet blends them again
    /// with it, so a saved model keeps this with the body ([`Body::with_rounds_of`]). The rounds
    /// of a body this one is a moved or mirrored copy of are not given: they are not over this
    /// body's history; a saved model keeps the body moved instead ([`Body::rounds_moved_from`]).
    pub fn rounds(&self) -> Option<(&Body, &[(usize, f64)], crate::FilletTurn)> {
        self.rounds.as_deref().and_then(crate::blend_corner::RoundsOf::made).map(|r| (&r.before, r.edges.as_slice(), r.turn))
    }

    /// This body as the rounds of `edges` (turning as `turn` says) made it from `before`, as
    /// [`Body::rounds`] gave them (read back from a saved model). Refused unless every edge is
    /// one of `before`'s, every radius a fillet's, and this body's history is over `before`.
    pub fn with_rounds_of(self, before: &Body, edges: Vec<(usize, f64)>, turn: crate::FilletTurn) -> Result<Body> {
        let bad = |what: &str| KernelError::Invalid(format!("rounds: {what}"));
        if edges.is_empty() || edges.len() > before.edge_count() {
            return Err(bad("no edges, or more than the body has"));
        }
        if edges.iter().any(|(e, r)| *e >= before.edge_count() || !(r.is_finite() && *r > 1e-6 && *r < 1e6)) {
            return Err(bad("an edge the body before them does not have, or a radius no fillet takes"));
        }
        let history = self.history().filter(|h| h.operands == 1).ok_or_else(|| bad("the body has no history over the body before them"))?;
        history
            .check_counts((self.face_count(), self.edge_count()), &[(before.face_count(), before.edge_count())])
            .map_err(crate::history::history_failed)?;
        Ok(self.with_rounds(before, edges, turn))
    }

    /// The body this one is a moved or mirrored copy of, and the matrix that moved it, where the
    /// move carried that body's rounds ([`crate::blend_corner::moved_rounds`]): a saved model keeps
    /// them so ([`Body::with_rounds_moved_from`]), the rounds themselves being over `from`.
    pub fn rounds_moved_from(&self) -> Option<(&Body, [[f64; 4]; 4])> {
        self.rounds.as_deref().and_then(crate::blend_corner::RoundsOf::moved_from)
    }

    /// This body as `from` moved by `matrix`, carrying `from`'s rounds, as
    /// [`Body::rounds_moved_from`] gave them (read back from a saved model). Refused unless
    /// `from` has rounds, the matrix keeps lengths, and this body's history is over `from`.
    pub fn with_rounds_moved_from(self, from: &Body, matrix: [[f64; 4]; 4]) -> Result<Body> {
        let bad = |what: &str| KernelError::Invalid(format!("moved rounds: {what}"));
        if from.rounds.is_none() {
            return Err(bad("the body moved has no rounds"));
        }
        if matrix.iter().flatten().any(|x| !x.is_finite()) || !crate::placement::keeps_lengths(&matrix) {
            return Err(bad("a matrix that does not keep lengths"));
        }
        let history = self.history().filter(|h| h.operands == 1).ok_or_else(|| bad("the body has no history over the body moved"))?;
        history
            .check_counts((self.face_count(), self.edge_count()), &[(from.face_count(), from.edge_count())])
            .map_err(crate::history::history_failed)?;
        // The rounds are moved only when first asked for, and only over a history that takes each
        // face and edge of `from` to one of this body's: one that doesn't is refused now, not left
        // to give the copy no rounds then.
        if crate::blend_corner::renumbering(history, (from.face_count(), from.edge_count())).is_none() {
            return Err(bad("the body's history is not one face and edge for each of the body moved"));
        }
        let moved = crate::blend_corner::moved_rounds(from, self, matrix);
        if moved.rounds.is_none() {
            return Err(bad("the move carries no rounds"));
        }
        Ok(moved)
    }

    /// This body with no history: an operation whose history is not known.
    pub(crate) fn without_history(mut self) -> Self {
        self.history = None;
        self.rounds = None;
        self
    }

    pub fn face_sources(&self) -> Option<&[Option<FaceSource>]> {
        self.face_sources.as_deref().map(Vec::as_slice)
    }

    /// A current wall reconstructed from an exact contiguous section run.
    /// This transient witness grants no durable source/producer identity.
    pub fn face_was_coalesced(&self, index: usize) -> bool {
        matches!(self.face_sources().and_then(|s| s.get(index)), Some(Some(FaceSource::ExtrudeSide { coalesced: true, .. })))
    }

    /// An exact construction/import plane; never inferred from tessellation.
    pub fn face_plane(&self, index: usize) -> Option<solidcore_record::Plane> {
        if index >= 50_000 {
            return None;
        }
        let source = self.face_sources()?.get(index)?.as_ref()?;
        match source {
            FaceSource::ExtrudeSide { plane, .. } | FaceSource::CertifiedExtrudeSide { plane, .. } => *plane,
            FaceSource::ExtrudeCap { plane, .. }
            | FaceSource::CertifiedExtrudeCap { plane, .. }
            | FaceSource::Box { plane, .. }
            | FaceSource::CylinderCap { plane, .. }
            | FaceSource::ShellPlanar { plane, .. } => Some(*plane),
            FaceSource::Imported { .. } => self.planar_face(index),
        }
    }

    /// Exact current planar surface for an explicitly fixed snapshot, without source lineage: the
    /// face's plane as the face faces (out of the material in a closed shell). A plane surface,
    /// or a B-spline face the kernel finds flat ([`Body::flat_spline_face`], #14346).
    pub fn planar_face(&self, index: usize) -> Option<solidcore_record::Plane> {
        if let Some(given) = self.held_face_answer("face plane", index, None, |b, id| b.face_plane(id)) {
            return given.map(|p| solidcore_record::Plane { origin: Vec3::from(p.origin), x: Vec3::from(p.x), y: Vec3::from(p.y) });
        }
        let face = self.record.faces.get(index)?;
        let (o, u, v) = match &face.surface {
            Surface::Plane { origin, u_axis, v_axis } => (v3(*origin), v3(*u_axis), v3(*v_axis)),
            Surface::PlaneThrough { origin, u_point, v_point } => {
                let o = v3(*origin);
                (o, v3(*u_point) - o, v3(*v_point) - o)
            }
            Surface::Spline { .. } | Surface::RationalSpline { .. } => return self.flat_spline_face(index),
            _ => return None,
        };
        let v = if self.face_forward(index) { v } else { -v };
        solidcore_record::Plane::new(o, u, v)
    }

    /// The plane of B-spline face `index` when the kernel finds it flat: SMLib's `IsPlanar` at
    /// the face's own tolerance, with the normal facing out of the material as the face is used
    /// ([`solidcore_ops::Body::face_plane_normal`]), through the face's first vertex. A loft's
    /// side through three or more sections is skinned as a B-spline patch even when it is flat,
    /// as a face of an imported design can be (#14346).
    fn flat_spline_face(&self, index: usize) -> Option<solidcore_record::Plane> {
        let face = self.record.faces.get(index)?;
        let vertex = face.loops.iter().find_map(|l| match l {
            Loop::Edges { edges } => edges.first().and_then(|u| self.record.edges.get(u.edge as usize)).and_then(|e| e.vertices.first().copied()),
            Loop::Vertex { vertex } => Some(*vertex),
        })?;
        let point = v3(self.record.vertices.get(vertex as usize)?.point);
        let form = self.ops_body()?;
        let (body, order) = &*form;
        let normal = body.face_plane_normal(order, index).ok()??;
        solidcore_record::Plane::from_normal(point, v3(normal.value))
    }

    /// The plane a sketch on face `index` lies in, for New Sketch's picker. A blend or a
    /// revolution is flat when the kernel finds it so, which [`Body::planar_face`] does not ask,
    /// so the other callers keep their answers. The other kinds answer as [`Body::planar_face`].
    pub fn sketch_plane_of_face(&self, index: usize) -> SketchPlane {
        // A body another kernel holds: its kernel's answer, so no record of it is made.
        if let Some(given) = self.held_face_answer("sketch plane", index, None, |b, id| b.sketch_plane(id)) {
            return given.map_or(SketchPlane::NotFlat, |p| {
                SketchPlane::Flat(solidcore_record::Plane { origin: Vec3::from(p.origin), x: Vec3::from(p.x), y: Vec3::from(p.y) })
            });
        }
        let Some(face) = self.record.faces.get(index) else { return SketchPlane::NotFlat };
        if !matches!(face.surface, Surface::Blend { .. } | Surface::PlacedRevolution { .. }) {
            return self.planar_face(index).map_or(SketchPlane::NotFlat, SketchPlane::Flat);
        }
        let Some(form) = self.ops_body() else {
            // A refusal of the moment says nothing about the face, so the caller must not keep it.
            return if self.is_mesh() || self.ops.refusal().is_some() { SketchPlane::NotFlat } else { SketchPlane::Undecided };
        };
        let (body, order) = &*form;
        let normal = match body.face_plane_normal(order, index) {
            Ok(Some(normal)) => normal,
            Ok(None) => return SketchPlane::NotFlat,
            Err(solidcore_ops::Error::Reentered | solidcore_ops::Error::Cancelled | solidcore_ops::Error::OutOfFuel { .. }) => {
                return SketchPlane::Undecided;
            }
            Err(_) => return SketchPlane::NotFlat,
        };
        let vertex = face.loops.iter().find_map(|l| match l {
            Loop::Edges { edges } => edges.first().and_then(|u| self.record.edges.get(u.edge as usize)).and_then(|e| e.vertices.first().copied()),
            Loop::Vertex { vertex } => Some(*vertex),
        });
        let Some(point) = vertex.and_then(|v| self.record.vertices.get(v as usize)).map(|v| v3(v.point)) else {
            return SketchPlane::NotFlat;
        };
        solidcore_record::Plane::from_normal(point, v3(normal.value)).map_or(SketchPlane::NotFlat, SketchPlane::Flat)
    }

    /// Whether this kernel answers exact queries of the body ([`crate::backend`]'s probes): it
    /// holds an exact form of it, not a mesh and not a record it refused. A body another kernel
    /// holds is answered through that kernel instead. The application asks this, never for the
    /// form itself.
    pub fn takes_exact_queries(&self) -> bool {
        self.ops_body().is_some()
    }

    /// Whether [`Body::ops_body`] has its answer for good: the form made, or refused for the
    /// record (a mesh, or a record solidcore-ops refuses), not a conversion stopped part way or
    /// asked from inside a kernel call, which a later query tries again.
    pub(crate) fn ops_settled(&self) -> bool {
        if let Some(own) = self.own() {
            return own.ops_settled();
        }
        self.is_mesh() || self.ops.refusal().is_some() || self.ops.get().is_some()
    }

    /// The record as solidcore-ops' body and the order of its entities, made on first use and
    /// kept for every later face ([`Body::release_kernel_form`] lets it go, and the next use
    /// makes it again). A refusal of the record is kept too, as `smlib`'s is: the same
    /// record is refused the same way again. A refusal of the moment is not kept, so a later
    /// query tries again: a call from inside a kernel call or from solidcore-ops' failure
    /// callback ([`solidcore_ops::Error::Reentered`]), a cancelled one, or one that ran out of
    /// the fuel its caller gave it. None for a mesh body.
    pub fn ops_body(&self) -> Option<OpsForm> {
        self.ops_body_result("", || KernelError::Invalid(String::new())).ok()
    }

    /// [`Body::ops_body`], keeping the kernel's refusal reason when a B-rep body's record cannot
    /// be converted into `solidcore-ops`, instead of conflating a conversion failure with a mesh
    /// body.
    pub(crate) fn ops_body_result(&self, what: &str, mesh_err: impl FnOnce() -> KernelError) -> Result<OpsForm> {
        if let Some(own) = self.own() {
            return own.ops_body_result(what, mesh_err);
        }
        if self.is_mesh() {
            return Err(mesh_err());
        }
        if let Some(refused) = self.ops.refusal() {
            return Err(refused.error(what));
        }
        if let Some(form) = self.ops.get() {
            return Ok(form);
        }
        let releases = self.ops.releases();
        // solidcore-ops' calls on this body run with the kernel's fix set.
        solidcraft_smlib::start();
        // Converted outside the cell, and without taking the turn to make it: a failure callback
        // that asked about this body again would otherwise wait for the form it is part of making.
        let fast = self.unchecked_faces();
        match solidcraft_smlib::stop::unstoppable(|| solidcore_ops::Body::from_record_unchecked(&self.record, true, &fast)) {
            Err(e @ (solidcore_ops::Error::Reentered | solidcore_ops::Error::Cancelled | solidcore_ops::Error::OutOfFuel { .. })) => {
                Err(ops_failure(what, e))
            }
            Err(e) => {
                let refused = OpsRefusal::of(&e);
                self.ops.refuse(refused.clone());
                Err(refused.error(what))
            }
            Ok(made) => Ok(self.ops.keep(made, releases)),
        }
    }

    /// [`Body::ops_body`] for a look that need not keep the form: the form the body holds, or one
    /// made from the record for the caller alone and let go with it, so a body asked once (a
    /// boolean's result looked over for creases that turn) still holds the record alone until a
    /// use asks for a form (#19629). None where [`Body::ops_body`] gives none, or the record is
    /// not converted now.
    pub(crate) fn ops_body_unkept(&self) -> Option<OpsForm> {
        self.ops_body_unkept_read().ok().flatten()
    }

    /// [`Body::ops_body_unkept`], telling a body that has no form (a mesh, or one whose
    /// conversion is refused for good: `Ok(None)`, the same answer every time) from a conversion
    /// that failed now (`Err`), which a caller that keeps what it reads must not keep.
    pub(crate) fn ops_body_unkept_read(&self) -> std::result::Result<Option<OpsForm>, ()> {
        if let Some(own) = self.own() {
            return own.ops_body_unkept_read();
        }
        if self.is_mesh() || self.ops.refusal().is_some() {
            return Ok(None);
        }
        if let Some(form) = self.ops.get() {
            return Ok(Some(form));
        }
        match self.ops_form_from_record() {
            Ok(form) => Ok(Some(std::sync::Arc::new(form))),
            Err(e @ (solidcore_ops::Error::Reentered | solidcore_ops::Error::Cancelled | solidcore_ops::Error::OutOfFuel { .. })) => {
                log::debug!("no form for this look: {e}");
                Err(())
            }
            Err(e) => {
                log::debug!("no form for this look: {e}");
                if self.ops.refuse(OpsRefusal::of(&e)).is_some() { Ok(None) } else { Err(()) }
            }
        }
    }

    /// A form made from the record now, for the caller alone: nothing of it is kept.
    fn ops_form_from_record(&self) -> solidcore_ops::Result<(solidcore_ops::Body, solidcore_ops::Order)> {
        solidcraft_smlib::start();
        let fast = self.unchecked_faces();
        solidcraft_smlib::stop::unstoppable(|| solidcore_ops::Body::from_record_unchecked(&self.record, true, &fast))
    }

    /// The form as the record gives it, the caller's own: for work whose answer must not depend on
    /// what was asked of the body before. A question asked of the shared form ([`Body::ops_body`])
    /// may make the trims a face lacks there, and raise edge tolerances with them (#45447). So this
    /// is a copy of the shared form while nothing wrote to it, else a form made from the record
    /// again. None where [`Body::ops_body`] gives none; an error where the body has a form and this
    /// one could not be made now, which is not to be taken for a body without one.
    pub(crate) fn ops_body_as_read(&self) -> Option<solidcore_ops::Result<OpsForm>> {
        if let Some(own) = self.own() {
            return own.ops_body_as_read();
        }
        let shared = self.ops_body()?;
        let (ops, order) = &*shared;
        let form = ops.copy_as_made(order).and_then(|copy| copy.map_or_else(|| self.ops_form_from_record(), Ok));
        Some(form.map(std::sync::Arc::new))
    }

    /// For each edge of `self`, the faces it bounds (each once) and its exact polyline points.
    /// Worked out once and kept with the body (clones share it, a moved copy works it out again).
    pub fn edge_faces_and_points(&self) -> Vec<(Vec<u32>, Vec<Vec3>)> {
        if self.is_mesh() {
            return Vec::new();
        }
        let edges = self.ray_kept.edges.get_or_init(|| {
            std::sync::Arc::new(
                self.edge_faces_and_points_made(|e, chord| Some(e.and_then(|e| edge_points(e, chord).ok()).unwrap_or_default())).unwrap_or_default(),
            )
        });
        (**edges).clone()
    }

    /// The same samples as `edge_faces_and_points`, for a cancellable, size-limited read.
    /// Charge at least one point per edge. Never cache a partial result or clone an
    /// over-budget cache entry. Naming can reuse the complete samples afterwards.
    pub fn bounded_edge_faces_and_points(&self, mut left: usize, cancelled: impl Fn() -> bool) -> Option<std::sync::Arc<EdgeSamples>> {
        if cancelled() || self.is_mesh() || self.edge_count() > left {
            return None;
        }
        if let Some(edges) = self.ray_kept.edges.get() {
            for (_, points) in edges.iter() {
                if cancelled() {
                    return None;
                }
                left = left.checked_sub(points.len().max(1))?;
            }
            return Some(edges.clone());
        }
        let edges = self.edge_faces_and_points_made(|e, chord| {
            let points = edge_points_while(e?, chord, |count| count <= left && !cancelled()).ok()?;
            left = left.checked_sub(points.len().max(1))?;
            Some(points)
        })?;
        let edges = std::sync::Arc::new(edges);
        let _ = self.ray_kept.edges.set(edges.clone());
        Some(edges)
    }

    fn edge_faces_and_points_made(&self, mut sample: impl FnMut(Option<&brep::Edge>, f64) -> Option<Vec<Vec3>>) -> Option<EdgeSamples> {
        let chord = (self.size() * 1e-3).max(1e-4);
        // A body another kernel holds: the faces by the topology it gives, the points on the
        // exact curves it gives ([`Body::edge_exact`]).
        if let RecordCell::Held(cell) = &self.record
            && let Some(held) = cell.topology()
        {
            let topology = crate::topology::BodyTopology::Held(held);
            return (0..held.edges.len())
                .map(|e| {
                    let fs: Vec<u32> = topology.edge_faces(e).into_iter().filter_map(|f| u32::try_from(f).ok()).collect();
                    Some((fs, sample(self.edge_exact(e).map(edge_of_exact).as_ref(), chord)?))
                })
                .collect();
        }
        self.record
            .edges
            .iter()
            .map(|e| {
                // Each face once: a seam bounds its one face from both sides.
                let fs: Vec<u32> = crate::history::faces_of(e).into_iter().map(|f| f as u32).collect();
                Some((fs, sample(Some(e), chord)?))
            })
            .collect()
    }

    /// The first face of `self` met by the ray from `origin` along `dir`, as `(distance, face_index)`.
    pub fn raycast_face(&self, origin: Vec3, dir: Vec3) -> Option<(f64, usize)> {
        if let Some(hits) = self.held_answer(|h| h.ray([origin.x, origin.y, origin.z], [dir.x, dir.y, dir.z])) {
            let first = hits.ok()?.into_iter().filter(|h| h.distance.is_finite()).min_by(|a, b| a.distance.total_cmp(&b.distance))?;
            return Some((first.distance, self.held_face_index(first.face)?));
        }
        let form = self.ops_body()?;
        let (ops, order) = &*form;
        let hit = ops.face_hit_by_ray(order, [origin.x, origin.y, origin.z], [dir.x, dir.y, dir.z]).ok()??;
        Some((hit.distance, hit.face))
    }

    /// Whether `p` lies inside or on the boundary of `self` (for a B-rep body).
    pub fn contains(&self, p: Vec3) -> bool {
        if let Some(class) = self.held_answer(|h| h.classify([p.x, p.y, p.z])) {
            return matches!(class, Ok(solidcraft_kernel_api::ClassifiedPoint::Inside | solidcraft_kernel_api::ClassifiedPoint::On { .. }));
        }
        let Some(form) = self.ops_body() else {
            return false;
        };
        let (ops, _) = &*form;
        let Ok(mut res) = ops.classify_points(&[[p.x, p.y, p.z]]) else {
            return false;
        };
        matches!(res.pop().and_then(std::result::Result::ok), Some(solidcore_ops::PointClass::Inside | solidcore_ops::PointClass::OnBoundary))
    }

    /// Every edge of `self` drawn as a polyline within a thousandth of the body's size, for
    /// finding the edge nearest a point ([`EdgeLines::nearest`]). Empty for a mesh body.
    pub fn edge_lines(&self) -> EdgeLines {
        if self.is_mesh() {
            return EdgeLines::default();
        }
        let chord = (self.size() * 1e-3).max(1e-4);
        if self.held_body().is_some() {
            // Each edge on the exact curve its kernel gives ([`Body::edge_exact`]).
            let edges = self.topology().edge_count();
            let line = |i: usize| edge_points(&edge_of_exact(self.edge_exact(i)?), chord).ok().map(|pts| (i, pts));
            return EdgeLines::new((0..edges).filter_map(line).collect());
        }
        EdgeLines::new(self.record.edges.iter().enumerate().filter_map(|(i, e)| edge_points(e, chord).ok().map(|pts| (i, pts))).collect())
    }

    /// The face of `self` nearest `p` and its exact distance, or `None` for a mesh body or empty body.
    pub fn nearest_face(&self, p: Vec3) -> Option<(f64, usize)> {
        self.nearest_faces(&[p], Some(self.full_reach())).ok()?.first().copied().flatten()
    }

    /// [`Body::nearest_face`]'s distance for each of `points`, the kernel asked for all of them
    /// together (a call per point was most of a pipe groove's read). Infinite where none is
    /// answered: a mesh or empty body, or a point the kernel can't measure.
    pub fn nearest_distances(&self, points: &[Vec3]) -> Vec<f64> {
        match self.nearest_faces(points, Some(self.full_reach())) {
            Ok(found) => found.into_iter().map(|f| f.map_or(f64::INFINITY, |(d, _)| d)).collect(),
            Err(_) => vec![f64::INFINITY; points.len()],
        }
    }

    /// How far [`Body::nearest_face`] looks: 100 times the body's span, never less than 100 mm.
    fn full_reach(&self) -> f64 {
        self.size().max(1.0) * 100.0
    }

    /// For each of `points`, the nearest face and its exact distance (the first face of equals),
    /// looked for as far as `farthest`, or however far the point is
    /// ([`solidcore_ops::Body::nearest_faces`]). `None` for a point the kernel can't measure, and
    /// for all of them on a body without solidcore form. An error only for a call stopped part way
    /// (cancelled, reentered or out of fuel).
    pub(crate) fn nearest_faces(&self, points: &[Vec3], farthest: Option<f64>) -> Result<Vec<Option<(f64, usize)>>> {
        let mut out = vec![None; points.len()];
        let mut open: Vec<(usize, Vec3)> = points.iter().copied().enumerate().filter(|(_, p)| p.is_finite()).collect();
        // A body another kernel than solidcore holds: its kernel's distances, a point at a time, so
        // no record of it is made. A point it refuses or gives no answer for, or none near enough
        // to be sure of, the record answers.
        if self.own().is_none() && matches!(self.record, RecordCell::Held(_)) {
            let reach = farthest.unwrap_or_else(|| self.full_reach());
            open.retain(|&(i, p)| {
                let Some(Ok(given)) = self.held_face_distances(p, reach) else { return true };
                let nearest = given.into_iter().map(|(f, d)| (d, f)).min_by(|a, b| a.0.total_cmp(&b.0));
                let sure = farthest.is_some() || nearest.is_some_and(|(d, _)| d <= reach);
                if sure && let Some(slot) = out.get_mut(i) {
                    *slot = nearest;
                }
                !sure
            });
        }
        if open.is_empty() {
            return Ok(out);
        }
        let form = match self.ops_body_result("nearest face", || KernelError::Invalid("nearest face: a mesh body".into())) {
            Ok(form) => form,
            Err(_) if self.ops_settled() => return Ok(out),
            Err(e) => return Err(e),
        };
        let (ops, order) = &*form;
        let mut ask = |some: &[(usize, Vec3)]| -> Result<bool> {
            let xyz: Vec<[f64; 3]> = some.iter().map(|(_, p)| [p.x, p.y, p.z]).collect();
            match ops.nearest_faces(order, &xyz, farthest) {
                Ok(found) => {
                    for ((i, _), face) in some.iter().zip(found) {
                        if let Some(slot) = out.get_mut(*i) {
                            *slot = face;
                        }
                    }
                    Ok(true)
                }
                Err(e) if crate::surface_trim::stopped_part_way(&e) => Err(ops_failure("nearest face", e)),
                Err(_) => Ok(false),
            }
        };
        // One point the kernel can't measure fails the call for all: each is asked alone.
        if !ask(&open)? && open.len() > 1 {
            for one in open.chunks(1) {
                ask(one)?;
            }
        }
        Ok(out)
    }

    /// The distance from each of `points` to the nearest face, at most `slack` more than the exact
    /// least, and whether the point lies in the material where that face tells it
    /// ([`solidcore_ops::Body::surface_distances`]); `None` where the nearest face is not known: for the many points of another body's surface ([`Body::area_samples`]), wherever they
    /// lie, where [`Body::nearest_distances`] is for a few and gives up far off. In parts on several
    /// threads, each on a copy of the body, as the kernel holds a body for a whole call; the parts
    /// depend on the points alone, never on the threads. Stops with the work over this thread.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for a point or `slack` that is not finite or a `slack` below zero;
    /// [`KernelError::Stopped`] for a stop; [`KernelError::Failed`] for a mesh body and the
    /// kernel's failure.
    pub fn surface_distances(&self, points: &[Vec3], slack: f64) -> Result<Vec<Option<(f64, Option<bool>)>>> {
        if !(slack.is_finite() && slack >= 0.0) {
            return Err(KernelError::Invalid("surface distances: the slack is not a length".into()));
        }
        self.on_copies("surface distances", points, |own, order, _, xyz| own.surface_distances(order, xyz, slack))
    }

    /// Whether each of `points` lies in the material, `None` for one the kernel cannot tell (on a
    /// face, say), where `clear` holds for each a distance no face is nearer than
    /// ([`solidcore_ops::Body::material_at_points`]: neighbours that near share an answer). For the
    /// many points of another body's surface, in parts as [`Body::surface_distances`].
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for a point that is not finite or a `clear` that does not hold a
    /// distance for each; [`KernelError::Stopped`] for a stop; [`KernelError::Failed`] for a mesh
    /// body and the kernel's failure.
    pub fn material_at_points(&self, points: &[Vec3], clear: &[f64]) -> Result<Vec<Option<bool>>> {
        if clear.len() != points.len() {
            return Err(KernelError::Invalid("material at points: not a clear distance for each point".into()));
        }
        self.on_copies("material at points", points, |own, _, from, xyz| {
            own.material_at_points(xyz, clear.get(from..from + xyz.len()).unwrap_or_default())
        })
    }

    /// `ask` for `points` in parts on several threads, each on a copy of the body and its order, as
    /// the kernel holds a body for a whole call: with the index of the part's first point and the
    /// part's points. The answers in the points' order.
    fn on_copies<T: Send>(
        &self,
        what: &'static str,
        points: &[Vec3],
        ask: impl Fn(&solidcore_ops::Body, &solidcore_ops::Order, usize, &[[f64; 3]]) -> solidcore_ops::Result<Vec<T>> + Sync,
    ) -> Result<Vec<T>> {
        /// The least points a part holds and the most parts: a part copies the body and makes its
        /// search structures once, so a large ask is made of longer parts, not of more copies.
        const PART: usize = 4096;
        const PARTS: usize = 32;
        const THREADS: usize = 16;
        let form = self.exact_form(what)?;
        let (body, order) = &*form;
        let size = points.len().div_ceil(PARTS).max(PART);
        let parts: Vec<(usize, &[Vec3])> = points.chunks(size).enumerate().map(|(i, part)| (i * size, part)).collect();
        let answered = crate::par::map_on_threads(&parts, THREADS, |(from, part)| {
            let xyz: Vec<[f64; 3]> = part.iter().map(|p| [p.x, p.y, p.z]).collect();
            crate::watch::under_stop(|| {
                let (own, order) = body.copy_with_order(order)?;
                ask(&own, &order, *from, &xyz)
            })
            .map_err(|e| ops_failure(what, e))
        });
        let mut out = Vec::with_capacity(points.len());
        for part in answered {
            out.extend(part.ok_or_else(|| KernelError::Internal(format!("{what}: a worker failed")))??);
        }
        Ok(out)
    }

    /// The face of `self` nearest `p` within `tol`, or `None`.
    pub fn face_at(&self, p: Vec3, tol: f64) -> Option<usize> {
        self.face_and_dist_at(p, tol).map(|(_, f)| f)
    }

    /// The face of `self` nearest `p` within `tol` and its exact distance, or `None`.
    pub fn face_and_dist_at(&self, p: Vec3, tol: f64) -> Option<(f64, usize)> {
        if !p.is_finite() {
            return None;
        }
        // A body another kernel holds: its kernel's distances, in face order as solidcore's, so no
        // record of it is made. Its error or panic is logged and the record answers, as for its
        // rays ([`Body::fire_rays`]).
        match self.held_face_distances(p, tol) {
            Some(Ok(given)) => return nearest_within(given, tol),
            Some(Err(e)) => {
                log::warn!("the body {} holds gives no face distances ({e}); its record answers", self.held_body().map_or("?", |h| h.backend().0))
            }
            None => {}
        }
        nearest_within(self.record_face_distances_near_each(&[p], tol, |near| near).ok()?.pop()?, tol)
    }

    /// [`Body::face_and_dist_at`] of each of `pts`, in order, from one kernel pass for many points
    /// instead of one per point. A point that is not finite has no face, as its own call answers,
    /// and only the finite points are measured. `Err` where the pass fails (a face the kernel
    /// cannot measure near any of the points, or the kernel holding the body gives an error for
    /// one): each point's own call still answers then.
    pub fn faces_and_dists_at(&self, pts: &[Vec3], tol: f64) -> Result<Vec<Option<(f64, usize)>>> {
        let finite: Vec<Vec3> = pts.iter().copied().filter(|p| p.is_finite()).collect();
        let mut near = self.face_distances_near_each(&finite, tol, |near| nearest_within(near, tol))?.into_iter();
        Ok(pts.iter().map(|p| if p.is_finite() { near.next().flatten() } else { None }).collect())
    }

    /// [`Body::face_at`] for each point in order, sharing a kernel pass across points.
    /// A missing face is a `None` *entry*. An outer `None` asks the caller to use `face_at`
    /// individually: the batch failed, or another kernel holds the body and must answer first.
    pub fn try_faces_at(&self, points: &[Vec3], tol: f64) -> Option<Vec<Option<usize>>> {
        if self.held_body().is_some() || points.iter().any(|p| !p.is_finite()) {
            return None;
        }
        let form = self.ops_body()?;
        let (ops, order) = &*form;
        // The kernel returns a dense row per face. Bound the temporary matrix to 256k
        // distances (or one point's column on a larger body), even on a large pattern.
        let batch = (262_144 / order.faces.len().max(1)).clamp(1, 1024);
        let mut out = Vec::with_capacity(points.len());
        for chunk in points.chunks(batch) {
            let at: Vec<_> = chunk.iter().map(|p| [p.x, p.y, p.z]).collect();
            let rows = ops.face_distances_within(order, &at, tol).ok()?;
            if rows.len() != order.faces.len() || rows.iter().any(|row| row.len() != chunk.len()) {
                return None;
            }
            // As in face_and_dist_at, a tie keeps the first face in record order.
            let mut nearest = vec![None; chunk.len()];
            for (face, row) in rows.into_iter().enumerate() {
                for (best, distance) in nearest.iter_mut().zip(row) {
                    if let Some(d) = distance
                        && d <= tol
                        && best.as_ref().is_none_or(|(old, _)| d.total_cmp(old).is_lt())
                    {
                        *best = Some((d, face));
                    }
                }
            }
            out.extend(nearest.into_iter().map(|hit| hit.map(|(_, face)| face)));
        }
        Some(out)
    }

    /// Each face's box, in face order ([`solidcore_ops::Body::face_boxes`]): a point further
    /// than `r` from a face's box is further than `r` from the face by [`crate::point_closest`].
    /// `None` for a mesh body, or one the kernel can't take or box.
    pub fn face_boxes(&self) -> Option<Vec<Aabb3>> {
        let form = self.ops_body()?;
        let (ops, order) = &*form;
        let boxes = ops.face_boxes(order).ok()?;
        Some(boxes.into_iter().map(|[lo, hi]| Aabb3 { min: v3(lo), max: v3(hi) }).collect())
    }

    /// For each face, in face order, whether its box ([`Body::face_boxes`]) lies within `tol`
    /// plus the body's largest vertex or edge band of `p`. [`Body::point_lies_on_face`] also
    /// takes a surface foot within a vertex's or an edge's band (the larger of `tol`, the
    /// body's tolerance and that vertex's or edge's own) as on the face, and such a foot may lie
    /// outside the face's box by that band (#31281 review): a face whose box is further than
    /// `tol` plus the largest band cannot hold `p`, so only the others are kept. `None` for a
    /// mesh body, or one the kernel can't take or box.
    #[must_use]
    pub fn faces_near(&self, p: Vec3, tol: f64) -> Option<Vec<bool>> {
        let r = &*self.record;
        let band = r.vertices.iter().map(|v| v.tolerance).chain(r.edges.iter().map(|e| e.tolerance)).fold(r.tolerance.max(tol), f64::max);
        let reach = tol + band;
        Some(self.face_boxes()?.iter().map(|b| b.distance_to(p) <= reach).collect())
    }

    /// Whether blends made in one call on `before`, giving this body, kept to their copies
    /// (#6478): every group of faces they added or changed lies near the picks of exactly one
    /// copy (`copies`, each copy's pick points on the edges it blends), judged from both bodies'
    /// face boxes within the larger tolerance ([`cad_geom::blend_groups::blends_kept_apart`]).
    /// Where the loose boxes of [`Body::face_boxes`] do not show the copies apart and the blend's
    /// size is given (`reach`), this body's faces that meet by them are judged again by their tight
    /// boxes, each widened by `reach`: the faces must stay well clear of each other, not merely
    /// miss. Without `reach` the loose boxes decide.
    /// `false` when either body gives no face boxes (a mesh, or one the kernel can't box).
    pub fn blends_kept_apart_from(&self, before: &Body, copies: &[Vec<Vec3>], reach: Option<f64>) -> bool {
        let (Some(old), Some(new)) = (before.face_boxes(), self.face_boxes()) else { return false };
        let tol = self.tolerance().max(before.tolerance());
        let form = self.ops_body();
        cad_geom::blend_groups::blends_kept_apart(&old, &new, copies, tol, |f| {
            let reach = reach?;
            let (ops, order) = &**form.as_ref()?;
            let [lo, hi] = ops.face_tight_box(order, f).ok()?;
            Some(Aabb3 { min: v3(lo), max: v3(hi) }.inflated(reach))
        })
    }

    /// The radial outline in the sketch plane. `None` asks the caller to use the
    /// display mesh for a tilted body that exceeds the exact section budget.
    pub(crate) fn spun_profile(&self, origin: Vec3, direction: Vec3, plane: &Plane, intervals: u16) -> Result<Option<Vec<Vec<Vec2>>>> {
        let Some(place) = cad_geom::axis_geom::spun_in_plane(plane, origin, direction) else { return Ok(Some(Vec::new())) };
        if let Some(mesh) = &self.mesh {
            let points = cad_geom::axis_geom::spun_mesh_samples(&mesh.to_mesh(), origin, direction, intervals, crate::watch::stopped)
                .ok_or_else(|| KernelError::Stopped("Spun Profile: cancelled".into()))?;
            return Ok(Some(vec![points.into_iter().map(place).collect()]));
        }
        let form = self.exact_form("Spun Profile")?;
        guard("Spun Profile", || {
            let (body, _) = &*form;
            let profile = crate::watch::under_stop(|| body.radial_profile(origin.into(), direction.into(), intervals, self.tolerance()))
                .map_err(|e| ops_failure("Spun Profile", e))?;
            Ok(profile.map(|runs| runs.into_iter().map(|run| run.into_iter().map(&place).collect()).collect()))
        })
    }

    /// Exact curves where `plane` cuts a trimmed face. A missed face has no curves.
    pub fn face_plane_section(&self, face: usize, plane: &solidcore_record::Plane) -> Result<Vec<(Curve, [f64; 2])>> {
        let form = self.ops_body().ok_or_else(|| KernelError::Invalid("plane section requires an exact body".into()))?;
        let (body, order) = &*form;
        let p = plane.origin;
        let n = plane.normal();
        guard("plane section", || match solidcore_ops::sweep::face_section(body, order, face, [p.x, p.y, p.z], [n.x, n.y, n.z], self.tolerance()) {
            Ok(curves) => curves
                .into_iter()
                .map(|(curve, interval)| {
                    let record = curve.to_record().map_err(|e| KernelError::Failed(format!("plane section curve: {e}")))?;
                    Ok((record.nurbs.unwrap_or(record.curve), interval))
                })
                .collect(),
            Err(solidcore_ops::Error::Empty) => Ok(Vec::new()),
            Err(e) => Err(KernelError::Failed(format!("plane section: {e}"))),
        })
    }

    /// Exact plane sections labelled by record face, retaining shared boundaries per face.
    pub fn plane_sections(&self, plane: &solidcore_record::Plane) -> Result<Vec<(usize, Curve, [f64; 2])>> {
        self.selected_plane_sections(plane, &(0..self.face_count()).collect::<Vec<_>>())
    }

    /// Exact sections of selected record faces, without sectioning unrelated faces.
    pub fn selected_plane_sections(&self, plane: &solidcore_record::Plane, faces: &[usize]) -> Result<Vec<(usize, Curve, [f64; 2])>> {
        let form = self.ops_body().ok_or_else(|| KernelError::Invalid("plane section requires an exact body".into()))?;
        let (body, order) = &*form;
        let p = plane.origin;
        let n = plane.normal();
        guard("plane section", || {
            match solidcore_ops::sweep::selected_sections(body, order, faces, [p.x, p.y, p.z], [n.x, n.y, n.z], self.tolerance()) {
                Ok(curves) => curves
                    .into_iter()
                    .map(|(face, curve, interval)| {
                        let record = curve.to_record().map_err(|e| KernelError::Failed(format!("plane section curve: {e}")))?;
                        Ok((face, record.nurbs.unwrap_or(record.curve), interval))
                    })
                    .collect(),
                Err(solidcore_ops::Error::Empty) => Ok(Vec::new()),
                Err(e) => Err(KernelError::Failed(format!("plane section: {e}"))),
            }
        })
    }

    /// The face holding `p` within the body's modelling tolerance. Distances are to the exact
    /// trimmed faces, including their circular rims, never to display triangles. At a shared
    /// edge the nearest face wins, with record order breaking an exact tie. A point away from
    /// every face (or a mesh body) holds no B-rep face.
    pub fn face_at_point(&self, p: Vec3) -> Result<Option<usize>> {
        let tolerance = self.tolerance();
        Ok(holding(self.face_distances_near(p, tolerance)?, tolerance))
    }

    /// [`Body::face_at_point`] of each of `pts`, in order, from one kernel pass for many points
    /// instead of one per point. `Err` where the pass fails, as [`Body::faces_and_dists_at`], and
    /// for a point that is not finite, as `face_at_point` fails for it.
    pub fn faces_at_points(&self, pts: &[Vec3]) -> Result<Vec<Option<usize>>> {
        let tolerance = self.tolerance();
        self.face_distances_near_each(pts, tolerance, |near| holding(near, tolerance))
    }

    /// The face nearest `p` by exact trimmed-face distance, provided it lies within `reach`.
    /// This is for a pick that must keep an older, wider reach: the exact distance only
    /// chooses between the faces near a rim, so a point near a curved face's display triangle
    /// still finds that face. A mesh body holds no B-rep face.
    pub fn face_within(&self, p: Vec3, reach: f64) -> Result<Option<usize>> {
        Ok(self.nearest_face_query(p, reach)?.filter(|(d, _)| *d <= reach).map(|(_, face)| face))
    }

    /// Whether each point has a trimmed face within reach, in input order.
    /// Shares the face boxes and closest-point solvers across nearby samples.
    /// Returns the same predicate as `face_within(p, reach)?.is_some()`.
    pub fn points_within_faces(&self, points: &[Vec3], reach: f64) -> Result<Vec<bool>> {
        let mut found = vec![false; points.len()];
        if points.is_empty() {
            return Ok(found);
        }
        // A body another kernel holds answers a point at a time, without a record made of it, and
        // its error is the answer, as `face_within`'s is. Solidcore's own form of a body the
        // loopback kernel holds is asked below, all points together.
        if self.own().is_none() && matches!(self.record, RecordCell::Held(_)) {
            return points.iter().map(|p| Ok(self.face_within(*p, reach)?.is_some())).collect();
        }
        let Some(form) = self.ops_body() else { return Ok(found) };
        let (ops, order) = &*form;
        // The underlying result is dense, one Option<f64> per face per point.
        // Limit temporary storage even for a highly subdivided body.
        let batch = (65_536 / self.face_count().max(1)).clamp(1, 2048);
        for (samples, flags) in points.chunks(batch).zip(found.chunks_mut(batch)) {
            let xyz: Vec<_> = samples.iter().map(|p| [p.x, p.y, p.z]).collect();
            let distances = ops.face_distances_within(order, &xyz, reach).map_err(|e| KernelError::Failed(format!("faces near points: {e}")))?;
            for row in distances {
                for (flag, distance) in flags.iter_mut().zip(row) {
                    *flag |= distance.is_some_and(|d| d <= reach);
                }
            }
        }
        Ok(found)
    }

    /// For each of `points`, in order, the faces within `reach` of it by the exact distance to the
    /// trimmed face, in face order: [`Body::faces_within`] for many points at once. Only a face
    /// whose box ([`Body::face_boxes`]) comes within reach of a point is measured from it, all of
    /// them in one kernel call. Only the faces `among` are looked at.
    ///
    /// # Errors
    /// For a mesh body or one the kernel can't take, and when a distance can't be measured.
    pub fn faces_within_each(&self, points: &[Vec3], among: &[usize], reach: f64) -> Result<Vec<Vec<usize>>> {
        let mut wanted = vec![false; self.face_count()];
        for face in among {
            if let Some(slot) = wanted.get_mut(*face) {
                *slot = true;
            }
        }
        let is_wanted = |face: usize| wanted.get(face) == Some(&true);
        if self.held_body().is_some() {
            return points
                .iter()
                .map(|p| Ok(self.faces_within(*p, reach)?.into_iter().map(|(face, _)| face).filter(|face| is_wanted(*face)).collect()))
                .collect();
        }
        let boxes = self.face_boxes().ok_or_else(|| KernelError::Invalid("faces near points: no exact faces".into()))?;
        let near = |p: &Vec3| -> Vec<usize> {
            boxes.iter().enumerate().filter(|(face, b)| is_wanted(*face) && b.distance_to(*p) <= reach).map(|(face, _)| face).collect()
        };
        let mut found: Vec<Vec<usize>> = points.iter().map(near).collect();
        let pairs: Vec<(usize, [f64; 3])> =
            points.iter().zip(&found).flat_map(|(p, faces)| faces.iter().map(|face| (*face, [p.x, p.y, p.z]))).collect();
        if pairs.is_empty() {
            return Ok(found);
        }
        let mut measured = self.closest_on_faces(&pairs)?.into_iter();
        let mut failed = false;
        for faces in &mut found {
            faces.retain(|_| match measured.next().flatten() {
                Some(closest) => closest.distance <= reach,
                None => {
                    failed = true;
                    false
                }
            });
        }
        if failed { Err(KernelError::Failed("faces near points: a distance can't be measured".into())) } else { Ok(found) }
    }

    /// Every face within `reach` of `p`, by its exact distance to the trimmed face, in face
    /// order. A point on an edge or corner is within reach of each face that meets there. A mesh
    /// body holds no B-rep face, so none. The kernel also answers the nearest face, and faces it
    /// could not rule out, past the reach: those are left out here.
    pub fn faces_within(&self, p: Vec3, reach: f64) -> Result<Vec<(usize, f64)>> {
        Ok(self.face_distances_near(p, reach)?.into_iter().filter(|(_, d)| *d <= reach).collect())
    }

    /// Every edge within `reach` of `p`, by its exact distance to the edge's own curve between its
    /// ends, in edge order: the seam a round face closes along is one of them. A point on a vertex
    /// is within reach of each edge that ends there. None for a mesh body, which has no edges, and
    /// for a point that is not finite.
    ///
    /// An edge is ruled out by the box that holds its curve ([`edge_curve_bounds`]), never by
    /// points along it, and each edge left is searched as a whole
    /// ([`crate::curvature_comb::edge_closest_point`]). A body another kernel holds is measured by
    /// its kernel, or on the curves it gives, and its record is not made for it.
    ///
    /// # Errors
    /// The kernel's refusal to measure an edge that can be within reach, or its stop.
    pub fn edges_within(&self, p: Vec3, reach: f64) -> Result<Vec<(usize, f64)>> {
        if self.is_mesh() || !p.is_finite() {
            return Ok(Vec::new());
        }
        let mut near = Vec::new();
        if self.held_body().is_some() {
            // How far its kernel may let a curve stray from the points it looks for the nearest on.
            let held = self.held_query().map(|held| (held, (self.size() * 1e-4).max(1e-4)));
            for edge in 0..self.edge_count() {
                let off = match &held {
                    Some((held, sag)) => held.edge_distance(edge, p, *sag),
                    None => crate::curvature_comb::edge_distance(self, edge, p)?,
                };
                near.extend(off.map(|off| (edge, off)));
            }
        } else {
            let corner = |v: Vec3| [v.x, v.y, v.z];
            for (edge, e) in self.record().edges.iter().enumerate() {
                let mut b = Aabb3::EMPTY;
                let held_in = edge_curve_bounds(e.parameters(), e.interval, &mut b);
                if held_in.is_some() && !solidcore_ops::affine::point_may_reach_box(corner(b.min), corner(b.max), corner(p), reach) {
                    continue;
                }
                near.extend(crate::curvature_comb::edge_closest_point(self, edge, p)?.map(|on| (edge, on.dist(p))));
            }
        }
        near.retain(|(_, off)| *off <= reach);
        Ok(near)
    }

    /// The faces the kernel answers a distance for from `p` within `reach`, in face order: every
    /// face within the reach, and perhaps others past it (the nearest is always answered).
    pub(crate) fn face_distances_near(&self, p: Vec3, reach: f64) -> Result<Vec<(usize, f64)>> {
        Ok(self.face_distances_near_each(&[p], reach, |near| near)?.pop().unwrap_or_default())
    }

    /// `answer` of [`Body::face_distances_near`] for each of `pts`, in order. A body another
    /// kernel holds: its kernel's distances, renumbered into face order, asked point by point
    /// ([`Body::held_face_distances`]), so no record of it is made; the points it gives no
    /// answer for are measured as solidcore's own body's are. Solidcore's own body: a kernel pass
    /// per [`NEAR_POINTS_PER_PASS`] points ([`Body::record_face_distances_near_each`]).
    pub(crate) fn face_distances_near_each<T>(&self, pts: &[Vec3], reach: f64, answer: impl Fn(Vec<(usize, f64)>) -> T) -> Result<Vec<T>> {
        if !matches!(self.record, RecordCell::Held(_)) {
            return self.record_face_distances_near_each(pts, reach, answer);
        }
        let mut given = Vec::with_capacity(pts.len());
        let mut rest = Vec::new();
        for &p in pts {
            match self.held_face_distances(p, reach) {
                Some(near) => given.push(Some(answer(near?))),
                None => {
                    given.push(None);
                    rest.push(p);
                }
            }
        }
        // One measured answer for each point the kernel gave none for, in order.
        let mut measured = self.record_face_distances_near_each(&rest, reach, &answer)?.into_iter();
        Ok(given.into_iter().filter_map(|g| g.or_else(|| measured.next())).collect())
    }

    /// `answer` of the faces solidcore's form of the body answers a distance for from each of
    /// `pts` within `reach`, in order, a kernel pass per [`NEAR_POINTS_PER_PASS`] points. The
    /// kernel measures each point on its own (which faces' boxes it reaches, its distance to
    /// each), so a point answers as it does alone. Each pass is reduced to its points' answers
    /// before the next, so its distances are held for one pass only.
    fn record_face_distances_near_each<T>(&self, pts: &[Vec3], reach: f64, answer: impl Fn(Vec<(usize, f64)>) -> T) -> Result<Vec<T>> {
        // No point, no form asked for: a held body its kernel answered for makes no record here.
        if pts.is_empty() {
            return Ok(Vec::new());
        }
        let Some(form) = self.ops_body() else { return Ok(pts.iter().map(|_| answer(Vec::new())).collect()) };
        let (ops, order) = &*form;
        let mut out = Vec::new();
        for chunk in pts.chunks(NEAR_POINTS_PER_PASS) {
            let xyz: Vec<[f64; 3]> = chunk.iter().map(|p| [p.x, p.y, p.z]).collect();
            let dists = ops.face_distances_within(order, &xyz, reach).map_err(|e| ops_failure("face at point", e))?;
            let mut near = vec![Vec::new(); chunk.len()];
            for (f, row) in dists.into_iter().enumerate() {
                for (faces, d) in near.iter_mut().zip(row) {
                    if let Some(d) = d {
                        faces.push((f, d));
                    }
                }
            }
            out.extend(near.into_iter().map(&answer));
        }
        Ok(out)
    }

    /// [`Body::face_distances_near`] as the kernel holding the body answers
    /// ([`solidcraft_kernel_api::HeldBody::face_distances`]), in face order. `None` when no other
    /// kernel holds it, or it gives no topology to number the faces by or no answer (a panic is
    /// logged): the record answers then. A face id its topology does not have is an error.
    fn held_face_distances(&self, p: Vec3, reach: f64) -> Option<Result<Vec<(usize, f64)>>> {
        let RecordCell::Held(cell) = &self.record else { return None };
        let numbering = cell.numbering()?;
        let given = match crate::guard("face distances", || cell.body.face_distances([p.x, p.y, p.z], reach).transpose().map_err(KernelError::from)) {
            Ok(given) => given?,
            Err(e) => return Some(Err(e)),
        };
        Some((|| {
            let mut out = given
                .into_iter()
                .map(|(id, d)| {
                    let face = numbering
                        .faces
                        .get(&id)
                        .ok_or_else(|| KernelError::Invalid(format!("face distances: the kernel names a face {id} its topology does not have")))?;
                    Ok((*face as usize, d))
                })
                .collect::<Result<Vec<_>>>()?;
            out.sort_by_key(|&(f, _)| f);
            Ok(out)
        })())
    }

    /// The nearest point to `p` of the faces or edges `to` (canonical indices) as the kernel
    /// holding the body answers ([`solidcraft_kernel_api::HeldBody::closest_to_point`]): the point
    /// and its distance, `Ok(None)` when it finds none. `None` when no other kernel holds it, it
    /// gives no topology to name them by, a member is past the body's, or it gives no answer (a
    /// panic is logged): the record answers then.
    pub(crate) fn held_closest_to_point(&self, p: Vec3, to: crate::Members<'_>) -> Option<Result<Option<(Vec3, f64)>>> {
        let RecordCell::Held(cell) = &self.record else { return None };
        let numbering = cell.numbering()?;
        let (faces, edges): (Vec<u64>, Vec<u64>) = match to {
            crate::Members::Faces(f) => (f.iter().map(|&i| numbering.face_id(i)).collect::<Option<_>>()?, Vec::new()),
            crate::Members::Edges(e) => (Vec::new(), e.iter().map(|&i| numbering.edge_id(i)).collect::<Option<_>>()?),
        };
        match crate::guard("closest point", || cell.body.closest_to_point([p.x, p.y, p.z], &faces, &edges).transpose().map_err(KernelError::from)) {
            Ok(given) => Some(Ok(given?.map(|(at, d)| (Vec3::from(at), d)))),
            Err(e) => Some(Err(e)),
        }
    }

    fn nearest_face_query(&self, p: Vec3, reach: f64) -> Result<Option<(f64, usize)>> {
        Ok(nearest(self.face_distances_near(p, reach)?))
    }

    /// Where the rim of `faces` cuts `outline`, a curve over `interval` lying in the plane through
    /// `point` square to `normal`: the outline's parameters, in order, each exact on the surface
    /// across the rim ([`solidcore_ops::Body::outline_cuts`]). `Err` for a mesh body and for each
    /// refusal, by its cause.
    pub fn outline_cuts(&self, faces: &[usize], outline: &Curve, interval: [f64; 2], point: Vec3, normal: Vec3) -> Result<Vec<f64>> {
        let form = self.ops_body_result("outline cuts", || KernelError::Invalid("outline cuts need an exact body".into()))?;
        let (body, order) = &*form;
        body.outline_cuts(order, faces, outline, interval, point.into(), normal.into()).map_err(|e| match e {
            solidcore_ops::Error::Argument => KernelError::Invalid(
                "outline cuts: an index past the faces, a face with no side that faces out, a coordinate that is not finite, or an outline the kernel can't hold".into(),
            ),
            solidcore_ops::Error::Unsupported(why) => KernelError::Invalid(format!("outline cuts: {why}")),
            e => KernelError::Failed(format!("outline cuts: {e}")),
        })
    }

    /// Two extreme points of the exact trim curves of `faces` in the direction `axis`.
    pub fn face_boundary_ends(&self, faces: &[usize], axis: Vec3) -> Result<Option<[Vec3; 2]>> {
        let form = self.ops_body_result("face boundary ends", || KernelError::Invalid("face boundary ends need an exact body".into()))?;
        let (body, order) = &*form;
        body.face_boundary_ends(order, faces, axis.into())
            .map(|ends| ends.map(|ends| ends.map(Vec3::from)))
            .map_err(|why| ops_failure("face boundary ends", why))
    }

    /// Whether a cylinder generator reaches the selected trims. The plane contains the generator and cylinder axis.
    pub fn cylinder_generator_meets_faces(&self, faces: &[usize], through: Vec3, axis: Vec3, plane_normal: Vec3, tolerance: f64) -> Result<bool> {
        let form = self.ops_body_result("line on faces", || KernelError::Invalid("line on faces needs an exact body".into()))?;
        let (body, order) = &*form;
        body.cylinder_generator_meets_faces(order, faces, through.into(), axis.into(), plane_normal.into(), tolerance)
            .map_err(|why| ops_failure("line on faces", why))
    }

    /// Exact polyline samples for each non-seam edge bordering `face` of `self`.
    pub fn face_edge_polylines(&self, face: usize) -> Vec<Vec<Vec3>> {
        if self.is_mesh() {
            return Vec::new();
        }
        let Some(f) = self.record.faces.get(face) else {
            return Vec::new();
        };
        let chord = (self.size() * 1e-3).max(1e-4);
        let mut out = Vec::new();
        for l in &f.loops {
            let brep::Loop::Edges { edges } = l else { continue };
            for ue in edges {
                let Some(e) = self.record.edges.get(ue.edge as usize) else { continue };
                if let Ok(pts) = edge_points(e, chord) {
                    out.push(pts);
                }
            }
        }
        out
    }

    /// A point on face `face` of `self` inside its trims, off its boundary: SMLib's internal point
    /// of the face (`CalculateAnInternalPoint`), for a pick that must fall in the face's own region
    /// (a profile drawn from the face). A mesh body's face is a facet of its display mesh (the
    /// mesh [`Body::mesh`] gives, in this body's frame, so a placed copy answers placed): the
    /// centroid of the facet's largest triangle (`solidcore_tess::facet_inside`). `Err` for
    /// a face the kernel can't place a point in, or a facet with no triangle.
    pub fn point_inside_face(&self, face: usize) -> Result<Vec3> {
        if let Some(m) = &self.mesh {
            let facet = u32::try_from(face).map_err(|_| KernelError::Invalid("a point inside a face: no such facet".into()))?;
            return solidcore_tess::facet_inside(&m.to_mesh(), facet)
                .ok_or_else(|| KernelError::Invalid("a point inside a face: the facet has no triangle".into()));
        }
        // Ask for this face alone, in canonical order. The former all-face export could
        // lose this answer when an unrelated face had no internal point.
        let form = self.exact_form("face internal point")?;
        let (body, order) = &*form;
        // (under the job's stop token: a direct ops call has none of its own)
        guard("face internal point", || {
            crate::watch::under_stop(|| body.face_internal_point(order, face)).map(v3).map_err(|e| ops_failure("face internal point", e))
        })
    }

    /// For each of `faces`, a point inside it ([`Body::point_inside_face`]) with the face's outward
    /// normal there ([`Body::face_normal_at`]); `None` for a face without one of the two. All are
    /// read from one copy of the body, so a body with many faces is not copied for each.
    ///
    /// # Errors
    /// A stop, or a body the kernel cannot copy.
    pub fn points_inside_faces(&self, faces: &[usize]) -> Result<Vec<Option<(Vec3, Vec3)>>> {
        let form = if matches!(self.record, RecordCell::Held(_)) { None } else { self.ops_body() };
        let Some(form) = form else {
            // A mesh, or a body another kernel holds: face by face.
            let one = |face: usize| self.point_inside_face(face).and_then(|p| Ok(self.face_normal_at(face, p)?.map(|n| (p, n))));
            return faces
                .iter()
                .map(|&face| match one(face) {
                    Err(e @ KernelError::Stopped(_)) => Err(e),
                    other => Ok(other.ok().flatten()),
                })
                .collect();
        };
        const WHAT: &str = "points inside the faces";
        let (ops, order) = &*form;
        // The queries fill in trims and tolerances, which must not reach the body others read.
        // The copy numbers its faces anew, so they are asked for by its own order.
        let read = || {
            let (copy, order) = ops.copy_with_order(order)?;
            let points = copy.internal_points_of_faces(&order, faces)?;
            let at: Vec<(usize, [f64; 3])> = faces.iter().zip(&points).filter_map(|(&face, p)| Some((face, (*p)?))).collect();
            let normals = copy.face_normals_at_points(&order, &at)?;
            Ok((points, normals))
        };
        let (points, normals) = crate::watch::under_stop(read).map_err(|e| ops_failure(WHAT, e))?;
        let mut normals = normals.into_iter();
        Ok(points.into_iter().map(|p| p.and_then(|p| Some((Vec3::from(p), Vec3::from(normals.next()??.value))))).collect())
    }

    /// Certify the two caps of a body built by [`crate::cylinder`]. Its wall stays uncertified.
    pub fn with_cylinder_certificate(mut self, producer: u64) -> Result<Self> {
        if producer == 0 {
            return Err(KernelError::Invalid("invalid cylinder producer".into()));
        }
        let Some(sources) = &self.face_sources else {
            return Err(KernelError::Failed("cylinder construction source".into()));
        };
        let mut sources = sources.as_ref().clone();
        let mut ends = [false; 2];
        for source in sources.iter_mut() {
            if let Some(FaceSource::ExtrudeCap { high, plane, .. }) = source {
                let end = ends.get_mut(usize::from(*high)).ok_or_else(|| KernelError::Failed("cylinder cap role".into()))?;
                if std::mem::replace(end, true) {
                    return Err(KernelError::Failed("duplicate cylinder cap role".into()));
                }
                *source = Some(FaceSource::CylinderCap { producer, high: *high, plane: *plane });
            }
        }
        if ends != [true; 2] {
            return Err(KernelError::Failed("cylinder cap role count".into()));
        }
        self.face_sources = Some(std::sync::Arc::new(sources));
        Ok(self)
    }

    pub fn with_box_certificate(mut self, producer: u64) -> Result<Self> {
        if producer == 0 {
            return Err(KernelError::Invalid("invalid box producer".into()));
        }
        if let Some(sources) = &self.face_sources {
            let mut sources = sources.as_ref().clone();
            for source in sources.iter_mut().flatten() {
                if let FaceSource::Box { producer: id, .. } = source {
                    *id = Some(producer);
                }
            }
            self.face_sources = Some(std::sync::Arc::new(sources));
        }
        Ok(self)
    }

    /// Cap signatures are in face order; unknown or ambiguous source curves stay uncertified.
    pub fn with_extrude_cap_certificates(mut self, producer: u64, sketch: u64, signatures: &[Option<CapSignature>]) -> Result<Self> {
        if producer == 0 || sketch == 0 {
            return Err(KernelError::Invalid("invalid cap producer".into()));
        }
        if let Some(sources) = &self.face_sources {
            if sources.len() != signatures.len() {
                return Err(KernelError::Invalid("cap certificate count mismatch".into()));
            }
            let mut sources = sources.as_ref().clone();
            for (source, signature) in sources.iter_mut().zip(signatures) {
                if let Some(FaceSource::ExtrudeCap { high, plane, .. }) = source {
                    let Some((outer, holes)) = signature else {
                        *source = None;
                        continue;
                    };
                    if outer.len() > 4096 || holes.len() > 4096 || holes.iter().any(|hole| hole.len() > 4096) {
                        return Err(KernelError::Invalid("oversized cap curve signature".into()));
                    }
                    let count = outer.len() + holes.iter().map(Vec::len).sum::<usize>();
                    if outer.is_empty()
                        || count > 4096
                        || holes.len() > 4096
                        || outer.iter().chain(holes.iter().flatten()).map(String::len).sum::<usize>() > 65_536
                        || outer.iter().chain(holes.iter().flatten()).any(|id| id.is_empty() || id.len() > 128)
                    {
                        return Err(KernelError::Invalid("invalid cap curve signature".into()));
                    }
                    let mut outer = outer.clone();
                    outer.sort();
                    outer.dedup();
                    let mut holes = holes.clone();
                    for hole in &mut holes {
                        if hole.is_empty() {
                            return Err(KernelError::Invalid("empty cap hole signature".into()));
                        }
                        hole.sort();
                        hole.dedup();
                    }
                    holes.sort();
                    if holes.windows(2).any(|pair| pair[0] == pair[1]) || holes.iter().flatten().any(|id| outer.binary_search(id).is_ok()) {
                        return Err(KernelError::Invalid("ambiguous cap hole signature".into()));
                    }
                    *source = Some(FaceSource::CertifiedExtrudeCap { producer, sketch, high: *high, outer, holes, plane: *plane });
                }
            }
            self.face_sources = Some(std::sync::Arc::new(sources));
        }
        Ok(self)
    }

    /// The lines this body's faces were split along, moved by the column-major matrix `m`.
    pub(crate) fn transformed_split_lines(&self, m: &[[f64; 4]; 4]) -> Option<std::sync::Arc<Vec<Vec<Vec3>>>> {
        let point = |p: &Vec3| {
            Vec3::new(
                m[0][0] * p.x + m[1][0] * p.y + m[2][0] * p.z + m[3][0],
                m[0][1] * p.x + m[1][1] * p.y + m[2][1] * p.z + m[3][1],
                m[0][2] * p.x + m[1][2] * p.y + m[2][2] * p.z + m[3][2],
            )
        };
        self.splits.as_ref().map(|lines| std::sync::Arc::new(lines.iter().map(|line| line.iter().map(point).collect()).collect()))
    }

    pub(crate) fn transformed_sources(&self, m: [[f64; 4]; 4]) -> Result<Option<FaceSources>> {
        let Some(sources) = &self.face_sources else { return Ok(None) };
        // Sources with no plane (an imported part's) do not move: every placement shares them.
        if !sources.iter().flatten().any(FaceSource::has_plane) {
            return Ok(Some(sources.clone()));
        }
        let vector = |p: Vec3| {
            Vec3::new(
                m[0][0] * p.x + m[1][0] * p.y + m[2][0] * p.z,
                m[0][1] * p.x + m[1][1] * p.y + m[2][1] * p.z,
                m[0][2] * p.x + m[1][2] * p.y + m[2][2] * p.z,
            )
        };
        let translation = Vec3::new(m[3][0], m[3][1], m[3][2]);
        let reflected = vector(Vec3::X).dot(vector(Vec3::Y).cross(vector(Vec3::Z))) < 0.;
        let mut sources = sources.as_ref().clone();
        for source in sources.iter_mut().flatten() {
            if let Some(plane) = source.plane_mut() {
                *plane = solidcore_record::Plane::new(
                    vector(plane.origin) + translation,
                    vector(plane.x),
                    vector(plane.y) * if reflected { -1. } else { 1. },
                )
                .ok_or_else(|| KernelError::Invalid("degenerate transformed face plane".into()))?;
            }
        }
        Ok(Some(std::sync::Arc::new(sources)))
    }

    /// Bind constructed edges to uniquely proven source curves without changing face names.
    pub fn with_extrude_certificates(mut self, producer: u64, sketch: u64, curves: &[Option<String>]) -> Result<Self> {
        if producer == 0 || sketch == 0 || curves.iter().flatten().any(|curve| curve.is_empty() || curve.len() > 128) {
            return Err(KernelError::Invalid("invalid constructed side certificate".into()));
        }
        if let Some(sources) = &self.face_sources {
            if sources.len() != curves.len() {
                return Err(KernelError::Invalid("side certificate count mismatch".into()));
            }
            let sources = sources
                .iter()
                .zip(curves)
                .map(|(source, curve)| match (source, curve) {
                    (Some(FaceSource::ExtrudeSide { plane, .. }), Some(curve)) => {
                        Some(FaceSource::CertifiedExtrudeSide { producer, sketch, curve: curve.clone(), plane: *plane })
                    }
                    (Some(FaceSource::ExtrudeSide { .. }), None) => None,
                    _ => source.clone(),
                })
                .collect();
            self.face_sources = Some(std::sync::Arc::new(sources));
        }
        Ok(self)
    }

    pub fn with_import_certificate(mut self, digest: &str, producer: u64) -> Result<Self> {
        if producer == 0 || digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)) {
            return Err(KernelError::Invalid("invalid immutable import certificate".into()));
        }
        if let Some(sources) = &self.face_sources {
            let mut sources = sources.as_ref().clone();
            for source in sources.iter_mut().flatten() {
                if let FaceSource::Imported { payload_sha256, producer: origin, .. } = source {
                    *payload_sha256 = Some(digest.into());
                    *origin = Some(producer);
                }
            }
            self.face_sources = Some(std::sync::Arc::new(sources));
        }
        Ok(self)
    }

    pub(crate) fn with_face_sources(mut self, sources: Option<std::sync::Arc<Vec<Option<FaceSource>>>>) -> Self {
        self.face_sources = sources;
        self
    }

    /// Is this a mesh body (no B-rep)?
    pub fn is_mesh(&self) -> bool {
        self.mesh.is_some()
    }

    /// [`Body::require_brep`]'s refusal of a mesh body, reading no record of a body another kernel
    /// holds: for operations that kernel makes.
    pub(crate) fn refuse_mesh(&self, what: &str) -> Result<()> {
        if self.is_mesh() { self.require_brep(what) } else { Ok(()) }
    }

    /// Error for operations that need a B-rep.
    #[track_caller]
    pub fn require_brep(&self, what: &str) -> Result<()> {
        if let Some(own) = self.own() {
            return own.require_brep(what);
        }
        if let RecordCell::Held(h) = &self.record {
            // Solidcore's operation on a body another kernel holds: a fallback, counted.
            let at = std::panic::Location::caller();
            crate::held_kernel::fell_back(&format!("a solidcore operation on a body of {} ({}:{})", h.body.backend(), at.file(), at.line()));
            let _ = h.record(at);
            if let Some(why) = h.failure() {
                return Err(KernelError::Failed(format!("{what}: {why}")));
            }
        }
        if self.is_mesh() {
            Err(KernelError::Invalid(format!("{what} needs a solid body; mesh bodies can only be moved, measured and exported")))
        } else {
            Ok(())
        }
    }

    /// Error for queries that need a B-rep and that a body another kernel holds answers itself
    /// (an edge's curve, say): as [`Body::require_brep`], but its record is not made to check
    /// that it can be. A held body whose record was made and failed is refused with why; one
    /// whose record was never made answers from its kernel. Run the query through
    /// [`Body::brep_query`], which also refuses with why when a part of the query its kernel did
    /// not answer read the record and the record could not be made (an empty one stands in,
    /// which would find nothing).
    pub(crate) fn require_brep_query(&self, what: &str) -> Result<()> {
        self.record_failed(what)?;
        if self.is_mesh() {
            Err(KernelError::Invalid(format!("{what} needs a solid body; mesh bodies can only be moved, measured and exported")))
        } else {
            Ok(())
        }
    }

    /// `query`'s answer, checked as [`Body::require_brep_query`] checks before it and again
    /// after it: a held body whose record a fallback read made and failed is refused with why,
    /// not answered from the empty record that stood in.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for a mesh body; [`KernelError::Failed`] for a held body whose
    /// record was made and failed; `query`'s own.
    pub fn brep_query<T>(&self, what: &str, query: impl FnOnce() -> Result<T>) -> Result<T> {
        self.require_brep_query(what)?;
        let answer = query()?;
        self.record_failed(what)?;
        Ok(answer)
    }

    /// Why a held body's record could not be made, when it was made and failed.
    pub(crate) fn record_failed(&self, what: &str) -> Result<()> {
        match &self.record {
            RecordCell::Held(h) => match h.failure() {
                Some(why) => Err(KernelError::Failed(format!("{what}: {why}"))),
                None => Ok(()),
            },
            RecordCell::Ready(_) | RecordCell::Moved(_) => Ok(()),
        }
    }

    /// Display colour from an imported file.
    pub fn color(&self) -> Option<[f32; 3]> {
        self.color
    }

    /// The physical material a STEP export states for the body, if it is to state one.
    pub fn material(&self) -> Option<&PhysicalMaterial> {
        self.material.as_deref()
    }

    /// The same body with the physical material a STEP export is to state for it (`None`: none).
    /// The document sets it on the copies it exports ([`PhysicalMaterial`]); a body's own
    /// material is the document's, not this.
    pub fn with_material(mut self, m: Option<PhysicalMaterial>) -> Body {
        self.material = m.map(std::sync::Arc::new);
        self
    }

    /// The same body with a display colour.
    pub fn with_color(mut self, c: Option<[f32; 3]>) -> Body {
        self.color = solidcraft_kernel_api::look::clean_color(c);
        self
    }

    /// The same body saying `note` of how it was imported.
    pub(crate) fn with_import_note(mut self, note: String) -> Body {
        self.import_note = Some(note.into());
        self
    }

    /// Lines faces were split along on purpose (Split Face), as polylines.
    pub fn split_lines(&self) -> Option<&std::sync::Arc<Vec<Vec<Vec3>>>> {
        self.splits.as_ref()
    }

    pub(crate) fn split_keep(&self) -> &[Vec<Vec3>] {
        self.splits.as_ref().map(|l| l.as_slice()).unwrap_or(&[])
    }

    /// The same body with the lines its faces were split along on purpose.
    /// This body shows `shared`'s mesh placed by `t` (it is that body's solid, placed by `t`).
    pub(crate) fn with_display_of(mut self, shared: std::sync::Arc<SharedDisplay>, t: [[f64; 4]; 4]) -> Body {
        if self.splits.is_none() && !self.is_mesh() {
            self.display_of = Some(std::sync::Arc::new((shared, t)));
        }
        self
    }

    /// The display this body shows placed by a matrix (by columns), when it is a placed copy of
    /// another body.
    pub fn display_share(&self) -> Option<(DisplayShare, [[f64; 4]; 4])> {
        self.display_of.as_deref().map(|(shared, t)| (DisplayShare(shared.clone()), *t))
    }

    /// The same body showing `share`'s display placed by `t` (see [`Body::display_share`]).
    pub fn with_display_share(self, share: &DisplayShare, t: [[f64; 4]; 4]) -> Body {
        self.with_display_of(share.0.clone(), t)
    }

    /// This body moved by `motion` (`matrix`), its record moved only when first read
    /// ([`RecordCell::Moved`]); `None` when it is not sure to move exactly that way (a mesh body,
    /// a rounded part by a rotation orthonormal only to the looser bound, geometry
    /// `placement::moved` does not move), for the caller to move it now. A body moved lazily
    /// already is moved by both motions at once, without moving its record in between. The body
    /// keeps what a rigid move keeps (face order, sources, colour, paint, the display it shares
    /// with its part's other copies); its history is the identity.
    pub(crate) fn moved_lazily(&self, motion: crate::placement::Rigid, matrix: [[f64; 4]; 4]) -> Option<Body> {
        if self.mesh.is_some() {
            return None;
        }
        if let Some(moved) = self.held_moved(matrix) {
            return Some(moved);
        }
        let movable = *self.placing.movable.get_or_init(|| {
            let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
            let source = self.record.lazy().map_or_else(|| self.record.arc().clone(), |m| m.source().clone());
            let moves = crate::placement::Rigid::of_matrix(&identity).and_then(|id| crate::placement::moved_record(&source, &id)).is_some();
            let blended = source
                .faces
                .iter()
                .any(|f| matches!(f.surface, solidcore_record::brep::Surface::Blend { .. } | solidcore_record::brep::Surface::Sweep { .. }));
            match (moves, blended) {
                (false, _) => Movable::No,
                (true, true) => Movable::Exactly,
                (true, false) => Movable::Any,
            }
        });
        if !movable.by(&motion) {
            return None;
        }
        // Moved lazily already and not moved yet: both motions from the part's record.
        // A placed copy of a part another body shows (an assembly's instance) still shows it,
        // placed by both: it is meshed and planned from the part's, not on its own.
        let display_of = match self.display_of.as_deref() {
            Some((shared, t)) => Some(std::sync::Arc::new((shared.clone(), solidcore_ops::affine::then(t, &matrix).ok()?))),
            None => None,
        };
        let (source, source_bounds, source_smlib, matrix) = match self.record.lazy().filter(|_| self.record.pending()) {
            Some(inner) => (
                inner.source().clone(),
                inner.source_bounds().clone(),
                inner.source_smlib().clone(),
                solidcore_ops::affine::then(&inner.matrix, &matrix).ok()?,
            ),
            None => (self.record.arc().clone(), self.bounds.clone(), std::sync::Arc::downgrade(&self.smlib), matrix),
        };
        let motion = crate::placement::Rigid::of_matrix(&matrix).filter(|m| movable.by(m))?;
        // Past the ceiling the copy is moved now, so `validate_built` refuses it. A lazy record
        // would store the vertex before that check. `source` is the unmoved record.
        if !(motion.is_short() && self.placing.near_origin(&source)) && !crate::placement::within_coordinate_ceiling(&source, &motion) {
            return None;
        }
        Some(Body {
            record: RecordCell::Moved(std::sync::Arc::new(LazyMove::new(source, source_bounds, source_smlib, motion, matrix))),
            placing: self.placing.clone(),
            smlib: std::sync::Arc::default(),
            ops: std::sync::Arc::default(),
            outline: std::sync::Arc::default(),
            // A rigid motion keeps the size, the volume and the face areas; the centroid and
            // exact bounds move.
            size: self.size,
            volume: self.volume.clone(),
            mass: std::sync::Arc::default(),
            bounds: std::sync::Arc::new(std::sync::Mutex::new(None)),
            ray_kept: std::sync::Arc::default(),
            ray_faces: std::sync::Arc::default(),
            faces_measured: std::sync::Arc::new(self.faces_measured.moved()),
            mesh: None,
            color: self.color,
            import_note: self.import_note.clone(),
            paint: self.paint.clone(),
            material: self.material.clone(),
            splits: None,
            face_sources: None,
            regularization_protected: self.regularization_protected,
            rounds_extended: None,
            // A move keeps every face and edge where it was: one history for every placement.
            history: Some(self.kept_identity()),
            display_of,
            meshes: None,
            unchecked: None,
            rounds: None,
            known: std::sync::Arc::default(),
        })
    }

    /// A body another kernel holds, moved by the rigid motion `matrix` in that kernel
    /// ([`solidcraft_kernel_api::HeldBody::moved`]), no record read. `None` when no other kernel
    /// holds it, or its kernel does not move it exactly, or fails (logged): the record moves then.
    /// The body keeps what a rigid move keeps, as [`Body::moved_lazily`] says.
    fn held_moved(&self, matrix: [[f64; 4]; 4]) -> Option<Body> {
        let held = self.held_body()?;
        let moved = match crate::guard("held body move", || held.moved(matrix).transpose().map_err(KernelError::from)) {
            Ok(Some(m)) => m,
            Ok(None) => return None,
            Err(e) => {
                log::warn!("a held body did not move in its kernel ({e}); its record moves");
                return None;
            }
        };
        let display_of = match self.display_of.as_deref() {
            Some((shared, t)) => Some(std::sync::Arc::new((shared.clone(), solidcore_ops::affine::then(t, &matrix).ok()?))),
            None => None,
        };
        Some(Body {
            record: RecordCell::Held(std::sync::Arc::new(crate::held::HeldCell::new(moved))),
            placing: self.placing.clone(),
            smlib: std::sync::Arc::default(),
            ops: std::sync::Arc::default(),
            outline: std::sync::Arc::default(),
            size: self.size,
            volume: self.volume.clone(),
            mass: std::sync::Arc::default(),
            // The kernel's box of the moved body, asked when wanted ([`Body::held_bounds`]).
            bounds: std::sync::Arc::new(std::sync::Mutex::new(None)),
            ray_kept: std::sync::Arc::default(),
            ray_faces: std::sync::Arc::default(),
            faces_measured: std::sync::Arc::new(self.faces_measured.moved()),
            mesh: None,
            color: self.color,
            import_note: self.import_note.clone(),
            paint: self.paint.clone(),
            material: self.material.clone(),
            splits: None,
            face_sources: None,
            regularization_protected: self.regularization_protected,
            rounds_extended: None,
            history: Some(self.kept_identity()),
            display_of,
            meshes: None,
            unchecked: None,
            rounds: None,
            known: std::sync::Arc::default(),
        })
    }

    /// Identity of the solid: clones of a body (and bodies a feature passed through unchanged)
    /// share it.
    pub fn solid_id(&self) -> usize {
        self.record.key()
    }

    /// Hashable keys implied by [`Body::same_shape`], without materializing a lazy move: any two
    /// bodies for which `a.same_shape(b)` is true share at least one key (`ready` or `moved`).
    pub fn shape_keys(&self) -> (Option<usize>, Option<u64>) {
        self.record.shape_keys()
    }

    /// Clone this body with a ready record sharing its materialized `Arc<Brep>` (tests).
    #[doc(hidden)]
    pub fn into_ready_for_tests(&self) -> Body {
        let mut out = self.clone();
        out.record = RecordCell::Ready(self.record.arc().clone());
        out
    }

    pub fn with_split_lines(mut self, s: Option<std::sync::Arc<Vec<Vec<Vec3>>>>) -> Body {
        self.splits = s.filter(|l| !l.is_empty());
        // Split lines are drawn: the shared mesh does not have them.
        if self.splits.is_some() {
            self.display_of = None;
        }
        self.regularization_protected |= self.splits.is_some();
        self
    }

    /// Opacity and face colours for export, if any.
    pub fn paint(&self) -> Option<&Paint> {
        self.paint.as_deref()
    }

    /// The same body with opacity, face colours, colour names and layer for export (`None`, or
    /// opaque with no face colours, no name and no layer, clears them).
    pub fn with_paint(mut self, p: Option<Paint>) -> Body {
        self.paint = p.and_then(Paint::cleaned).map(std::sync::Arc::new);
        self.regularization_protected |= self.paint().is_some_and(|paint| !paint.faces.is_empty());
        self
    }

    /// Characteristic size (bounding box diagonal of its vertices) for tolerances, measured
    /// when the body was made; mesh bodies measure their triangles.
    pub fn size(&self) -> f64 {
        if self.size > 0.0 {
            return self.size;
        }
        let mut b = Aabb3::EMPTY;
        if let Some(m) = &self.mesh {
            for p in &m.positions {
                b.add(*p);
            }
        }
        for v in &self.record.vertices {
            b.add(v3(v.point));
        }
        let d = b.diagonal();
        if d.is_finite() && d > 0.0 { d } else { 1.0 }
    }

    /// A box around the body worked out without meshing it: its vertices and the control points
    /// of the piece of curve each edge spans (a spline lies in the hull of its controls; neither
    /// a face's surface nor the rest of an edge's curve counts, as an imported face or edge is
    /// often trimmed from a far larger one). A face curving out beyond all of
    /// its edges (a dome on a circle) can reach past it, so it frames a view while the body is
    /// still being meshed; [`Body::exact_bounds`] is the exact one. A mesh body's box is its
    /// triangles'; a body another kernel holds gives that kernel's tight box when it has one.
    pub fn outline_bounds(&self) -> Aabb3 {
        if let Some(held) = self.held_bounds() {
            return held;
        }
        let mut b = Aabb3::EMPTY;
        if let Some(m) = &self.mesh {
            for p in &m.positions {
                b.add(*p);
            }
            return b;
        }
        // Placed lazily and not moved yet: the part's box with its corners moved, a little
        // larger than the moved body's for a turned part. Read from the moved record, every
        // placement of a large assembly was moved to frame the view while it opened.
        // (A box that does not move to finite numbers is read from the moved record instead.)
        if let Some(lazy) = self.record.lazy().filter(|_| self.record.pending()) {
            let part = record_outline(lazy.source());
            if part.is_empty() {
                return part;
            }
            if let Ok((lo, hi)) =
                solidcore_ops::affine::transformed_box(&lazy.matrix, [part.min.x, part.min.y, part.min.z], [part.max.x, part.max.y, part.max.z])
            {
                return Aabb3 { min: v3(lo), max: v3(hi) };
            }
        }
        record_outline(&self.record)
    }

    /// Two boxes, one of which holds every point [`Body::edges`] and [`Body::edge_polylines`]
    /// give, up to the rounding of evaluating them, read from the record's curves without
    /// sampling them or moving the record (#28212; `record_edge_bounds` says why a record's box
    /// holds them). The same box twice, but for a body placed lazily and not moved yet: its edges
    /// are then its part's moved by the placement (a circle's frame made orthonormal again, which
    /// the part's box allows for), in the part's box moved by it, or the part's own, in the
    /// part's box, should the move fail; the record is not moved for either. `None` where no box
    /// is proved: a mesh body, a body another kernel holds, and the curves `record_edge_bounds`
    /// refuses. A body with no edge has empty boxes.
    pub fn edge_point_bounds(&self) -> Option<[Aabb3; 2]> {
        if self.mesh.is_some() {
            return None;
        }
        match &self.record {
            RecordCell::Held(_) => None,
            RecordCell::Moved(lazy) if lazy.made.get().is_none() => {
                let part = record_edge_bounds(lazy.source())?;
                if part.is_empty() {
                    return Some([part, part]);
                }
                let (lo, hi) =
                    solidcore_ops::affine::transformed_box(&lazy.matrix, [part.min.x, part.min.y, part.min.z], [part.max.x, part.max.y, part.max.z])
                        .ok()?;
                Some([Aabb3 { min: v3(lo), max: v3(hi) }, part])
            }
            RecordCell::Ready(_) | RecordCell::Moved(_) => record_edge_bounds(self.record()).map(|b| [b, b]),
        }
    }

    /// The box of a body another kernel holds: the one kept for it, else the one its kernel gives
    /// ([`solidcraft_kernel_api::HeldBody::bounds`]), kept. `None` when no other kernel holds it
    /// or its kernel gives no box. Its kernel is asked with the cell unlocked: a kernel may keep
    /// the box in this very cell as it measures it (the loopback's body shares it).
    fn held_bounds(&self) -> Option<Aabb3> {
        let held = self.held_body()?;
        if let Some(kept) = self.bounds.lock().ok().and_then(|g| *g) {
            return Some(kept);
        }
        let given = crate::guard("held body bounds", || Ok(held.bounds())).ok().flatten()?;
        let b = Aabb3 { min: v3(given[0]), max: v3(given[1]) };
        if !(b.min.is_finite() && b.max.is_finite()) || b.is_empty() {
            return None;
        }
        Some(*self.bounds.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert(b))
    }

    /// Whether [`Body::exact_bounds`] is already cached for this body (directly or via an
    /// axis-aligned lazy move of a template whose bounds are already cached).
    pub(crate) fn has_cached_bounds(&self) -> bool {
        self.is_mesh()
            || self.bounds.lock().ok().is_some_and(|g| g.is_some())
            || self.record.lazy().is_some_and(|l| l.motion().is_axis_aligned() && l.source_bounds().lock().ok().is_some_and(|g| g.is_some()))
    }

    /// Identity of the bounds cell that would be measured if [`Body::conservative_bounds`] ran
    /// now, or `None` when bounds are already available without calling SMLib.
    pub fn cold_bounds_key(&self) -> Option<usize> {
        if self.is_mesh() || self.bounds.lock().ok().is_some_and(|g| g.is_some()) {
            return None;
        }
        if let Some(lazy) = self.record.lazy() {
            if lazy.source_bounds().lock().ok().is_some_and(|g| g.is_some()) {
                return None;
            }
            return Some(std::sync::Arc::as_ptr(lazy.source_bounds()) as usize);
        }
        Some(std::sync::Arc::as_ptr(&self.bounds) as usize)
    }

    /// The part a lazily moved body not moved yet is a copy of, where it was made: the same faces,
    /// edges and vertices in the same order, for what a rigid motion leaves as it is (#26513).
    /// `None` for any other body.
    pub(crate) fn before_its_move(&self) -> Option<Body> {
        let lazy = self.record.lazy().filter(|_| self.record.pending())?;
        Some(Body::bare(lazy.source().as_ref().clone(), None).with_unchecked_faces(self.unchecked_faces()))
    }

    /// The SMLib form a measure of this body reads. For a lazily moved copy whose record is not
    /// made yet, one made for the caller alone from the record moved to be looked at
    /// ([`RecordCell::moved_to_look_at`]): writing the copy's own record proves the bound of
    /// every offset face again on the moved numbers, and reading it proves them once more, most
    /// of the time of a first measure of a hollowed part, and a measure reads no bound (#26513).
    /// So its blend faces are taken as stated. It is read as the copy's own record is and holds
    /// the same numbers, so a part measures the same right after its move and in a design opened
    /// again, to the last digit. Any other body, a copy that keeps a form or its refusal, and a
    /// record that is not read that way (logged): [`Body::smlib`]. A stop is passed on.
    pub(crate) fn measured_form(&self) -> Result<std::sync::Arc<solidcraft_smlib::Brep>> {
        if self.own().is_none()
            && self.smlib.get().is_none()
            && self.smlib.refusal().is_none()
            && let Some(record) = self.record.moved_to_look_at()
        {
            let as_stated = crate::rigor::blend_face_indices(&record);
            match solidcraft_smlib::Brep::from_record_unchecked(&record, true, &as_stated).map_err(|e| crate::smlib_error("SMLib measure", e)) {
                Ok(form) => return Ok(std::sync::Arc::new(form)),
                // Stopped, the measure is over: the copy's own record would only take longer.
                Err(e @ KernelError::Stopped(_)) => return Err(e),
                Err(e) => log::warn!("a placed copy is measured from its own record ({e})"),
            }
        }
        self.smlib()
    }

    /// Measure (once) and return the exact tight bounds of `lazy.source()`, reusing the source
    /// body's cached SMLib form if still alive and caching the result in `lazy.source_bounds` so
    /// every rigidly placed copy of the same template shares one measurement.
    fn lazy_source_bounds(&self, lazy: &LazyMove) -> Result<Aabb3> {
        let mut src_slot = lazy.source_bounds().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(b) = *src_slot {
            return Ok(b);
        }
        let (lo, hi) = if let Some(brep) = lazy.source_smlib().upgrade().and_then(|cell| cell.get()) {
            brep.bounds().map_err(|e| crate::smlib_error("SMLib bounds", e))?
        } else {
            let fast = self.unchecked_faces();
            let brep = solidcraft_smlib::stop::unstoppable(|| solidcraft_smlib::Brep::from_record_unchecked(lazy.source().as_ref(), true, &fast))
                .map_err(|e| crate::smlib_error("SMLib bounds", e))?;
            brep.bounds().map_err(|e| crate::smlib_error("SMLib bounds", e))?
        };
        let b = Aabb3 { min: v3(lo), max: v3(hi) };
        *src_slot = Some(b);
        Ok(b)
    }

    /// Bounds guaranteed to contain every point of `self`, paired with whether they are exact
    /// (`true`: [`Body::exact_bounds`]; `false`: the template's exact tight box rigidly rotated
    /// into place, a conservative enclosing box that avoids re-measuring SMLib bounds per copy).
    pub fn conservative_bounds(&self) -> Result<(Aabb3, bool)> {
        if let Some(held) = self.held_bounds() {
            return Ok((held, true));
        }
        if self.is_mesh() {
            return Ok((self.outline_bounds(), true));
        }
        if let Some(b) = self.bounds.lock().ok().and_then(|g| *g) {
            return Ok((b, true));
        }
        if let Some(lazy) = self.record.lazy() {
            let src_bb = self.lazy_source_bounds(lazy)?;
            if let Some(moved_bb) = lazy.motion().transform_aabb(src_bb) {
                if lazy.motion().is_axis_aligned() {
                    *self.bounds.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(moved_bb);
                    return Ok((moved_bb, true));
                }
                return Ok((moved_bb, false));
            }
        }
        Ok((self.exact_bounds()?, true))
    }

    /// Whether [`Body::exact_bounds`] has a populated tight bounding box cache entry.
    #[doc(hidden)]
    pub fn has_cached_exact_bounds(&self) -> bool {
        self.bounds.lock().ok().is_some_and(|g| g.is_some())
    }

    /// Whether [`crate::measure_mass`] has a populated SMLib mass-properties cache entry.
    #[doc(hidden)]
    pub fn has_cached_mass(&self) -> bool {
        self.mass.lock().ok().is_some_and(|g| g.values.is_some())
    }

    /// Cached SMLib mass properties `(volume, area, centroid)` if already measured on this record.
    pub(crate) fn cached_mass(&self) -> Option<(f64, f64, Vec3)> {
        self.mass.lock().ok().and_then(|g| g.values)
    }

    /// Cached tight bounding box ([`Body::exact_bounds`]) if already measured on this record.
    pub(crate) fn cached_bounds(&self) -> Option<Aabb3> {
        self.bounds.lock().ok().and_then(|g| *g)
    }

    /// Whether this body's cached SMLib mass properties are authoritative for [`crate::measure_mass`].
    pub(crate) fn caches_smlib_mass(&self) -> bool {
        !self.is_mesh() && (self.own().is_some() || self.held_body().is_none())
    }

    /// Pre-populate this body's cached mass properties and/or exact bounds from a trusted local
    /// cache entry. Only populates empty slots and ignores non-applicable bodies (mesh or external
    /// held kernels that measure themselves).
    pub(crate) fn seed_cached_measure(&self, mass: Option<(f64, f64, Vec3)>, bounds: Option<Aabb3>) {
        if self.is_mesh() {
            return;
        }
        if let Some(b) = bounds
            && b.min.is_finite()
            && b.max.is_finite()
            && !b.is_empty()
        {
            let mut slot = self.bounds.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            slot.get_or_insert(b);
        }
        if let Some((volume, area, centroid)) = mass
            && self.caches_smlib_mass()
            && volume.is_finite()
            && area.is_finite()
            && area >= 0.0
            && centroid.is_finite()
        {
            let mut slot = self.mass.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            slot.values.get_or_insert((volume, area, centroid));
            if let Some(cell) = &self.volume
                && let Ok(mut vslot) = cell.lock()
                && !matches!(*vslot, Some((0, _)))
            {
                *vslot = Some((0, volume));
            }
        }
    }

    /// Cached SMLib mass properties and tight bounds as exact IEEE-754 bit patterns, for local
    /// persistent caches (`[volume, area, cx, cy, cz]` and `[min_x, min_y, min_z, max_x, max_y, max_z]`).
    #[doc(hidden)]
    pub fn cached_measure_bits(&self) -> (Option<[u64; 5]>, Option<[u64; 6]>) {
        if self.is_mesh() {
            return (None, None);
        }
        let mass = self
            .caches_smlib_mass()
            .then(|| self.cached_mass())
            .flatten()
            .map(|(v, a, c)| [v.to_bits(), a.to_bits(), c.x.to_bits(), c.y.to_bits(), c.z.to_bits()]);
        let bounds = self
            .cached_bounds()
            .map(|b| [b.min.x.to_bits(), b.min.y.to_bits(), b.min.z.to_bits(), b.max.x.to_bits(), b.max.y.to_bits(), b.max.z.to_bits()]);
        (mass, bounds)
    }

    /// Validate and seed cached mass properties and tight bounds from exact IEEE-754 bit patterns.
    /// Returns `false` if any supplied bit pattern is non-finite, has negative area, or forms an
    /// inverted bounding box.
    #[doc(hidden)]
    pub fn seed_cached_measure_bits(&self, mass_bits: Option<[u64; 5]>, bounds_bits: Option<[u64; 6]>) -> bool {
        let mass = match mass_bits {
            Some([v, a, cx, cy, cz]) => {
                let (volume, area, centroid) =
                    (f64::from_bits(v), f64::from_bits(a), Vec3::new(f64::from_bits(cx), f64::from_bits(cy), f64::from_bits(cz)));
                if !(volume.is_finite() && area.is_finite() && area >= 0.0 && centroid.is_finite()) {
                    return false;
                }
                Some((volume, area, centroid))
            }
            None => None,
        };
        let bounds = match bounds_bits {
            Some([lx, ly, lz, hx, hy, hz]) => {
                let (min, max) = (
                    Vec3::new(f64::from_bits(lx), f64::from_bits(ly), f64::from_bits(lz)),
                    Vec3::new(f64::from_bits(hx), f64::from_bits(hy), f64::from_bits(hz)),
                );
                if !(min.is_finite() && max.is_finite() && min.x <= max.x && min.y <= max.y && min.z <= max.z) {
                    return false;
                }
                Some(Aabb3 { min, max })
            }
            None => None,
        };
        self.seed_cached_measure(mass, bounds);
        true
    }

    /// The exact box of the body's faces, edges and vertices (SMLib's tight box); a mesh body's
    /// is its triangles'. Measured once per record: a boolean asks for the box of every body it
    /// meets, and the same bodies come back feature after feature. A failure is not kept.
    pub fn exact_bounds(&self) -> Result<Aabb3> {
        self.exact_bounds_on(None)
    }

    /// [`Body::exact_bounds`], read where they are not kept yet from `form`, the form
    /// [`Body::measured_form`] gave the caller, so one measure makes it once.
    pub(crate) fn exact_bounds_on(&self, form: Option<&solidcraft_smlib::Brep>) -> Result<Aabb3> {
        let _span = solidcraft_profile::span("kernel", "exact_bounds");
        // Another kernel's box, when it gives one: a tight box, as this is.
        if let Some(held) = self.held_bounds() {
            return Ok(held);
        }
        // Held while measuring, so callers on other threads wait for this measurement.
        let mut slot = self.bounds.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(b) = *slot {
            return Ok(b);
        }
        let b = if self.is_mesh() {
            self.outline_bounds()
        } else if let Some(lazy) = self.record.lazy()
            && lazy.motion().is_axis_aligned()
        {
            let src_bb = self.lazy_source_bounds(lazy)?;
            match lazy.motion().transform_aabb(src_bb) {
                Some(moved_bb) => moved_bb,
                None => {
                    let (lo, hi) = self.smlib()?.bounds().map_err(|e| crate::smlib_error("SMLib bounds", e))?;
                    Aabb3 { min: v3(lo), max: v3(hi) }
                }
            }
        } else {
            let made = if form.is_none() { Some(self.measured_form()?) } else { None };
            let Some(form) = form.or(made.as_deref()) else {
                return Err(KernelError::Internal("a body's box has no form to read".into()));
            };
            let (lo, hi) = form.bounds().map_err(|e| crate::smlib_error("SMLib bounds", e))?;
            Aabb3 { min: v3(lo), max: v3(hi) }
        };
        *slot = Some(b);
        Ok(b)
    }

    /// The body's volume: measured with exact mass properties via SMLib for B-rep bodies,
    /// or from mesh triangles for mesh bodies.
    pub fn volume_at(&self, _tol: f64) -> Option<f64> {
        self.measured_volume().ok()
    }

    /// The body's volume as [`crate::measure_mass`] measures it, measured once and kept with the
    /// record ([`Body::volume`]): its clones, and every later caller, read it back. The validity
    /// check and Convert Mesh's volume check each integrated the same body's mass properties
    /// again, most of a conversion's time (#18458).
    pub(crate) fn measured_volume(&self) -> Result<f64> {
        if let Some(cell) = &self.volume
            && let Ok(cached) = cell.lock()
            && let Some((0, volume)) = *cached
        {
            return Ok(volume);
        }
        let volume = crate::measure_mass(self)?.volume;
        if let Some(cell) = &self.volume
            && let Ok(mut slot) = cell.lock()
        {
            *slot = Some((0, volume));
        }
        Ok(volume)
    }

    /// The body's volume to about [`ROUGH`] of it, for a check that needs no more: the one
    /// measured already, else integrated that coarsely, once per record. `None` for a mesh, or
    /// where the kernel cannot measure it.
    pub(crate) fn rough_volume(&self) -> Option<f64> {
        let cell = self.volume.as_ref()?;
        if let Some((_, volume)) = *cell.lock().ok()? {
            return Some(volume);
        }
        let volume = self.smlib().ok()?.volume(ROUGH).ok()?;
        // (measured in full meanwhile, that one stays)
        cell.lock().ok()?.get_or_insert((ROUGH.to_bits(), volume));
        Some(volume)
    }

    /// The volume a check of this body compares: a faceted solid's exactly
    /// ([`solidcore_ops::faceted_volume`]: every face flat, every edge straight, closed shells),
    /// else [`Body::measured_volume`]. The validity check and Convert Mesh's volume check, which
    /// a faceted solid passes or fails by its volume's sign and size, integrated its mass
    /// properties for it: about 2 s for a mesh of 4,000 triangles (#18458). A body another
    /// kernel holds is measured by its kernel ([`Body::measured_volume`]), with no record made.
    pub(crate) fn validated_volume(&self) -> Result<f64> {
        if let Some(own) = self.own() {
            return own.validated_volume();
        }
        if self.mesh.is_none()
            && self.held_body().is_none()
            && let Ok(Some(volume)) = solidcore_ops::faceted_volume(self.record())
        {
            return Ok(volume);
        }
        self.measured_volume()
    }

    /// Heap footprint, for the evaluation cache's byte budget. A kept body costs two things.
    /// What is kept by face and by edge use outside the record (names, history, per-face caches)
    /// is counted from the topology: 2048 bytes a face and 512 + 96 an edge use. The geometry is
    /// counted by what the record holds ([`Brep::heap_bytes`]: its lists, knots, points and
    /// pcurves), so a body with large spline faces (a modelled thread) costs what its splines
    /// hold, and the cache's budget binds near where its memory does (#19629). A lazily moved
    /// copy is counted by its source record, which it will match once made, and is not made for
    /// this. A body another kernel holds is counted by the topology its kernel gives
    /// ([`Body::topology`]) and the bytes its kernel keeps for its geometry
    /// ([`solidcraft_kernel_api::HeldBody::geometry_bytes`]), with no record made for it.
    pub fn retained_bytes(&self) -> usize {
        use crate::topology::BodyTopology;
        if let Some(m) = &self.mesh {
            return m
                .positions
                .len()
                .saturating_mul(24)
                .saturating_add(m.triangles.len().saturating_mul(12))
                .saturating_add(m.corner_normals.len().saturating_mul(72));
        }
        let topology = self.topology();
        let by_topology = topology.face_count().saturating_mul(2048).saturating_add(topology.loop_places().saturating_mul(512 + 96));
        match topology {
            BodyTopology::Record(record) => by_topology.saturating_add(record.heap_bytes()).saturating_add(std::mem::size_of::<Brep>()),
            BodyTopology::Held(_) => by_topology.saturating_add(self.held_body().and_then(|h| h.geometry_bytes()).unwrap_or(0)),
        }
    }

    /// The body's triangles, `t` from its exact surfaces: SolidCraft's one mesher (the planner,
    /// [`crate::tess`]), evaluated on the CPU, with its edges flagged for display (seams, tangent
    /// joins, protected creases). Triangles carry their face index and the edges their polylines,
    /// in the record's order; neighbouring faces share every boundary node, so the mesh is
    /// watertight wherever the B-rep is. A mesh body gives its own triangles. A face the planner
    /// cannot mesh is left out (logged with why; [`Body::unmeshed_faces`] counts it) and the rest
    /// meshed; a body none of whose faces mesh is an error that names the first and why.
    pub fn mesh(&self, t: &MeshTolerance) -> Result<Mesh> {
        crate::profile::timed(crate::profile::Kind::Tessellate, "mesh", || self.mesh_untimed(t))
    }

    fn mesh_untimed(&self, t: &MeshTolerance) -> Result<Mesh> {
        if let Some(m) = &self.mesh {
            return Ok(m.to_mesh());
        }
        if let Some(made) = self.held_mesh(t) {
            return made;
        }
        // A placed copy shows its original's mesh, moved: the part is meshed once for every copy.
        if let Some((shared, m)) = self.display_of.as_deref() {
            let made = remembered(&shared.meshes, t, || shared.original_mesh(t))?;
            if let Some(placed) = placed_mesh(&made, m) {
                return Ok(placed);
            }
        }
        match self.memo().filter(|memo| memo.meshes) {
            Some(memo) => {
                let kept: std::sync::Arc<Mesh> = remembered(&memo.made, t, || self.mesh_of_made(&*self.made_plan(t)?))?;
                Ok(Mesh::clone(&kept))
            }
            // The meshes made lately are kept by record (`mesh_cache`): a feature asks for its
            // body's mesh at one tolerance several times, and the next feature for its result's.
            None if self.display_of.is_none() => crate::mesh_cache::mesh(self, t, || self.mesh_of_made(&*self.made_plan(t)?)),
            None => self.mesh_of_made(&*self.made_plan(t)?),
        }
    }

    /// The memo of this record's meshes or plans, when this body keeps one for its record.
    pub(crate) fn memo(&self) -> Option<&MeshMemo> {
        // A held body's meshes are its kernel's, kept by no memo of a record.
        if self.held_body().is_some() {
            return None;
        }
        self.meshes.as_deref().filter(|m| std::sync::Arc::ptr_eq(&m.record, self.record.arc()))
    }

    /// The plan [`Body::mesh`] evaluates: every face's triangulation in its own parameters, each
    /// edge sampled once so faces meet exactly. For an evaluator of its own (the GPU viewport);
    /// [`Body::mesh_of`] gives its mesh without planning again.
    pub fn mesh_plan(&self, t: &MeshTolerance) -> Result<solidcraft_kernel_api::TessPlan> {
        self.mesh_plan_shared(t).map(std::sync::Arc::unwrap_or_clone)
    }

    /// [`Body::mesh_plan`], shared: a body keeping its display plan ([`Body::keeping_plans`])
    /// gives the plan it made at [`display_tolerance`] before, the same allocation, rather than
    /// planning again. A plan at any other tolerance is made each time, as before.
    pub fn mesh_plan_shared(&self, t: &MeshTolerance) -> Result<std::sync::Arc<solidcraft_kernel_api::TessPlan>> {
        self.plan_is_solidcores()?;
        self.made_plan(t).map(MadePlan::into_data)
    }

    /// Refuses the display plan of a body another kernel holds, or of a placed copy that shows
    /// one: it is drawn from its triangles ([`Body::mesh`]).
    fn plan_is_solidcores(&self) -> Result<()> {
        let shown = self.display_of.as_deref().and_then(|(shared, _)| shared.original.held_body());
        match self.held_body().or(shown) {
            Some(h) => Err(KernelError::Failed(format!("no display plan of a body {} holds: it is drawn from its mesh", h.backend()))),
            None => Ok(()),
        }
    }

    /// [`Body::mesh_plan_shared`] and its mesh ([`Body::mesh_of`]), the plan copied into plain
    /// data once: for a plan made to be drawn at once (a finer refinement).
    pub fn mesh_plan_and_mesh(&self, t: &MeshTolerance) -> Result<(std::sync::Arc<solidcraft_kernel_api::TessPlan>, Mesh)> {
        self.plan_is_solidcores()?;
        let made = self.made_plan(t)?;
        let mesh = self.mesh_of_made(&made)?;
        Ok((MadePlan::into_data(made), mesh))
    }

    /// [`Body::mesh_plan_and_mesh`] of a plan made to `finer` within a box, in the body's own
    /// place, and to `t` elsewhere: one closed mesh ([`solidcore_tess::plan_finer_in`]). Made for
    /// a view close up on a part of the body, and never kept.
    pub fn mesh_plan_and_mesh_finer_in(
        &self,
        t: &MeshTolerance,
        finer: &MeshTolerance,
        within: &Aabb3,
    ) -> Result<(std::sync::Arc<solidcraft_kernel_api::TessPlan>, Mesh)> {
        self.has_a_plan()?;
        let made = crate::profile::timed(crate::profile::Kind::Tessellate, "mesh_plan", || {
            planned(|| solidcore_tess::plan_finer_in(&self.record, t, self.size(), finer, within))
        });
        let made = std::sync::Arc::new(MadePlan::new(made?));
        let mesh = self.mesh_of_made(&made)?;
        Ok((MadePlan::into_data(made), mesh))
    }

    /// The plan [`Body::mesh_plan_shared`] hands out, in solidcore-tess's form: the one kept
    /// ([`Body::keeping_plans`]) or a new one.
    fn made_plan(&self, t: &MeshTolerance) -> Result<std::sync::Arc<MadePlan>> {
        let plan = || crate::profile::timed(crate::profile::Kind::Tessellate, "mesh_plan", || self.mesh_plan_untimed(t)).map(MadePlan::new);
        match self.memo().and_then(|memo| memo.plans.as_ref()) {
            // Only the display plan: other qualities' plans and the coarse check's are made for
            // their moment and not kept for the part's whole life.
            Some(plans) if !self.is_mesh() && self.display_of.is_none() && t.key() == display_tolerance(self.size()).key() => {
                remembered(plans, t, plan)
            }
            _ => plan().map(std::sync::Arc::new),
        }
    }

    /// Display-only paths embedded as actual triangle sides on certified native
    /// spline rectangles. Leaves the body's CAD record and topology unchanged.
    pub fn mesh_with_guides(&self, t: &MeshTolerance, guides: &[crate::DisplayGuide]) -> Result<crate::GuidedMesh> {
        if self.is_mesh() {
            return Err(KernelError::Invalid("a mesh body has no native charts for display guides".into()));
        }
        let mut result =
            guard("guided display mesh", || solidcore_tess::mesh_with_guides(&self.record, t, self.size(), guides).map_err(crate::tess_error))?;
        result.mesh = self.flagged(result.mesh)?;
        Ok(result)
    }

    /// Refuses a body no plan is made of.
    fn has_a_plan(&self) -> Result<()> {
        if self.is_mesh() {
            return Err(KernelError::Invalid("a mesh body has no surfaces to mesh".into()));
        }
        // A body another kernel holds comes here when that kernel gives no triangles: the plan
        // is made of its record, and refused with why when there is none.
        if self.held_body().is_some() {
            self.require_brep("the mesh of a body whose kernel gives no triangles")?;
        }
        Ok(())
    }

    fn mesh_plan_untimed(&self, t: &MeshTolerance) -> Result<solidcore_tess::TessPlan> {
        self.has_a_plan()?;
        // A placed copy is planned as its original, moved (as `Body::mesh` shows the original's
        // mesh): the part is planned once for every copy.
        if let Some((shared, m)) = self.display_of.as_deref()
            && crate::placement::Rigid::of_matrix(m).is_some()
        {
            return Ok(remembered(&shared.plans, t, || shared.original.mesh_plan_untimed(t).map(MadePlan::new))?.plan.transformed(m));
        }
        #[cfg(test)]
        PLANS_MADE.with(|n| n.set(n.get() + 1));
        let size = self.size();
        planned(|| solidcore_tess::plan(&self.record, t, size))
    }

    /// The display plan a GPU viewport evaluates at `t` ([`solidcraft_kernel_api::DisplayPlan`]): solidcore's
    /// plan ([`Body::mesh_plan_shared`], the same allocation), or the plan the kernel holding the
    /// body gives ([`solidcraft_kernel_api::HeldBody::display_plan`]) when its faces are numbered
    /// as its record's. `None` when there is none (a mesh body, a plan refused, a kernel that
    /// gives none): the viewport draws the body's mesh.
    pub fn display_plan(&self, t: &MeshTolerance) -> Option<std::sync::Arc<dyn solidcraft_kernel_api::DisplayPlan>> {
        if self.held_body().is_none() {
            return self.mesh_plan_shared(t).ok().map(|plan| plan as std::sync::Arc<dyn solidcraft_kernel_api::DisplayPlan>);
        }
        // A plan in the kernel's own face ids would light and pick the wrong faces: its mesh is
        // drawn instead, which the router numbers.
        if matches!(&self.record, RecordCell::Held(cell) if cell.numbering().is_some()) {
            return None;
        }
        match self.held_answer(|h| h.display_plan(t.chord, t.angle))? {
            Ok(plan) => Some(plan),
            Err(e) => {
                log::warn!("a held body gave no display plan: {e}");
                None
            }
        }
    }

    /// The mesh of `plan`, a plan [`Body::mesh_plan`] made of this body: what [`Body::mesh`]
    /// gives at the plan's tolerance.
    pub fn mesh_of(&self, plan: &solidcraft_kernel_api::TessPlan) -> Result<Mesh> {
        let kept = self.memo().and_then(|memo| memo.plans.as_ref()).and_then(|plans| {
            let plans = plans.lock().ok()?;
            plans.iter().find(|(_, made)| made.handed_out(plan)).map(|(_, made)| made.clone())
        });
        match kept {
            Some(made) => self.mesh_of_made(&made),
            None => self.flagged(solidcore_tess::TessPlan::evaluate_data(plan).0),
        }
    }

    /// [`Body::mesh`] at `t`, given the plan [`Body::mesh_plan_shared`] made of this body at `t`:
    /// the same mesh to the bit, without planning the body again. A body whose mesh is not its
    /// own plan's (a mesh body, one another kernel holds, a placed copy showing its original's, one
    /// keeping its meshes) is meshed as [`Body::mesh`] meshes it.
    pub fn mesh_with_plan(&self, t: &MeshTolerance, plan: &solidcraft_kernel_api::TessPlan) -> Result<Mesh> {
        if !self.mesh_flagged_for_itself() {
            return self.mesh(t);
        }
        crate::profile::timed(crate::profile::Kind::Tessellate, "mesh", || crate::mesh_cache::mesh(self, t, || self.mesh_of(plan)))
    }

    /// [`Body::mesh`]'s triangles at `t`, for a caller that reads only the triangles and the face
    /// of each ([`Body::mesh_face_centres`]): the same triangles to the bit, without the display
    /// edges' flags ([`Body::flag_mesh_edges`]), which only drawing reads. Those flags measured each
    /// edge's faces along it, as much as planning the faces on a threaded body: a naming pass
    /// asking for its faces' centres paid for them on a mesh nothing draws. A mesh already kept
    /// is read as it is. Only for a body meshed from its own plan
    /// ([`Body::mesh_flagged_for_itself`]).
    fn triangles(&self, t: &MeshTolerance) -> Result<Mesh> {
        crate::profile::timed(crate::profile::Kind::Tessellate, "mesh", || {
            crate::mesh_cache::triangles(self, t, || Ok(self.made_plan(t)?.plan.evaluate().0))
        })
    }

    /// The mesh of a plan this body made.
    fn mesh_of_made(&self, made: &MadePlan) -> Result<Mesh> {
        self.flagged(made.plan.evaluate().0)
    }

    /// The body meshed on the mesh path (solidcore-tess's `mesh`) to `spec`, with what it reported
    /// about the faces: for export, never the viewport ([`Body::mesh`]). Strict: a face it cannot
    /// mesh or evaluate is an error naming it. A mesh body gives its own triangles.
    pub fn export_mesh(&self, spec: &MeshSpec) -> Result<(Mesh, PlanStats)> {
        self.export_mesh_with(spec, PlanarFaces::Shaped)
    }

    /// [`Body::export_mesh`], with the faces on a plane and the curved faces meshed as `faces`
    /// says ([`PlanarFaces::Compact`]: flat faces from their boundary alone, a box as 12
    /// triangles, #24520; [`CurvedFaces::Chord`]: curved faces to the chord alone, #25950).
    pub fn export_mesh_with(&self, spec: &MeshSpec, faces: impl Into<FaceModes>) -> Result<(Mesh, PlanStats)> {
        let faces = faces.into();
        crate::profile::timed(crate::profile::Kind::Tessellate, "export_mesh", || {
            if let Some(m) = &self.mesh {
                return Ok((m.to_mesh(), PlanStats::default()));
            }
            let (plan, stats) = guard("export mesh", || {
                solidcore_tess::mesh_with_planar(
                    &self.record,
                    &crate::mesh_export::tess_spec(spec),
                    crate::mesh_export::tess_faces(faces),
                    self.size(),
                    None,
                )
                .map_err(crate::tess_error)
            })?;
            let (mesh, refused) = plan.evaluate();
            match refused.first() {
                Some(f) => Err(KernelError::Failed(format!("mesh: face {}: {}", f.face, f.reason))),
                None => Ok((mesh, crate::mesh_export::plan_stats(stats))),
            }
        })
    }

    /// A copy of this body that keeps the meshes made of it for reuse, for as long as the copy
    /// (or a clone of it) lives: for many operations on one large body at the same tolerance,
    /// such as cutting it down to the region of each of many contacts.
    pub fn keeping_meshes(&self) -> Body {
        if self.held_body().is_some() {
            return self.clone();
        }
        Body {
            meshes: Some(std::sync::Arc::new(MeshMemo { record: self.record.arc().clone(), made: Remembered::default(), meshes: true, plans: None })),
            ..self.clone()
        }
    }

    /// A copy of this body that keeps its display plan ([`Body::mesh_plan_shared`]) for
    /// reuse, for as long as the copy (or a clone of it) lives: an imported part's check plans
    /// it at display tolerance ([`Body::unmeshed_display_faces`]), and its display mesh and the
    /// viewport's plan take that plan rather than planning the part twice more.
    pub fn keeping_plans(&self) -> Body {
        if self.held_body().is_some() {
            return self.clone();
        }
        Body {
            meshes: Some(std::sync::Arc::new(MeshMemo {
                record: self.record.arc().clone(),
                made: Remembered::default(),
                meshes: false,
                plans: Some(Remembered::default()),
            })),
            ..self.clone()
        }
    }

    #[cfg(test)]
    pub(crate) fn cached_mesh_count(&self) -> usize {
        self.meshes.as_ref().map_or(0, |m| m.made.lock().unwrap_or_else(std::sync::PoisonError::into_inner).len())
    }

    /// Planar faces whose boundary crosses itself: two of its loops crossing each other, or a
    /// loop crossing itself. Such a face has no inside, and its mesh covers what it shouldn't
    /// and leaves openings beside it, while the shell is still closed and every face meshes
    /// (rounds that overlap where a wall is thinner than both, #871). Boundaries that only
    /// touch (at a vertex they share, or within the size's millionth) don't count.
    pub fn crossed_face_loops(&self) -> Result<usize> {
        Ok(self.crossed_faces()?.len())
    }

    /// The faces [`Body::crossed_face_loops`] counts, each as the mean of its boundary's
    /// points: the same for a face an operation carried over unchanged.
    pub fn crossed_faces(&self) -> Result<Vec<Vec3>> {
        if let Some(own) = self.own() {
            return own.crossed_faces();
        }
        if self.is_mesh() {
            return Ok(Vec::new());
        }
        let size = self.size();
        let tol = (size * 1e-6).max(1e-9);
        let chord = (size * 1e-3).max(1e-4);
        let mut crossed = Vec::new();
        for (fi, f) in self.record.faces.iter().enumerate() {
            let Some(plane) = self.planar_face(fi) else { continue };
            let (o, u, v) = (plane.origin, plane.x, plane.y);
            let edge_count: usize = f.loops.iter().map(|l| if let Loop::Edges { edges } = l { edges.len() } else { 0 }).sum();
            let max_segments = crossed_segment_budget(edge_count);
            let flat = |p: Vec3| {
                let d = p - o;
                (d.dot(u), d.dot(v))
            };
            // The face's boundary segments, in its plane: each edge followed at its own chord
            // ([`edge_chord`]) over `fine`, or, where that is more than the cap, at the body's
            // chord. A face too large for either counts as crossed (below).
            let segments = |fine: f64| -> Result<Option<Vec<((f64, f64), (f64, f64))>>> {
                let mut segs = Vec::new();
                for l in &f.loops {
                    let Loop::Edges { edges } = l else { continue };
                    for use_ in edges {
                        let e = self.record.edges.get(use_.edge as usize).ok_or_else(|| KernelError::Invalid("edge reference".into()))?;
                        let pts = edge_points(e, if fine > 0.0 { edge_chord(e, chord) / fine } else { chord })?;
                        segs.extend(pts.windows(2).filter_map(|q| Some((flat(*q.first()?), flat(*q.get(1)?)))));
                        if segs.len() > max_segments {
                            return Ok(None);
                        }
                    }
                }
                Ok(Some(segs))
            };
            // Proper crossings only: each segment's ends strictly on either side of the other.
            let side = |a: (f64, f64), b: (f64, f64), p: (f64, f64)| {
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let len = (dx * dx + dy * dy).sqrt();
                if len <= tol { 0.0 } else { (dx * (p.1 - a.1) - dy * (p.0 - a.0)) / len }
            };
            let cross = |s: &((f64, f64), (f64, f64)), t: &((f64, f64), (f64, f64))| {
                let (d1, d2) = (side(s.0, s.1, t.0), side(s.0, s.1, t.1));
                let (d3, d4) = (side(t.0, t.1, s.0), side(t.0, t.1, s.1));
                ((d1 > tol && d2 < -tol) || (d1 < -tol && d2 > tol)) && ((d3 > tol && d4 < -tol) || (d3 < -tol && d4 > tol))
            };
            // Two segments cross only where their spans in u and in v overlap: sweep them in
            // order of their lowest u, keeping those still open there.
            let span = |s: &((f64, f64), (f64, f64))| (s.0.0.min(s.1.0), s.0.0.max(s.1.0), s.0.1.min(s.1.1), s.0.1.max(s.1.1));
            let crosses = |all: &[((f64, f64), (f64, f64))]| {
                let mut order: Vec<&((f64, f64), (f64, f64))> = all.iter().collect();
                order.sort_by(|a, b| span(a).0.total_cmp(&span(b).0));
                let mut open: Vec<&((f64, f64), (f64, f64))> = Vec::new();
                for s in order {
                    let (u0, _, v0, v1) = span(s);
                    open.retain(|t| span(t).1 >= u0 - tol);
                    for t in &open {
                        let (_, _, w0, w1) = span(t);
                        if w0 <= v1 + tol && v0 <= w1 + tol && cross(s, t) {
                            return true;
                        }
                    }
                    open.push(s);
                }
                false
            };
            let Some(all) = (match segments(1.0)? {
                Some(s) => Some(s),
                None => segments(0.0)?,
            }) else {
                // Too large to check even at the body's chord: counted as crossed, not passed
                // unchecked, as when following it closer would pass the cap (below). It is placed
                // at the mean of its edges' ends, whichever way each edge runs: the same for a face
                // an operation carried over unchanged, so a fillet is refused only for one it made.
                let mut sum = Vec3::ZERO;
                let mut k = 0usize;
                for l in &f.loops {
                    let Loop::Edges { edges } = l else { continue };
                    for use_ in edges {
                        let e = self.record.edges.get(use_.edge as usize).ok_or_else(|| KernelError::Invalid("edge reference".into()))?;
                        for &v in &e.vertices {
                            let end = self.record.vertices.get(v as usize).ok_or_else(|| KernelError::Invalid("vertex reference".into()))?;
                            sum += v3(end.point);
                            k += 1;
                        }
                    }
                }
                crossed.push(sum * (1.0 / k.max(1) as f64));
                continue;
            };
            if !crosses(&all) {
                continue;
            }
            // Polylines a chord off their curves can cross where the curves are less than two
            // chords apart: two rims of a 1 mm wide face on a 1000 mm ring, followed at a
            // thousandth of their size (#24998). Follow the edges ever closer, and the face is
            // crossed only when its boundary still crosses with every edge within the tolerance
            // of its curve (or when following it closer would pass the cap).
            let mut fine = 1.0;
            let mut bad = true;
            while chord / fine > tol {
                fine *= 8.0;
                match segments(fine)? {
                    Some(closer) if !crosses(&closer) => {
                        bad = false;
                        break;
                    }
                    Some(_) => {}
                    None => break,
                }
            }
            if bad {
                let k = all.len().max(1) as f64;
                let (su, sv) = all.iter().fold((0.0, 0.0), |acc, s| (acc.0 + s.0.0, acc.1 + s.0.1));
                crossed.push(o + u * (su / k) + v * (sv / k));
            }
        }
        Ok(crossed)
    }

    /// Faces with no triangles in the display plan ([`display_tolerance`]), counted again on a
    /// coarse plan as [`Body::unmeshed_faces`] counts them when the display plan leaves any out.
    /// A body keeping its plans ([`Body::keeping_plans`]) keeps the display plan for the
    /// viewport: an import's check of its parts, then its display, plan it once.
    pub fn unmeshed_display_faces(&self) -> usize {
        if self.is_mesh() {
            return 0;
        }
        if let Some(n) = self.held_unmeshed(&display_tolerance(self.size())) {
            return n;
        }
        if let Ok(made) = self.made_plan(&display_tolerance(self.size()))
            && solidcraft_kernel_api::DisplayPlan::faces_with_triangles(&made.plan, self.face_count()).iter().all(|h| *h)
        {
            return 0;
        }
        self.unmeshed_faces()
    }

    /// Faces with no triangles in a coarse mesh (the mesher failed or gave up), counted on the
    /// mesh's plan: the mesh itself is not made.
    pub fn unmeshed_faces(&self) -> usize {
        if self.is_mesh() {
            return 0;
        }
        if let Some(n) = self.held_unmeshed(&MeshTolerance::chord(coarse_tolerance(self.size()))) {
            return n;
        }
        let Ok(made) = self.made_plan(&MeshTolerance::chord(coarse_tolerance(self.size()))) else { return self.face_count() };
        solidcraft_kernel_api::DisplayPlan::faces_with_triangles(&made.plan, self.face_count()).iter().filter(|h| !**h).count()
    }

    /// A mesh with its edges flagged for display (seams, tangent joins, protected creases).
    fn flagged(&self, mut m: Mesh) -> Result<Mesh> {
        self.flag_mesh_edges(&mut m);
        Ok(m)
    }

    /// Whether [`Body::mesh`] gives this body's mesh with its edges flagged by
    /// [`Body::flag_mesh_edges`] for this body itself: a B-rep body solidcore meshes through
    /// the recent meshes ([`crate::mesh_cache`], found by this record, split lines and size,
    /// all the flags read). Not a placed copy (flagged for its original), a body keeping its
    /// own meshes (kept by record only), a body another kernel holds or a mesh body.
    pub(crate) fn mesh_flagged_for_itself(&self) -> bool {
        !self.is_mesh() && self.held_body().is_none() && self.display_of.is_none() && self.memo().filter(|memo| memo.meshes).is_none()
    }

    /// Classify display edges from polylines and face adjacency in this body's coordinates and
    /// record order. This does not require a triangle mesh.
    pub fn flag_mesh_edges(&self, mesh: &mut Mesh) {
        if !self.is_mesh() {
            mesh.seams = crate::topo::seam_flags(self, mesh);
            (mesh.smooth_edges, mesh.sharp_edges, mesh.tangent_edges) = crate::smooth_edges::flags(self, mesh);
        }
    }

    /// Per edge of `mesh` (this body's, as [`Body::flag_mesh_edges`] takes it): whether its faces
    /// meet with one tangent plane all along it and it is not an authored split: a drawing view's
    /// tangent edge, a fillet's boundary included, wider than the smooth joins the shaded view
    /// leaves out. Empty for a mesh body or where the geometry can't be measured.
    pub fn tangent_joins(&self, mesh: &Mesh) -> Vec<bool> {
        if self.is_mesh() { Vec::new() } else { crate::smooth_edges::tangent_joins(self, mesh) }
    }

    /// Edges with polylines (index = the record's edge index).
    pub fn edges(&self, tol: f64) -> Result<Vec<EdgeInfo>> {
        self.each_edge(tol, |index, edge, points| {
            let (mid, length) = match edge {
                Some(edge) => edge_mid_length(edge, &points),
                None => polyline_mid(&points),
            };
            EdgeInfo { index, points, mid, length }
        })
    }

    /// Each edge's polyline (index = the record's edge index), the points [`Body::edges`] gives,
    /// without the exact midpoint and arc length it measures on every curved edge: for callers
    /// that read only the points (picking an edge, its ends), which run on every pick.
    pub fn edge_polylines(&self, tol: f64) -> Result<Vec<Vec<Vec3>>> {
        self.each_edge(tol, |_, _, points| points)
    }

    /// Edge `edge` (its index in the record) as the polyline the mesher draws it by at `t`, without
    /// sampling the body's other edges: its own curve's points, its ends at its vertices. A face
    /// too crowded for `t` can have it drawn by fewer points in the mesh.
    #[track_caller]
    pub fn edge_polyline(&self, edge: usize, t: &MeshTolerance) -> Result<Vec<Vec3>> {
        self.require_brep("an edge's polyline")?;
        let points = solidcore_tess::edge_curve_points(self.record(), edge, *t, self.size()).map_err(crate::tess_error)?;
        Ok(points.into_iter().map(Into::into).collect())
    }

    /// Each edge's two ends, in record order: the first and last points of its
    /// [`Body::edge_polylines`] polyline, the curve at the ends of its interval, without sampling
    /// the curve between them. `tol` is the polylines' chord, which only a mesh body's edges read;
    /// a mesh edge without points is left out.
    pub fn edge_ends(&self, tol: f64) -> Result<Vec<[Vec3; 2]>> {
        if self.mesh.is_some() {
            let ends = self.each_edge(tol, |_, _, points| Some([*points.first()?, *points.last()?]))?;
            return Ok(ends.into_iter().flatten().collect());
        }
        if let RecordCell::Held(cell) = &self.record
            && let Some(topology) = cell.topology()
        {
            return (0..topology.edges.len())
                .map(|index| {
                    let exact = self.edge_exact(index).ok_or_else(|| KernelError::Invalid(format!("edge {index} has no curve")))?;
                    edge_end_points(&edge_of_exact(exact))
                })
                .collect();
        }
        self.record().edges.iter().map(edge_end_points).collect()
    }

    /// `make(index, edge, polyline)` for each edge in record order; `edge` is the B-rep edge the
    /// polyline was sampled from (none for a mesh body's edges).
    fn each_edge<T>(&self, tol: f64, mut make: impl FnMut(usize, Option<&brep::Edge>, Vec<Vec3>) -> T) -> Result<Vec<T>> {
        if let Some(mb) = &self.mesh {
            let m = mb.to_mesh();
            return Ok(m.edges.into_iter().enumerate().map(|(index, points)| make(index, None, points)).collect());
        }
        // A body another kernel holds: each edge on the exact curve its kernel gives
        // ([`Body::edge_exact`]), in canonical order.
        if let RecordCell::Held(cell) = &self.record
            && let Some(topology) = cell.topology()
        {
            let mut out = Vec::with_capacity(topology.edges.len());
            for index in 0..topology.edges.len() {
                let exact = self.edge_exact(index).ok_or_else(|| KernelError::Invalid(format!("edge {index} has no curve")))?;
                let edge = edge_of_exact(exact);
                let points = edge_points(&edge, tol)?;
                out.push(make(index, Some(&edge), points));
            }
            return Ok(out);
        }
        let rec = self.record();
        let mut out = Vec::with_capacity(rec.edges.len());
        for (index, edge) in rec.edges.iter().enumerate() {
            let points = edge_points(edge, tol)?;
            out.push(make(index, Some(edge), points));
        }
        Ok(out)
    }

    /// How far [`Body::planar_edges`] lets a piece it reads as a line or an arc lie from the
    /// edge's curve (a NURBS within this of a circle is that arc), so how far a piece's ends may
    /// lie from the edge's vertices.
    pub fn planar_edges_tolerance(&self) -> f64 {
        planar_edges_tolerance_at(self.size())
    }

    /// [`Body::planar_edges_tolerance`] at this body's exact size: the diagonal of
    /// [`Body::exact_bounds`], the exact box of its faces, edges and vertices. [`Body::size`] is
    /// measured when the body is made and can fall back to a mesh's triangles; this reads the
    /// B-rep alone, so a decision about the model can rest on it. A mesh body has no exact faces
    /// and is refused.
    pub fn exact_planar_edges_tolerance(&self) -> Result<f64> {
        self.require_brep("the precision of a body's faces")?;
        let size = self.exact_bounds()?.diagonal();
        if !size.is_finite() {
            return Err(KernelError::Failed("the precision of a body's faces: its exact box has no finite size".into()));
        }
        Ok(planar_edges_tolerance_at(size))
    }

    /// Edges `indices` (record edge indices) as planar curves in `plane`'s coordinates:
    /// lines, circular arcs and splines with their own knots and weights. An edge must lie
    /// in a plane parallel to `plane`, except a cylinder's rim read along its axis
    /// ([`Body::cylinder_edge_projection`]). Nonparallel curves, unreadable edges and mesh
    /// bodies return `None`; drawing measurements must not measure a flattened image.
    ///
    /// The big nets (more than 4096 controls) of all `indices` share one budget
    /// ([`solidcore_ops::spline_projection::NET_WORK`]), spent in the order given; an edge past it is `None`.
    pub fn planar_edges(&self, plane: &solidcore_record::Plane, indices: &[usize]) -> Vec<Option<Vec<crate::PlanarPiece>>> {
        self.planar_edges_within(plane, indices, &mut { solidcore_ops::spline_projection::NET_WORK })
    }

    /// [`Body::planar_edges`] where the big nets draw on `nets`, the body's budget a caller that
    /// reads its edges in several calls starts at [`solidcore_ops::spline_projection::NET_WORK`] and passes to
    /// each. `&mut 0` reads no big net (a caller with one edge per call, which has no budget to
    /// share).
    pub fn planar_edges_within(&self, plane: &solidcore_record::Plane, indices: &[usize], nets: &mut usize) -> Vec<Option<Vec<crate::PlanarPiece>>> {
        if self.is_mesh() {
            return vec![None; indices.len()];
        }
        let tol = self.planar_edges_tolerance();
        indices
            .iter()
            .map(|&i| {
                let (record, index) = self.projection_record(i);
                if solidcore_ops::spline_projection::has_parallel_projection_within(&record, plane, index, tol, nets) {
                    solidcore_ops::spline_projection::project_edges_within(&record, plane, &[index], tol, nets).pop().flatten()
                } else {
                    self.cylinder_projection_in(&record, plane, index, tol)
                }
            })
            .collect()
    }

    /// Edge `edge` (canonical index) projected into `plane` exactly as sketch geometry: a
    /// cylinder's rim read along its axis ([`Body::cylinder_edge_projection`]), else the
    /// kernel's projection of the edge's exact curve ([`solidcraft_kernel_api::Projections::projected_edge`]).
    /// `Ok(None)` for a mesh body, and where the edge is not projected exactly. A body another
    /// kernel holds reads its record (counted) only for an edge its kernel does not give all of
    /// ([`Body::projection_record`]).
    pub fn projected_edge(
        &self,
        plane: &solidcore_record::Plane,
        edge: usize,
        limit: usize,
        max_coord: f64,
    ) -> std::result::Result<Option<Vec<solidcore_record::projection::Projection>>, solidcraft_kernel_api::projection::ProjectionRefused> {
        self.projected_edge_within(plane, edge, limit, max_coord, &mut 0)
    }

    /// [`Body::projected_edge`] where the edge's big net (more than 4096 controls) draws on
    /// `nets`, the budget a caller that reads many edges of one body starts at
    /// [`solidcore_ops::spline_projection::NET_WORK`] and passes to each; `&mut 0` reads no big net.
    pub fn projected_edge_within(
        &self,
        plane: &solidcore_record::Plane,
        edge: usize,
        limit: usize,
        max_coord: f64,
        nets: &mut usize,
    ) -> std::result::Result<Option<Vec<solidcore_record::projection::Projection>>, solidcraft_kernel_api::projection::ProjectionRefused> {
        use solidcraft_kernel_api::Projections as _;
        if self.is_mesh() {
            return Ok(None);
        }
        let tol = self.planar_edges_tolerance();
        let (record, index) = self.projection_record(edge);
        let cylinder = if solidcore_ops::spline_projection::has_parallel_projection_within(&record, plane, index, tol, nets) {
            solidcore_ops::spline_projection::cylinder_edge_projection(&record, plane, index, tol)
        } else {
            self.cylinder_projection_in(&record, plane, index, tol)
        };
        match cylinder {
            Some(pieces) => crate::backend::Solidcore.classify_pieces(plane, &pieces, limit, max_coord).map(Some),
            None => crate::backend::Solidcore.projected_edge_within(&record, plane, index, tol, limit, max_coord, nets),
        }
    }

    /// The circle or arc of a cylinder bounded by this edge, viewed along its axis.
    /// Uses the body's existing tolerance and the kernel's monotone-turn certificate, then the
    /// kernel's certified circular reading of the native curve.
    pub fn cylinder_edge_projection(&self, plane: &solidcore_record::Plane, edge: usize) -> Option<Vec<crate::PlanarPiece>> {
        if self.is_mesh() {
            return None;
        }
        let tol = self.planar_edges_tolerance();
        let (record, index) = self.projection_record(edge);
        if !solidcore_ops::spline_projection::has_parallel_projection(&record, plane, index, tol) {
            return self.cylinder_projection_in(&record, plane, index, tol);
        }
        // A planar rim readable in the view: the kernel's certified circular reading of the
        // complete native curve, which finds a shelled wall's marched rim as its circle (#20280).
        solidcore_ops::spline_projection::cylinder_edge_projection(&record, plane, index, tol)
    }

    /// Edge `edge` (canonical index), lying in a plane parallel to `plane` and held as a spline, as
    /// the arc of the circle its ends and the directions it leaves them in give
    /// (`solidcore_ops::spline_projection::end_tangent_circle_projection`), certified to keep to
    /// that circle within ten times [`Body::planar_edges_tolerance`], the tolerance
    /// [`crate::edge_circle`] reads an edge held as a spline round with: the end of a variable
    /// round, read as the circle of the ball it ends on, whose radius is the round's there. `None`
    /// for a mesh body, an edge not in a plane parallel to `plane` (within
    /// [`Body::planar_edges_tolerance`]), an analytic curve, a closed edge, an edge that leaves its
    /// end off square to that circle or stands off its chord within the tolerance, and an edge
    /// further off the circle.
    pub fn end_tangent_circle_projection(&self, plane: &solidcore_record::Plane, edge: usize) -> Option<Vec<crate::PlanarPiece>> {
        if self.is_mesh() {
            return None;
        }
        let (record, index) = self.projection_record(edge);
        if !solidcore_ops::spline_projection::has_parallel_projection(&record, plane, index, self.planar_edges_tolerance()) {
            return None;
        }
        solidcore_ops::spline_projection::end_tangent_circle_projection(&record, plane, index, round_edge_tolerance_at(self.size()))
    }

    /// Edge `index` of `record` ([`Body::projection_record`]), which is not read in a plane
    /// parallel to `plane`, as the arc of a cylinder whose axis is the view: an edge on such a
    /// cylinder, such as an intersection curve held only approximately, has that cylinder's
    /// circle as its image (sampled, then proved by the turn; [`Body::projected_on_cylinder`]).
    fn cylinder_projection_in(&self, record: &Brep, plane: &solidcore_record::Plane, index: usize, tol: f64) -> Option<Vec<crate::PlanarPiece>> {
        let faces = crate::history::faces_of(record.edges.get(index)?);
        self.projected_on_cylinder(record, plane, index, &faces, tol).map(|segs| segs.into_iter().map(crate::PlanarPiece::Seg).collect())
    }

    /// Edge `edge` projected on `plane` as the arc it covers of the circle of a cylinder it
    /// bounds (one of `faces`) whose axis is `plane`'s normal: everything on that cylinder
    /// projects onto its circle, so the arc is exact where the edge itself is held only
    /// approximately (a hole's rim on a round wall is an intersection curve). The arc runs from
    /// the projection of the edge's start vertex as far round as the edge goes; a closed edge
    /// is one arc right round, which a sketch takes as the circle, as it took the rim fitted.
    /// `None` when no such cylinder holds the edge within `tol`, or the edge turns back round
    /// the axis.
    fn projected_on_cylinder(
        &self,
        record: &Brep,
        plane: &solidcore_record::Plane,
        edge: usize,
        faces: &[usize],
        tol: f64,
    ) -> Option<Vec<solidcore_record::Seg2>> {
        use solidcore_ops::eval_curve::ExactCurve;
        const SAMPLES: u16 = 32;
        let e = record.edges.get(edge)?;
        let curve = ExactCurve::read(e.parameters()).ok()?;
        let [t0, t1] = e.interval;
        let pts: Vec<Vec3> = (0..=SAMPLES).map(|k| curve.point(t0 + (t1 - t0) * f64::from(k) / f64::from(SAMPLES))).collect::<Option<_>>()?;
        let n = plane.normal();
        let size = self.size().max(1.0);
        faces.iter().find_map(|&f| {
            let Some(crate::FaceSurface::Cylinder { origin, axis, radius }) = crate::surface_kind::surface_of(record, f) else { return None };
            let axis = Vec3::from(axis);
            // The axis off the normal by an angle moves the edge's projection by that angle
            // times its distance along the axis, at most the body's size.
            if !(radius > tol) || axis.cross(n).len() * size > tol * 0.1 {
                return None;
            }
            let off_axis = |p: Vec3| {
                let d = p - origin;
                (d - axis * d.dot(axis)).len()
            };
            if pts.iter().any(|p| (off_axis(*p) - radius).abs() > tol) {
                return None;
            }
            let first = *pts.first()?;
            let center = plane.to_local(origin + axis * (first - origin).dot(axis));
            // A quick reject on the samples: their angle must keep going one way, and no more
            // than once round.
            let angles: Vec<f64> = pts.iter().map(|p| (plane.to_local(*p) - center).angle()).collect();
            let mut sign = 0.0;
            let mut sampled = 0.0;
            for w in angles.windows(2) {
                let [a, b] = w else { continue };
                let d = (b - a + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
                if d.abs() * radius <= tol * 1e-3 {
                    continue;
                }
                if sign * d < 0.0 {
                    return None;
                }
                sign = d.signum();
                sampled += d;
            }
            if sampled.abs() > std::f64::consts::TAU + tol / radius {
                return None;
            }
            // The proof (solidcore): the edge turns one way round the axis all along its
            // interval, the same way the samples went; else no arc, and the caller fits.
            let turn = solidcore_ops::curve_knots::turn_about_axis(e.parameters(), e.interval, [origin.x, origin.y, origin.z], [n.x, n.y, n.z])
                .ok()
                .flatten()?;
            if turn != sign {
                return None;
            }
            // The arc runs from the start vertex to the end vertex that way round (a closed
            // edge all the way round).
            let at = |v: u32| record.vertices.get(v as usize).map(|x| (plane.to_local(Vec3::from(x.point)) - center).angle());
            let [v0, v1] = e.vertices;
            let start = at(v0)?;
            let sweep = if v0 == v1 {
                turn * std::f64::consts::TAU
            } else {
                let d = (at(v1)? - start).rem_euclid(std::f64::consts::TAU);
                if d * radius <= tol {
                    return None;
                }
                if turn > 0.0 { d } else { d - std::f64::consts::TAU }
            };
            // The vertices' sweep is only taken where the samples agree with it: an edge that
            // winds past a full turn (a helix seen along its axis) is no arc.
            if (sampled - sweep).abs() > std::f64::consts::FRAC_PI_2 {
                return None;
            }
            Some(vec![solidcore_record::Seg2::Arc { center, radius, start, sweep }])
        })
    }

    /// Face properties in canonical order. Areas and centroids are integrated over the trimmed
    /// B-rep at [`FACE_CENTROID_ACCURACY`], and planar normals come from the faces' geometry and
    /// orientation. A mesh body gives one face measured on its stored facets. The chord argument
    /// is retained for callers and has no effect on either measurement.
    ///
    /// An unmeasurable face retains its index with zero area, a zero centroid and no normal.
    /// A partition still has its area and centroid. Cancellation and body-level errors, such as
    /// a refused canonical export from another kernel, propagate.
    pub fn faces(&self, _tol: f64) -> Result<Vec<FaceInfo>> {
        if crate::watch::stopped() {
            return Err(KernelError::Stopped("face measurement cancelled".into()));
        }
        let body = self.own().unwrap_or(self);
        if let Some((points, triangles)) = body.triangle_mesh() {
            return crate::meshbody::face_info(points, triangles).map(|face| vec![face]);
        }
        body.require_brep("faces")?;
        let form = body.exact_form("faces")?;
        let (ops, order) = &*form;
        guard("faces", || {
            crate::watch::under_stop(|| {
                body.face_centroids(&form)
                    .into_iter()
                    .enumerate()
                    .map(|(index, measured)| {
                        if crate::watch::stopped() {
                            return Err(KernelError::Stopped("face measurement cancelled".into()));
                        }
                        let unmeasured = FaceInfo { index, area: 0.0, centroid: Vec3::ZERO, plane_normal: None };
                        let (area, centroid) = match measured.unwrap_or_else(|| body.face_centroid(index)) {
                            Ok(Some(measured)) => measured,
                            Err(error @ KernelError::Stopped(_)) => return Err(error),
                            Ok(None) | Err(_) => return Ok(unmeasured),
                        };
                        let plane_normal = match ops.face_plane_normal(order, index) {
                            Ok(normal) => normal.map(|normal| v3(normal.value)),
                            // A partition has area but no outward side.
                            Err(solidcore_ops::Error::Unsupported(_)) => None,
                            Err(error) if ops_stopped(&error) => return Err(ops_failure("flat face normal", error)),
                            Err(_) => return Ok(unmeasured),
                        };
                        Ok(FaceInfo { index, area, centroid, plane_normal })
                    })
                    .collect()
            })
        })
    }

    /// Each face's centre on the mesh at chord `tol`, in face order: only for numbering the pieces
    /// of one face, whose saved numbers were given by these centres. Where the pieces spread as far
    /// along two axes the last bits decide the order, so an exact centroid would renumber them
    /// (#34710). For where a face is, ask [`Body::faces`]. A face without triangles is at the origin.
    pub fn mesh_face_centres(&self, tol: f64) -> Result<Vec<Vec3>> {
        let t = MeshTolerance::chord(tol);
        // A body whose mesh is not its own plan's (a mesh body, one another kernel holds, a placed
        // copy, one keeping its meshes) is meshed as [`Body::mesh`] meshes it.
        let m = if self.mesh_flagged_for_itself() { self.triangles(&t)? } else { self.mesh(&t)? };
        let centres = cad_geom::mass::mesh_face_centres(&m, self.face_count());
        Ok(centres.into_iter().map(|centre| centre.unwrap_or(Vec3::ZERO)).collect())
    }

    /// Where builds before #34711 had each face's centre, in face order, for the joint origins they
    /// saved (#39653): on the export mesh at chord `tol`, its flat faces meshed from their boundary
    /// alone. Its edges have the points the display mesh of 0.69.0 gave them; the display mesh of
    /// today ([`Body::mesh_face_centres`]) has more along a thin plate's rim (#33085). For where a
    /// face is, ask [`Body::faces`]. `None` for a face without triangles.
    ///
    /// # Errors
    /// Where a face can't be meshed, or the evaluation is stopped.
    pub fn saved_joint_face_centres(&self, tol: f64) -> Result<Vec<Option<Vec3>>> {
        let faces = FaceModes { planar: PlanarFaces::Compact, curved: CurvedFaces::Chord };
        let (mesh, _) = self.export_mesh_with(&MeshSpec::chord(tol), faces)?;
        Ok(cad_geom::mass::mesh_face_centres(&mesh, self.face_count()))
    }

    /// Index of the edge closest to `p` (by polyline distance).
    pub fn nearest_edge(&self, p: Vec3, tol: f64) -> Result<Option<(usize, f64)>> {
        Ok(Body::nearest_edge_on_lines(&self.edge_polylines(tol)?, p))
    }

    /// The edge of `lines` (each edge's polyline, as [`Body::edge_polylines`] gives them) closest
    /// to `p`, and its distance: what [`Body::nearest_edge`] answers from its polylines, for a
    /// caller that samples them once for many points. Edges in order, a segment replacing the best
    /// only when strictly nearer, so the first of equally near edges; `None` with no segment.
    pub fn nearest_edge_on_lines(lines: &[Vec<Vec3>], p: Vec3) -> Option<(usize, f64)> {
        let mut best: Option<(usize, f64)> = None;
        for (index, points) in lines.iter().enumerate() {
            for w in points.windows(2) {
                if let (Some(a), Some(b)) = (w.first(), w.get(1)) {
                    let d = p.dist_to_segment(*a, *b);
                    if best.is_none_or(|(_, bd)| d < bd) {
                        best = Some((index, d));
                    }
                }
            }
        }
        best
    }

    /// Whether an edge of the body may lie within `reach` of `p`, as [`Body::nearest_edge`]
    /// measures it: `false` only when `p` is out of `reach` of both of its
    /// [`Body::edge_point_bounds`] (one of which holds every point its edges are sampled at, so
    /// every segment between two of them), past the rounding margin of
    /// [`solidcore_ops::affine::point_may_reach_box`]. `true` where no box is proved (a body
    /// another kernel holds, an intersection curve solved off its leader, a spline weight that is
    /// not above zero), and for anything not finite.
    #[must_use]
    pub fn edges_may_reach(&self, p: Vec3, reach: f64) -> bool {
        let Some(boxes) = self.edge_point_bounds() else {
            return true;
        };
        let corner = |v: Vec3| [v.x, v.y, v.z];
        boxes.iter().any(|b| solidcore_ops::affine::point_may_reach_box(corner(b.min), corner(b.max), corner(p), reach))
    }

    /// Whether a circular edge of the body, or the centre of one, may lie within `reach` of `p`,
    /// as [`crate::circle_edge_at`] measures them: `false` only when none does. Read from the
    /// record, so asking neither moves a placed copy nor makes its kernel form.
    ///
    /// The boxes of [`Body::edges_may_reach`] take a circle or an arc of one by its whole circle,
    /// so they hold its centre too. The centre of an arc held as a rational spline may lie outside
    /// its control points, so it is asked for on its own
    /// ([`solidcore_ops::pick::circle_centres_may_reach`]).
    #[must_use]
    pub fn circle_edges_may_reach(&self, p: Vec3, reach: f64) -> bool {
        if self.edges_may_reach(p, reach) {
            return true;
        }
        let p = [p.x, p.y, p.z];
        let (record, placed) = self.record_as_held();
        let Some(matrix) = placed else {
            return solidcore_ops::pick::circle_centres_may_reach(record, &[p], reach);
        };
        // Where the copy is placed or, should the move fail, where its part is.
        let Ok(back) = solidcore_ops::affine::inverse(matrix) else { return true };
        solidcore_ops::pick::circle_centres_may_reach(record, &[solidcore_ops::affine::apply_point(&back, p), p], reach)
    }

    /// Whether a cylindrical wall of the body may lie within `reach` of `p`: `false` only when none
    /// does. Read from the record, as [`Body::circle_edges_may_reach`].
    ///
    /// Each straight line of such a wall ends on its face's edges, so the wall is in the box that
    /// holds them, but for how far they lie off it: an edge or a vertex of an imported part may lie
    /// its own tolerance off its faces.
    #[must_use]
    pub fn cylinder_walls_may_reach(&self, p: Vec3, reach: f64) -> bool {
        if self.edges_may_reach(p, reach) {
            return true;
        }
        let (record, _) = self.record_as_held();
        let loosest = record.edges.iter().map(|e| e.tolerance).chain(record.vertices.iter().map(|v| v.tolerance)).fold(record.tolerance, f64::max);
        self.edges_may_reach(p, reach + loosest)
    }

    /// The record without moving a copy placed lazily: for one not moved yet its part's, and the
    /// rigid move that places it.
    fn record_as_held(&self) -> (&Brep, Option<&[[f64; 4]; 4]>) {
        match &self.record {
            RecordCell::Moved(lazy) if lazy.made.get().is_none() => (lazy.source(), Some(&lazy.matrix)),
            _ => (self.record(), None),
        }
    }

    /// Where `p` lies against the body, decided exactly on its faces' surfaces and edges' curves
    /// (SMLib's point classification at the body's own tolerance, no mesh): on the boundary when
    /// within that tolerance of a face, an edge or a vertex, else inside its material or outside
    /// (a cavity is outside). A mesh body's triangles are its exact shape: on its boundary
    /// within the record's tolerance of a triangle, else inside when rays from the point cross
    /// it an odd number of times.
    pub fn classify_point(&self, p: Vec3) -> Result<PointClass> {
        let Some(m) = &self.mesh else {
            return QueriesOf::new(self).classify_point(p);
        };
        let _span = solidcraft_profile::span("kernel", "classify_point");
        finite_point(p)?;
        let mesh = m.to_mesh();
        let near = mesh
            .triangles
            .iter()
            .filter_map(|t| mesh.tri(t))
            .any(|[a, b, c]| cad_geom::simplify::closest_on_triangle(p, a, b, c).dist(p) <= self.record.tolerance);
        Ok(if near {
            PointClass::OnBoundary
        } else if mesh.contains(p) {
            PointClass::Inside
        } else {
            PointClass::Outside
        })
    }

    /// Areas of a planar face's boundary loops and whether each bounds an opening.
    /// Curves and point classification come from the B-rep, independently of display meshes.
    pub fn planar_boundary_openings(&self, face: usize, plane: &solidcore_record::Plane, eps: f64) -> Result<Vec<(f64, bool)>> {
        use cad_geom::profile::{BoundaryCurve, boundary_area_and_probes};
        let loops = self.topology().face_edge_loops(face).ok_or_else(|| KernelError::Invalid("pick the planar rim face".into()))?;
        let mut result = Vec::new();
        for edges in loops {
            let mut curves = Vec::new();
            for (edge, forward) in edges {
                let exact = self.edge_exact(edge as usize).ok_or_else(|| KernelError::Invalid("rim edge".into()))?;
                let mut interval = solidcore_ops::label::curve_interval(&exact.curve, exact.form.as_ref(), exact.interval)
                    .ok_or_else(|| KernelError::Invalid("rim edge interval".into()))?;
                if !forward {
                    interval.reverse();
                }
                let curve = match &exact.curve {
                    brep::Curve::Circle { frame, radius } => BoundaryCurve::Circle {
                        centre: Vec3::from(frame.origin),
                        x: Vec3::from(frame.x_axis),
                        y: Vec3::from(frame.y_axis),
                        radius: *radius,
                        interval,
                    },
                    brep::Curve::Line { .. } => {
                        let curve = solidcore_ops::eval_curve::ExactCurve::new(&exact.curve).map_err(|e| ops_failure("rim edge", e))?;
                        BoundaryCurve::Line(
                            curve.point(interval[0]).ok_or_else(|| KernelError::Invalid("rim edge".into()))?,
                            curve.point(interval[1]).ok_or_else(|| KernelError::Invalid("rim edge".into()))?,
                        )
                    }
                    // Any other curve as the pieces it is in the plane, read exactly.
                    other => {
                        let refused = || match other {
                            brep::Curve::Ellipse { .. } => "an ellipse",
                            brep::Curve::Polyline { .. } => "a polyline",
                            brep::Curve::SurfaceIntersection { .. } => "a curve where two surfaces meet",
                            _ => "a spline",
                        };
                        let pieces = rim_pieces(other, interval, plane, self.record.tolerance)
                            .ok_or_else(|| KernelError::from(solidcraft_kernel_api::LipRefusal::RimCurve(refused())))?;
                        curves.extend(pieces.into_iter().map(BoundaryCurve::Piece));
                        continue;
                    }
                };
                curves.push(curve);
            }
            let (area, probes) = boundary_area_and_probes(&curves, plane, eps);
            let mut opening = false;
            for probe in probes {
                if self.classify_point(probe)? == PointClass::Outside {
                    opening = true;
                    break;
                }
            }
            result.push((area, opening));
        }
        result.sort_by(|a, b| b.0.total_cmp(&a.0));
        Ok(result)
    }

    /// The point of face `face_index` nearest `point`, when `point` lies within `tolerance` of the
    /// face's surface inside its outer boundary or on it, else `None`: [`Self::point_lies_on_face`]
    /// against the face's outer trim loop alone ([`solidcore_ops::Body::point_within_face_outline`]),
    /// so over an opening in the face (the mouth of a bore) but not past its edge, decided exactly,
    /// no mesh. `None` too for a mesh body, an index out of range, a point or tolerance that is not
    /// usable; `Err` for the kernel's failure.
    pub fn point_within_face_outline(&self, face_index: usize, point: Vec3, tolerance: f64) -> Result<Option<Vec3>> {
        // A body another kernel holds: its kernel's answer, so no record of it is made.
        let at = [point.x, point.y, point.z];
        if let Some(found) =
            self.held_face_answer("point within face outline", face_index, None, |b, id| b.point_within_face_outline(id, at, tolerance))
        {
            return Ok(found.map(|p| Vec3::new(p[0], p[1], p[2])));
        }
        let Some(form) = self.ops_body() else { return Ok(None) };
        let (body, order) = &*form;
        if face_index >= self.face_count() {
            return Ok(None);
        }
        match body.point_within_face_outline(order, face_index, [point.x, point.y, point.z], tolerance) {
            Ok(found) => Ok(found.map(|p| Vec3::new(p[0], p[1], p[2]))),
            Err(solidcore_ops::Error::Argument) => Ok(None),
            Err(e) if ops_stopped(&e) => Err(ops_failure("point within face outline", e)),
            Err(e) => Err(KernelError::Failed(format!("point within face outline: {e}"))),
        }
    }

    /// The point of face `face_index` nearest `point`, when `point` lies on that face itself
    /// within `tolerance`, else `None`: solidcore decides it exactly on the face's surface and
    /// trim ([`solidcore_ops::Body::point_on_face`]), no mesh. `None` too for a mesh body, an
    /// index out of range, a point or tolerance that is not usable; `Err` for the kernel's
    /// failure.
    pub fn point_lies_on_face(&self, face_index: usize, point: Vec3, tolerance: f64) -> Result<Option<Vec3>> {
        // A body another kernel holds: its kernel's answer, so no record of it is made.
        let at = [point.x, point.y, point.z];
        if let Some(found) = self.held_face_answer("point on face", face_index, None, |b, id| b.point_on_face(id, at, tolerance)) {
            return Ok(found.map(|p| Vec3::new(p[0], p[1], p[2])));
        }
        let Some(form) = self.ops_body() else { return Ok(None) };
        let (body, order) = &*form;
        if face_index >= self.face_count() {
            return Ok(None);
        }
        match body.point_on_face(order, face_index, [point.x, point.y, point.z], tolerance) {
            Ok(found) => Ok(found.map(|p| Vec3::new(p[0], p[1], p[2]))),
            Err(solidcore_ops::Error::Argument) => Ok(None),
            Err(e) if ops_stopped(&e) => Err(ops_failure("point on face", e)),
            Err(e) => Err(KernelError::Failed(format!("point on face: {e}"))),
        }
    }

    /// A point of face `face_index` near `near` that keeps clear of the face's edges, so a pick
    /// there finds the face alone (the nearest such point past an edge or a square corner): at
    /// least `reach` from every edge of it but its seams, or less on a face narrower than twice
    /// that ([`solidcore_ops::Body::face_point_clear_of_edges`]),
    /// decided exactly on the face's surface, trims and edges, no mesh. `None` for a mesh body, an
    /// index out of range, a point or reach that is not usable, and a face with no point clear
    /// of its edges; `Err` for the kernel's failure. A point found is kept with the record.
    pub fn face_point_clear_of_edges(&self, face_index: usize, near: Vec3, reach: f64) -> Result<Option<Vec3>> {
        let ask = clear_ask(face_index, near, reach);
        // Stopped work says so, and counted work is done to be counted: neither takes a kept answer.
        if !solidcraft_smlib::stop::token().is_some_and(|t| t.counts_polls())
            && !solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped())
            && let Some(kept) = self.kept_clear_point(&ask)
        {
            return Ok(Some(kept));
        }
        let found = self.clear_point_made(face_index, near, reach)?;
        self.keep_clear_point(ask, found);
        Ok(found)
    }

    /// Finds the points [`Body::face_point_clear_of_edges`] will be asked for (`asks`: a face and
    /// the point near it) beside each other and keeps them, so asking for many takes about as long
    /// as the slowest. Each thread works on its own form of the body, made from the record as the
    /// body's is: a kernel call holds the form it runs on, so on one form they would take turns.
    /// Nothing here is an answer: one not found is left to the call that asks for it.
    pub fn warm_face_points_clear_of_edges(&self, asks: &[(usize, Vec3)], reach: f64) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        /// Fewer cost less in turn than the forms the threads would make.
        const FEWEST: usize = 8;
        // The kernel's own bodies only; and counted work runs in turn, so its count stays the same.
        if self.is_mesh() || self.own().is_some() || self.held_body().is_some() || solidcraft_smlib::stop::token().is_some_and(|t| t.counts_polls()) {
            return;
        }
        let mut seen = std::collections::BTreeSet::new();
        let missing: Vec<(usize, Vec3)> = asks
            .iter()
            .copied()
            .filter(|&(face, near)| {
                let ask = clear_ask(face, near, reach);
                self.kept_clear_point(&ask).is_none() && seen.insert(ask)
            })
            .collect();
        let threads = solidcore_par::threads().min(missing.len() / 2).min(8);
        if missing.len() < FEWEST || threads < 2 {
            return;
        }
        let next = AtomicUsize::new(0);
        let lanes: Vec<usize> = (0..threads).collect();
        // Making a lane's form can't be stopped, so stopped work must not start it.
        let stopped = || solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped());
        crate::par::for_each_on_threads(&lanes, threads, |_| {
            let lane = Body { ops: std::sync::Arc::default(), ..self.clone() };
            while !stopped()
                && let Some(&(face, near)) = missing.get(next.fetch_add(1, Ordering::Relaxed))
            {
                if let Ok(found) = lane.clear_point_made(face, near, reach) {
                    self.keep_clear_point(clear_ask(face, near, reach), found);
                }
            }
        });
    }

    fn kept_clear_point(&self, ask: &ClearAsk) -> Option<Vec3> {
        self.ray_kept.clear_points.lock().ok()?.get(ask).copied()
    }

    /// Only a point found is kept: no point can also mean the body had no form just then.
    fn keep_clear_point(&self, ask: ClearAsk, found: Option<Vec3>) {
        /// More than a face list holds (1000), so one feature's picks all stay.
        const MOST: usize = 4096;
        if let Some(point) = found
            && let Ok(mut kept) = self.ray_kept.clear_points.lock()
            && kept.len() < MOST
        {
            kept.insert(ask, point);
        }
    }

    /// [`Body::face_point_clear_of_edges`], asked of the kernel.
    fn clear_point_made(&self, face_index: usize, near: Vec3, reach: f64) -> Result<Option<Vec3>> {
        #[cfg(test)]
        self.ray_kept.clear_points_made.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let Some(form) = self.ops_body() else { return Ok(None) };
        let (body, order) = &*form;
        if face_index >= self.face_count() {
            return Ok(None);
        }
        match body.face_point_clear_of_edges(order, face_index, [near.x, near.y, near.z], reach) {
            Ok(found) => Ok(found.map(|p| Vec3::new(p[0], p[1], p[2]))),
            Err(solidcore_ops::Error::Argument) => Ok(None),
            Err(e) if ops_stopped(&e) => Err(ops_failure("face point clear of edges", e)),
            Err(e) => Err(KernelError::Failed(format!("face point clear of edges: {e}"))),
        }
    }

    /// The points of face `face`'s exact surface nearest each of `points`, in order: on the
    /// surface as it runs over the face's parameter box, not held to its trims, each searched from
    /// the middle of that box ([`solidcore_ops::face_surface::FaceSurface::closest_point`]); `None`
    /// for a point with no nearest (no convergence within the kernel's steps). A body another
    /// kernel holds asks its kernel ([`solidcraft_kernel_api::HeldBody::face_surface_points`]) and
    /// reads its record (counted here) only when its kernel gives no topology or no answer (an
    /// error, a panic or an answer of the wrong length is logged).
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for a face past the body's faces; [`KernelError::Failed`] for
    /// the kernel's refusal of the face's surface (a mesh body, a record it cannot convert).
    #[track_caller]
    pub fn face_surface_points(&self, face: usize, points: &[[f64; 3]]) -> Result<Vec<Option<[f64; 3]>>> {
        const WHAT: &str = "face surface points";
        match self.held_item_answer(WHAT, face, crate::topology::Numbering::face_id, |b, id| b.face_surface_points(id, points)) {
            Err(()) => return Err(KernelError::Invalid(format!("{WHAT}: face {face} is past the body's faces"))),
            Ok(Some(given)) if given.len() == points.len() => return Ok(given),
            Ok(Some(given)) => log::warn!(
                "the body {} holds gives {} {WHAT} for {} points; its record answers",
                self.held_body().map_or("?", |b| b.backend().0),
                given.len(),
                points.len()
            ),
            Ok(None) => {}
        }
        let surface = solidcore_ops::face_surface::FaceSurface::of(self.record(), face).map_err(|e| KernelError::Failed(format!("{WHAT}: {e}")))?;
        let [[u0, u1], [v0, v1]] = surface.domain();
        let mid = [0.5 * (u0 + u1), 0.5 * (v0 + v1)];
        Ok(points.iter().map(|&p| surface.closest_point(p, mid).ok().map(|c| c.point)).collect())
    }

    /// Whether `point` still lies on face `face` (canonical index), a stored face pick still
    /// naming that face, as the kernel holding the body answers: its point on the face
    /// ([`solidcraft_kernel_api::HeldBody::point_on_face`]) within the allowance solidcore gives a
    /// stored pick on its own record ([`solidcore_ops::pick::stored_face`]), taken from the box and
    /// tolerance that kernel gives ([`solidcore_ops::pick::stored_allowance`]). `None` when no other
    /// kernel holds the body, or its kernel gives no box, tolerance, topology or answer (an error
    /// or a panic is logged): the record answers then.
    pub fn held_stored_face(&self, face: usize, point: [f64; 3]) -> Option<Result<bool>> {
        let allowance = match self.held_stored_allowance("stored face pick", point)? {
            Ok(a) => a,
            Err(e) => return Some(Err(e)),
        };
        match self.held_item_answer("stored face pick", face, crate::topology::Numbering::face_id, |b, id| b.point_on_face(id, point, allowance)) {
            Err(()) => Some(Err(KernelError::Invalid(format!("stored face pick: face {face} is past the body's faces")))),
            Ok(found) => found.map(|on| Ok(on.is_some())),
        }
    }

    /// Whether `point` still lies on edge `edge` (canonical index), a stored edge pick still
    /// naming that edge, as the kernel holding the body answers: the distance to the edge's
    /// closest point ([`solidcraft_kernel_api::HeldBody::closest_to_point`]) within the allowance
    /// of [`Body::held_stored_face`] ([`solidcore_ops::pick::stored_edge`] on solidcore's own
    /// record). `None` when no other kernel holds the body, or its kernel gives no box,
    /// tolerance, topology or answer (an error or a panic is logged): the record answers then.
    pub fn held_stored_edge(&self, edge: usize, point: [f64; 3]) -> Option<Result<bool>> {
        let allowance = match self.held_stored_allowance("stored edge pick", point)? {
            Ok(a) => a,
            Err(e) => return Some(Err(e)),
        };
        match self.held_item_answer("stored edge pick", edge, crate::topology::Numbering::edge_id, |b, id| b.closest_to_point(point, &[], &[id])) {
            Err(()) => Some(Err(KernelError::Invalid(format!("stored edge pick: edge {edge} is past the body's edges")))),
            Ok(found) => found.map(|near| Ok(near.is_some_and(|(_, distance)| distance <= allowance))),
        }
    }

    /// An extrusion's edge pick as the kernel holding this body answers it, with the face
    /// numbered into the body's order. Only an absent answer leaves the pick to the record.
    pub fn held_edge_end(&self, point: [f64; 3], direction: [f64; 3], tolerance: f64) -> Option<Result<solidcraft_kernel_api::points::EdgeEnd>> {
        use solidcraft_kernel_api::points::EdgeEnd;

        let held = self.held_body()?;
        guard("edge pick", || {
            if !point.iter().all(|v| v.is_finite())
                || solidcore_ops::unit_direction(direction).is_none()
                || !(tolerance > 0.0 && tolerance < solidcore_ops::pick::MAX_TOLERANCE)
            {
                return Err(KernelError::Invalid("edge pick: invalid point, direction or tolerance".into()));
            }
            let answer = held.edge_end(point, direction, tolerance).transpose().map_err(KernelError::from)?;
            let Some(EdgeEnd::Face(id)) = answer else { return Ok(answer) };
            // Without topology, the id is already a record index, as for a ray.
            // Check any supplied count without exporting a body just to count its faces.
            let face = self
                .held_face_index(id)
                .filter(|&i| held.counts().is_none_or(|(faces, _)| i < faces))
                .ok_or_else(|| KernelError::Invalid(format!("edge pick: the body has no face {id}")))?;
            Ok(Some(EdgeEnd::Face(face)))
        })
        .transpose()
    }

    /// The allowance of a stored pick at `point` on a body another kernel holds, from the box and
    /// tolerance its kernel gives ([`solidcore_ops::pick::stored_allowance`]); an error for a
    /// point that is not finite, as solidcore refuses one. `None` when no other kernel holds the
    /// body or its kernel gives no box or tolerance.
    fn held_stored_allowance(&self, what: &str, point: [f64; 3]) -> Option<Result<f64>> {
        let held = self.held_body()?;
        let b = self.held_bounds()?;
        let tolerance = crate::guard("held body tolerance", || Ok(held.tolerance())).ok().flatten()?;
        if !point.iter().all(|v| v.is_finite()) {
            return Some(Err(KernelError::Invalid(format!("{what}: the point {point:?} is not finite"))));
        }
        match solidcore_ops::pick::stored_allowance([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z], tolerance) {
            Ok(a) => Some(Ok(a)),
            Err(e) => {
                log::warn!("the body {} holds gives no {what} allowance ({e}); its record answers", held.backend());
                None
            }
        }
    }

    /// The area of face `face_index` and the centroid of that area, from its exact surface and
    /// trim: solidcore's one integration of the area and its first moments
    /// ([`solidcore_ops::Body::face_centroid`]) at [`FACE_CENTROID_ACCURACY`]; no mesh. `None` for
    /// a mesh body, an index out of range or a face of no area. Where an Offset Plane from a face
    /// has its origin.
    ///
    /// # Errors
    ///
    /// [`KernelError::Failed`] for the kernel's failure (a face it cannot integrate).
    pub fn face_centroid(&self, face_index: usize) -> Result<Option<(f64, Vec3)>> {
        if let Some(found) = self.faces_measured.centroids.lock().ok().and_then(|kept| kept.get(face_index).copied().flatten()) {
            return Ok(Some(found));
        }
        let Some(form) = self.ops_body() else { return Ok(None) };
        let (body, order) = &*form;
        if face_index >= self.record.faces.len() {
            return Ok(None);
        }
        let found = guard("face centroid", || read_centroid(body.face_centroid(order, face_index, FACE_CENTROID_ACCURACY)))?;
        if let Some(c) = found {
            self.keep_centroid(face_index, c);
        }
        Ok(found)
    }

    /// [`Body::face_centroid`] of every face, in face order: those already kept, and the rest
    /// measured together ([`solidcore_ops::Body::face_centroids`]: side by side on the kernel's
    /// threads, each the same to the bit as measured alone) and kept. `None` for a face that call
    /// gave no answer for (it was stopped, or a face's measurement panicked): ask for it alone.
    fn face_centroids(&self, form: &OpsForm) -> Vec<Option<Result<Option<(f64, Vec3)>>>> {
        let (body, order) = &**form;
        let kept = self.faces_measured.centroids.lock().map(|kept| kept.clone()).unwrap_or_default();
        let mut found: Vec<_> = (0..self.record.faces.len()).map(|i| kept.get(i).copied().flatten().map(|c| Ok(Some(c)))).collect();
        let missing: Vec<usize> = found.iter().enumerate().filter(|(_, c)| c.is_none()).map(|(i, _)| i).collect();
        if missing.is_empty() {
            return found;
        }
        let Ok(measured) = body.face_centroids(order, &missing, FACE_CENTROID_ACCURACY) else { return found };
        for (index, measured) in missing.into_iter().zip(measured) {
            let measured = read_centroid(measured);
            if let Ok(Some(c)) = measured {
                self.keep_centroid(index, c);
            }
            if let Some(slot) = found.get_mut(index) {
                *slot = Some(measured);
            }
        }
        found
    }

    /// Keeps face `face_index`'s area and centroid for the next time it is asked for.
    fn keep_centroid(&self, face_index: usize, centroid: (f64, Vec3)) {
        if let Ok(mut kept) = self.faces_measured.centroids.lock() {
            if kept.len() <= face_index {
                kept.resize(face_index + 1, None);
            }
            if let Some(slot) = kept.get_mut(face_index) {
                *slot = Some(centroid);
            }
        }
    }

    /// The area of face `face_index` from its exact surface and trim (#22556): solidcore's
    /// boundary integral ([`solidcore_ops::Body::face_area`]), the measure the whole body's area
    /// uses, at [`FACE_AREA_ACCURACY`]; no mesh. `None` for a mesh body or an index out of range.
    /// Measured once per record and kept (#23681): List Faces asks for every face's area again
    /// on each call, and the integral costs far more than reading it back. A failure is not
    /// kept, so the next call measures again.
    ///
    /// A body another kernel holds is measured by that kernel
    /// ([`solidcraft_kernel_api::HeldBody::face_area`]), so no record of it is made. Only where
    /// that kernel gives no area does solidcore measure the body's record (a read counted by
    /// [`crate::record_reads`]), and the log says so, naming the kernel.
    ///
    /// # Errors
    ///
    /// [`KernelError::Failed`] for the kernel's failure (a face it cannot integrate).
    pub fn face_area(&self, face_index: usize) -> Result<Option<f64>> {
        self.face_area_by(face_index, |measure| measure())
    }

    /// [`Body::face_area`] for work whose answer nobody takes once it is told to stop, such as a
    /// measurement: one face can take very long to integrate, and this ends inside it (#46269).
    /// [`Body::face_area`] runs to its end, for callers that read a missing area as an answer.
    /// What a kernel holding the body measures runs to its end here too.
    ///
    /// # Errors
    ///
    /// As [`Body::face_area`], and [`KernelError::Stopped`] for work told to stop: not kept, so the
    /// next call measures again.
    pub fn face_area_until_stopped(&self, face_index: usize) -> Result<Option<f64>> {
        self.face_area_by(face_index, |measure| crate::watch::under_stop(measure))
    }

    /// Face `face_index`'s area, read back or measured with solidcore's integral run by `run`.
    fn face_area_by(
        &self,
        face_index: usize,
        run: impl FnOnce(&dyn Fn() -> solidcore_ops::Result<f64>) -> solidcore_ops::Result<f64>,
    ) -> Result<Option<f64>> {
        if let Some(area) = self.kept_face_area(face_index) {
            return Ok(Some(area));
        }
        let area = match self.held_area_of(face_index) {
            Some(given) => given,
            None => self.own_face_area(face_index, run)?,
        };
        if let Some(a) = area
            && let Ok(mut kept) = self.faces_measured.areas.lock()
        {
            if kept.len() <= face_index {
                kept.resize(face_index + 1, None);
            }
            if let Some(slot) = kept.get_mut(face_index) {
                *slot = Some(a);
            }
        }
        Ok(area)
    }

    /// Face `face_index`'s area as the kernel holding the body gives it: `Some(Some(area))`, or
    /// `Some(None)` past the body's faces. `None` when no other kernel holds the body, and when
    /// its kernel gives no area for the face (logged, naming the kernel): solidcore measures the
    /// record then ([`Body::own_face_area`]).
    fn held_area_of(&self, face_index: usize) -> Option<Option<f64>> {
        let backend = self.held_body()?.backend();
        if face_index >= self.face_count() {
            return Some(None);
        }
        match self.held_face_area(face_index, FACE_AREA_ACCURACY) {
            Some(Some(area)) => Some(Some(area)),
            _ => {
                log::info!("the kernel {backend} gives no area for face {face_index}; solidcore measures the body's record");
                None
            }
        }
    }

    /// solidcore's area of face `face_index` on its own form of the body (the record's, for a
    /// body another kernel holds): `None` for a mesh body or an index out of range.
    fn own_face_area(
        &self,
        face_index: usize,
        run: impl FnOnce(&dyn Fn() -> solidcore_ops::Result<f64>) -> solidcore_ops::Result<f64>,
    ) -> Result<Option<f64>> {
        let Some(form) = self.ops_body() else { return Ok(None) };
        let (body, order) = &*form;
        if face_index >= self.record.faces.len() {
            return Ok(None);
        }
        guard("face area", || match run(&|| body.face_area(order, face_index, FACE_AREA_ACCURACY)) {
            Ok(a) => Ok(Some(a)),
            Err(solidcore_ops::Error::Argument) => Ok(None),
            Err(e) if ops_stopped(&e) => Err(ops_failure("face area", e)),
            Err(e) => Err(KernelError::Failed(format!("face area: {e}"))),
        })
    }

    /// The exact area of face `face_index` that [`Body::face_area`] measured and kept, if it did.
    fn kept_face_area(&self, face_index: usize) -> Option<f64> {
        self.faces_measured.areas.lock().ok().and_then(|kept| kept.get(face_index).copied().flatten())
    }

    /// Whether [`Body::face_area`] has kept face `face_index`'s exact area (tests).
    #[doc(hidden)]
    pub fn has_kept_face_area(&self, face_index: usize) -> bool {
        self.kept_face_area(face_index).is_some()
    }

    /// The unit normal of face `face_index` at `point`, a point of that face (within the body's
    /// modelling tolerance): exact, from the face's own surface and trim
    /// ([`solidcore_ops::Body::face_normal_at_point`]), no mesh. It points out of the material,
    /// or for a face of a surface body to the side its surface faces. `None` for a point off
    /// the face, a mesh body, an index out of range or a point that is not finite.
    ///
    /// # Errors
    ///
    /// [`KernelError::Invalid`] where the face has no normal (a pole, an apex) or no side that
    /// faces out (material on both sides); [`KernelError::Failed`] for the kernel's failure.
    pub fn face_normal_at(&self, face_index: usize, point: Vec3) -> Result<Option<Vec3>> {
        // A body another kernel holds: its kernel's normal, its refusal where the face has none.
        let at = [point.x, point.y, point.z];
        if let Some(given) = self.held_face_result("face normal", face_index, None, |b, id| b.face_normal_at(id, at)) {
            return given.map(|n| n.map(Vec3::from));
        }
        let Some(form) = self.ops_body() else { return Ok(None) };
        let (body, order) = &*form;
        if face_index >= self.face_count() {
            return Ok(None);
        }
        match body.face_normal_at_point(order, face_index, [point.x, point.y, point.z]) {
            Ok(found) => Ok(found.map(|n| Vec3::from(n.value))),
            Err(solidcore_ops::Error::Argument) => Ok(None),
            Err(solidcore_ops::Error::Degenerate) => Err(KernelError::Invalid("the face has no normal at that point".into())),
            Err(solidcore_ops::Error::Unsupported(why)) => Err(KernelError::Invalid(format!("the face has no side that faces out: {why}"))),
            Err(e) => Err(KernelError::Failed(format!("face normal: {e}"))),
        }
    }

    /// Outward unit normals of faces at points, in `queries`'s order, under one lock and one
    /// rollback snapshot of the body ([`solidcore_ops::Body::face_normals_at_points`]).
    ///
    /// A query that is off its face, out of range, non-finite, or has no defined outward normal
    /// (a pole, apex, or material on both sides) yields `None` without aborting the batch.
    ///
    /// # Errors
    ///
    /// [`KernelError::Stopped`] when cancelled or out of fuel; [`KernelError::Failed`] for a
    /// kernel failure.
    pub fn face_normals_at(&self, queries: &[(usize, Vec3)]) -> Result<Vec<Option<Vec3>>> {
        if queries.is_empty() {
            return Ok(Vec::new());
        }
        if matches!(self.record, RecordCell::Held(_)) {
            let mut out = Vec::with_capacity(queries.len());
            for &(face_index, point) in queries {
                match self.face_normal_at(face_index, point) {
                    Ok(normal) => out.push(normal),
                    Err(e @ KernelError::Stopped(_)) => return Err(e),
                    Err(_) => out.push(None),
                }
            }
            return Ok(out);
        }
        let form = match self.ops_body_result("face normals", || KernelError::Invalid("face normals need an exact body".into())) {
            Ok(form) => form,
            Err(e @ KernelError::Stopped(_)) => return Err(e),
            Err(_) => return Ok(vec![None; queries.len()]),
        };
        let (body, order) = &*form;
        let face_count = self.face_count();
        let mut valid_indices = Vec::with_capacity(queries.len());
        let mut ops_queries = Vec::with_capacity(queries.len());
        for (i, &(face_index, point)) in queries.iter().enumerate() {
            if face_index < face_count && point.x.is_finite() && point.y.is_finite() && point.z.is_finite() {
                valid_indices.push(i);
                ops_queries.push((face_index, [point.x, point.y, point.z]));
            }
        }
        if ops_queries.is_empty() {
            return Ok(vec![None; queries.len()]);
        }
        let normals = body.face_normals_at_points(order, &ops_queries).map_err(|e| ops_failure("face normals", e))?;
        let mut out = vec![None; queries.len()];
        for (slot, normal) in valid_indices.into_iter().zip(normals) {
            if let Some(target) = out.get_mut(slot) {
                *target = normal.map(|n| Vec3::from(n.value));
            }
        }
        Ok(out)
    }

    /// The principal curvatures `[k1, k2]` (`k1 >= k2`, 1/mm) of face `face_index` at `point`, a
    /// point of that face (within the body's modelling tolerance), signed by the face's outward
    /// normal, the sense of [`Body::face_normal_at`]: positive where the surface bends away from
    /// that normal, round the material. A solid cylinder's side of radius `r` reads `[1/r, 0]`, a
    /// bore's `[0, -1/r]`, a plane `[0, 0]`, the inner side of a torus one of each sign. Exact,
    /// from the face's own surface ([`solidcore_ops::Body::face_principal_curvatures_at`]), no
    /// mesh. `None` for a point off the face, a mesh body, an index out of range, a point that is
    /// not finite, and where the kernel has none (a pole, an apex).
    ///
    /// # Errors
    ///
    /// [`KernelError::Invalid`] where the face has no side that faces out (material on both
    /// sides); [`KernelError::Failed`] for the kernel's failure.
    pub fn face_principal_curvatures_at(&self, face_index: usize, point: Vec3) -> Result<Option<[f64; 2]>> {
        let Some(form) = self.ops_body() else { return Ok(None) };
        let (body, order) = &*form;
        if face_index >= self.record.faces.len() {
            return Ok(None);
        }
        match body.face_principal_curvatures_at(order, face_index, [point.x, point.y, point.z]) {
            Ok(found) => Ok(found.map(|p| [p.k1, p.k2])),
            Err(solidcore_ops::Error::Argument) => Ok(None),
            Err(solidcore_ops::Error::Unsupported(why)) => Err(KernelError::Invalid(format!("the face has no side that faces out: {why}"))),
            Err(e) => Err(KernelError::Failed(format!("face curvature: {e}"))),
        }
    }

    /// Exact material classes, boundary face indices and outward normals for all points.
    /// The entire request, including optional face selection, uses one ops rollback scope
    /// and cached kernel face boxes; no per-point or per-face body snapshots, no mesh.
    pub fn classify_points_with_normals(
        &self,
        points: &[Vec3],
        face: Option<solidcraft_kernel_api::points::PointNormalFace>,
    ) -> Result<Vec<solidcraft_kernel_api::points::ClassifiedPoint>> {
        use solidcraft_kernel_api::points::{ClassifiedPoint, PointNormalFace, UnitNormal};
        let form = self.ops_body_result("point classification", || KernelError::Invalid("point classification needs an exact body".into()))?;
        let (body, order) = &*form;
        let points: Vec<[f64; 3]> = points.iter().copied().map(Into::into).collect();
        let face = face.map(|f| match f {
            PointNormalFace::Index(i) => solidcore_ops::PointNormalFace::Index(i),
            PointNormalFace::Point(p) => solidcore_ops::PointNormalFace::Point(p),
        });
        let class = |c: solidcore_ops::ClassifiedPoint| match c {
            solidcore_ops::ClassifiedPoint::Inside => ClassifiedPoint::Inside,
            solidcore_ops::ClassifiedPoint::Outside => ClassifiedPoint::Outside,
            solidcore_ops::ClassifiedPoint::On { face, normal } => {
                ClassifiedPoint::On { face, normal: UnitNormal { value: normal.value, bound: normal.bound } }
            }
        };
        // (under the job's stop token: a direct ops call has none of its own)
        let found = crate::watch::under_stop(|| body.classify_points_with_normals(order, &points, face));
        found.map(|v| v.into_iter().map(class).collect()).map_err(|e| match e {
            solidcore_ops::Error::Argument => {
                KernelError::Invalid("the point must lie on the selected face, or on an exact boundary face when face is omitted".into())
            }
            solidcore_ops::Error::Degenerate => KernelError::Invalid(
                "a point lies on the boundary where there is no single outward normal (the tip of a cone): ask for the classes alone".into(),
            ),
            e => ops_failure("classify points with normals", e),
        })
    }

    /// Where each of `points` lies against the body, in order, through one exact classification
    /// ([`solidcore_ops::Body::locate_points`]) at the tolerance
    /// [`Self::classify_points_with_normals`] uses. It reads no face and no normal, so a point at
    /// the tip of a cone has an answer too, and a region the kernel cannot tell the material of is
    /// named as that. The first point it cannot place fails them all; a stop comes before every
    /// other failure.
    pub fn locate_points(&self, points: &[Vec3]) -> Result<Vec<solidcraft_kernel_api::points::PointLocation>> {
        const WHAT: &str = "locate points";
        for &p in points {
            finite_point(p)?;
        }
        let form = self.ops_body_result(WHAT, || KernelError::Invalid("point classification needs an exact body".into()))?;
        let points: Vec<[f64; 3]> = points.iter().copied().map(Into::into).collect();
        // (under the job's stop token, as with normals)
        let found = crate::watch::under_stop(|| form.0.locate_points(&points)).map_err(|e| ops_failure(WHAT, e))?;
        if let Some(Err(stop)) = found.iter().find(|l| l.as_ref().is_err_and(ops_stopped)) {
            return Err(KernelError::Stopped(format!("{WHAT}: {stop}")));
        }
        found.into_iter().map(|l| l.map(point_location).map_err(|e| ops_failure(WHAT, e))).collect()
    }

    /// Which sides of the plane through `p` with normal `normal` immediately enter material of
    /// `self`: `negative` for `-normal`, `positive` for `+normal`
    /// ([`solidcore_ops::Body::material_sides_at`]). Decided on exact B-rep classification and
    /// outward face normals (no display mesh); a mesh body's triangles are its exact shape and
    /// are probed via [`Self::classify_point`].
    pub fn material_sides_at(&self, p: Vec3, normal: Vec3) -> Result<crate::MaterialSides> {
        if !p.is_finite() || !normal.is_finite() {
            return Ok(crate::MaterialSides::default());
        }
        if self.is_mesh() {
            let Some(unit) = solidcore_ops::unit_direction([normal.x, normal.y, normal.z]) else {
                return Ok(crate::MaterialSides::default());
            };
            let step = (self.size() * 1e-5).max(self.record.tolerance * 4.0).max(1e-5);
            let in_dir = |s: f64| {
                solidcore_ops::point_along_line([p.x, p.y, p.z], unit, s)
                    .map(|q| Vec3::new(q[0], q[1], q[2]))
                    .is_some_and(|q| matches!(self.classify_point(q), Ok(PointClass::Inside)))
            };
            return Ok(crate::MaterialSides { negative: in_dir(-step), positive: in_dir(step) });
        }
        // A body another kernel holds: its kernel's sides, before its record is made.
        if let Some(sides) = self.held_answer(|h| h.material_sides_at([p.x, p.y, p.z], [normal.x, normal.y, normal.z])) {
            return sides.map_err(KernelError::from);
        }
        let Some(form) = self.ops_body() else { return Ok(crate::MaterialSides::default()) };
        let (ops, order) = &*form;
        match ops.material_sides_at(order, [p.x, p.y, p.z], [normal.x, normal.y, normal.z]) {
            Ok(sides) => Ok(crate::MaterialSides { negative: sides.negative, positive: sides.positive }),
            Err(solidcore_ops::Error::Argument) => Ok(crate::MaterialSides::default()),
            Err(e) => Err(KernelError::Failed(format!("material sides: {e}"))),
        }
    }

    /// Where the line through `through` along `direction` meets face `face_index`, of its
    /// meetings the nearest `through` on either side, decided exactly on the face's surface and
    /// trim ([`solidcore_ops::Body::face_line_hits`]), no mesh. Meetings as near as each other
    /// within a hair of the body's size (1e-9 of it, at least 1e-9) are a tie, which goes to the
    /// one furthest along `direction`: ahead of `through` rather than behind it (a line through a
    /// cylinder's axis meets its side ahead). A mesh body's triangles are its exact shape (its one
    /// face; an exact tie goes ahead there too). `None` where the line misses the face or only
    /// runs along it, for an index out of range and a line that is not usable; `Err` for the
    /// kernel's failure.
    pub fn face_line_hit(&self, face_index: usize, through: Vec3, direction: Vec3) -> Result<Option<Vec3>> {
        let (through_a, direction_a) = ([through.x, through.y, through.z], [direction.x, direction.y, direction.z]);
        if let Some(m) = &self.mesh {
            let Some(unit) = solidcore_ops::unit_direction(direction_a).filter(|_| through_a.iter().all(|x| x.is_finite())) else { return Ok(None) };
            if face_index != 0 {
                return Ok(None);
            }
            let d = Vec3::new(unit[0], unit[1], unit[2]);
            let ahead = crate::meshbody::mesh_ray(m, through, d).map(|(t, _)| t);
            let behind = crate::meshbody::mesh_ray(m, through, d * -1.0).map(|(t, _)| t);
            return Ok(solidcore_ops::nearer_line_meeting(ahead, behind)
                .and_then(|t| solidcore_ops::point_along_line(through_a, unit, t))
                .map(|p| Vec3::new(p[0], p[1], p[2])));
        }
        // A body another kernel holds: its kernel's meeting, so no record of it is made.
        if let Some(hit) = self.held_face_answer("line meets face", face_index, None, |b, id| b.face_line_hit(id, through_a, direction_a)) {
            return Ok(hit.map(|p| Vec3::new(p[0], p[1], p[2])));
        }
        if face_index >= self.face_count() {
            return Ok(None);
        }
        let form = self.ops_body_result("line meets face", || KernelError::Failed("line meets face: exact face form unavailable".into()))?;
        let (body, order) = &*form;
        let tie = (self.size() * 1e-9).max(1e-9);
        match body.face_line_nearest(order, face_index, through_a, direction_a, tie) {
            Ok(hit) => Ok(hit.map(|p| Vec3::new(p[0], p[1], p[2]))),
            Err(solidcore_ops::Error::Argument) => Ok(None),
            Err(e) => Err(KernelError::Failed(format!("line meets face: {e}"))),
        }
    }

    /// How far `q` lies from `p` measured across a surface whose nearest point to `p` is `foot`
    /// ([`solidcore_ops::distance_across_surface`]).
    #[must_use]
    pub fn distance_across_surface(p: Vec3, foot: Vec3, q: Vec3) -> f64 {
        solidcore_ops::distance_across_surface([p.x, p.y, p.z], [foot.x, foot.y, foot.z], [q.x, q.y, q.z]).unwrap_or(f64::INFINITY)
    }

    /// Where face `face_index` lies along `direction` when it is a plane square to it: its level
    /// from `origin` and the face's own tolerance ([`solidcore_ops::Body::face_square_level`]),
    /// exact, no mesh. `None` for a face that is not, a mesh body, an index out of range or a
    /// direction or origin that is not usable; `Err` for the kernel's failure.
    pub fn face_square_level(&self, face_index: usize, direction: Vec3, origin: Vec3) -> Result<Option<solidcraft_kernel_api::SquareFaceLevel>> {
        // A body another kernel holds: its kernel's answer, so no record of it is made.
        let (d, o) = ([direction.x, direction.y, direction.z], [origin.x, origin.y, origin.z]);
        if let Some(found) = self.held_face_answer("face square level", face_index, None, |b, id| b.face_square_level(id, d, o)) {
            return Ok(found);
        }
        let Some(form) = self.ops_body() else { return Ok(None) };
        let (body, order) = &*form;
        if face_index >= self.face_count() {
            return Ok(None);
        }
        match body.face_square_level(order, face_index, d, o) {
            Ok(found) => Ok(found.map(|f| solidcraft_kernel_api::SquareFaceLevel { level: f.level, tolerance: f.tolerance })),
            Err(solidcore_ops::Error::Argument) => Ok(None),
            Err(e) => Err(KernelError::Failed(format!("face square level: {e}"))),
        }
    }

    /// A proved interval `[lo, hi]` (radians, within `0..=pi`) of the angle between `direction`
    /// and face `face_index`'s outward normal at every point of the face
    /// ([`solidcore_ops::Body::face_normal_angle_interval`]; planes, cylinders, cones, spheres and
    /// ring tori for now). An upper end below a quarter turn makes the face's projection along
    /// `direction` a local diffeomorphism, not a one-to-one one. `None` where nothing is proved,
    /// for a mesh body, an index out of range or a direction that is zero or not finite; `Err`
    /// for the kernel's failure (a face with material on both sides).
    pub fn face_normal_angle_interval(&self, face_index: usize, direction: Vec3) -> Result<Option<[f64; 2]>> {
        let Some(form) = self.ops_body() else { return Ok(None) };
        let (body, order) = &*form;
        if face_index >= self.record.faces.len() {
            return Ok(None);
        }
        match body.face_normal_angle_interval(order, face_index, [direction.x, direction.y, direction.z]) {
            Ok(interval) => Ok(interval),
            Err(solidcore_ops::Error::Argument) => Ok(None),
            Err(e) => Err(KernelError::Failed(format!("face normal angle: {e}"))),
        }
    }

    /// [`Body::face_normal_angle_interval`] that also bounds a round that runs a whole turn (a
    /// face on a ring torus, by its heights over the torus's major circle:
    /// [`solidcore_ops::Body::face_normal_angle_interval_on_rounds`]). For the overhang report
    /// (#31821); the other is left as it was for what else reads it.
    pub fn face_normal_angle_interval_on_rounds(&self, face_index: usize, direction: Vec3) -> Result<Option<[f64; 2]>> {
        let Some(form) = self.ops_body() else { return Ok(None) };
        let (body, order) = &*form;
        if face_index >= self.record.faces.len() {
            return Ok(None);
        }
        match body.face_normal_angle_interval_on_rounds(order, face_index, [direction.x, direction.y, direction.z]) {
            Ok(interval) => Ok(interval),
            Err(solidcore_ops::Error::Argument) => Ok(None),
            Err(e) => Err(KernelError::Failed(format!("face normal angle: {e}"))),
        }
    }

    /// Read the surface and trims of one B-rep face while holding the body once. Inside the
    /// callback, use the supplied face for queries without reentering the kernel.
    /// Returns `None` for mesh bodies, missing faces, and faces without an outward use.
    pub fn with_trimmed_face<R>(&self, face: usize, measure: impl FnOnce(&mut dyn solidcraft_kernel_api::TrimmedFace) -> R) -> Result<Option<R>> {
        if self.is_mesh() || face >= self.face_count() {
            return Ok(None);
        }
        let form = self.exact_form("trimmed face")?;
        let (body, order) = &*form;
        guard("trimmed face", || {
            body.with_trimmed_face(order, face, |trimmed| measure(&mut TrimmedFace(trimmed))).map_err(|e| ops_failure("trimmed face", e))
        })
    }

    /// The body's exact form for `what`, which a mesh body and a record the kernel refuses have
    /// none of.
    fn exact_form(&self, what: &str) -> Result<OpsForm> {
        self.ops_body_result(what, || KernelError::Failed(format!("{what}: exact face form unavailable")))
    }

    /// Every point where the ray from `origin` along `direction` meets a face, nearest first, a
    /// tie (one point, one distance: a ray through an edge) in record face order
    /// ([`solidcore_ops::Body::face_hits_by_ray`]): exact, no mesh. A face the ray crosses twice
    /// gives two hits. Empty where the ray meets no face.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for a coordinate that is not finite or a direction of no length;
    /// [`KernelError::Failed`] for a mesh body and the kernel's failure.
    pub fn face_hits_by_ray(&self, origin: [f64; 3], direction: [f64; 3]) -> Result<Vec<solidcraft_kernel_api::FaceHit>> {
        QueriesOf::new(self).face_hits_by_ray(origin, direction)
    }

    /// Many rays and points asked of this body in a row, each as [`Body::face_hits_by_ray`] and
    /// [`Body::classify_point`] answer it.
    pub fn queries(&self) -> Box<dyn solidcraft_kernel_api::BodyQueries + '_> {
        Box::new(QueriesOf::new(self))
    }

    /// The faces among `among` flush with face `face`: one plane, their outward sides the same way
    /// round, with or without an edge between them ([`solidcore_ops::Body::faces_flush_with`]):
    /// the pieces of a plate's face a notch or slot splits apart (#24180 W19).
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for an index past the faces; [`KernelError::Failed`] for a mesh
    /// body and the kernel's failure.
    pub fn faces_flush_with(&self, face: usize, among: &[usize]) -> Result<Vec<usize>> {
        let form = self.exact_form("flush faces")?;
        let (body, order) = &*form;
        body.faces_flush_with(order, face, among).map_err(|e| ops_failure("flush faces", e))
    }

    /// Each face against the faces of the body's other solids, in face order
    /// ([`solidcore_ops::Body::touching_faces`]). `None` where a face lies between two solids or
    /// bounds none.
    ///
    /// # Errors
    /// [`KernelError::Failed`] for a mesh body and the kernel's failure.
    pub fn touching_faces(&self) -> Result<Option<Vec<solidcraft_kernel_api::TouchingFace>>> {
        let form = self.exact_form("faces of touching solids")?;
        let (body, order) = &*form;
        let found = body.touching_faces(order).map_err(|e| ops_failure("faces of touching solids", e))?;
        let face = |t: solidcore_ops::TouchingFace| solidcraft_kernel_api::TouchingFace { free: t.free, point: t.point, touched: t.touched };
        Ok(found.map(|faces| faces.into_iter().map(face).collect()))
    }

    /// The outward unit normal of face `face` when it is flat, with its proved bound
    /// ([`solidcore_ops::Body::face_plane_normal`]); `None` for a face that is not flat.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for an index past the faces; [`KernelError::Failed`] for a mesh
    /// body, a face with no side facing out and the kernel's failure.
    pub fn face_plane_normal(&self, face: usize) -> Result<Option<solidcraft_kernel_api::UnitNormal>> {
        let form = self.exact_form("flat face normal")?;
        let (body, order) = &*form;
        let n = body.face_plane_normal(order, face).map_err(|e| ops_failure("flat face normal", e))?;
        Ok(n.map(|n| solidcraft_kernel_api::UnitNormal { value: n.value, bound: n.bound }))
    }

    /// Side edge midpoints and radius for a full round, given the two
    /// (wall, edge) pairs and end caps in record order.
    ///
    /// # Errors
    /// A mesh, invalid indices or failure to query the exact body.
    pub fn full_round_section(&self, walls: [(usize, usize); 2], caps: [usize; 2]) -> Result<Option<([Vec3; 2], f64)>> {
        let [a, b] = walls;
        let side = |(face, edge)| self.edge_line(edge).map(|line| (face, edge, line.direction.into()));
        let (Some(first), Some(second)) = (side(a), side(b)) else { return Ok(None) };
        let form = self.exact_form("full round")?;
        let (body, order) = &*form;
        let section = body.full_round_section(order, [first, second], caps).map_err(|e| ops_failure("full round", e))?;
        Ok(section.map(|s| (s.points.map(Vec3::from), s.radius)))
    }

    /// The rim of faces `faces`: the edges with a face of the set on one side only, in record
    /// order ([`solidcore_ops::Body::rim_edges`]). Empty when the faces close up on their own.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for an index past the faces; [`KernelError::Failed`] for a mesh
    /// body, a face with material on both sides and the kernel's failure.
    pub fn rim_edges(&self, faces: &[usize]) -> Result<Vec<usize>> {
        let form = self.exact_form("rim edges")?;
        let (body, order) = &*form;
        body.rim_edges(order, faces).map_err(|e| ops_failure("rim edges", e))
    }

    /// How far face `face` strays across the direction `direction`, when the kernel proves a
    /// bound ([`solidcore_ops::Body::face_straying`]): within the zone tolerance the face runs
    /// straight along it. `None` where no bound is proved.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for an index past the faces or a direction that is not finite;
    /// [`KernelError::Failed`] for a mesh body and the kernel's failure.
    pub fn face_straying(&self, face: usize, direction: [f64; 3]) -> Result<Option<f64>> {
        let form = self.exact_form("face straying")?;
        let (body, order) = &*form;
        body.face_straying(order, face, direction).map_err(|e| ops_failure("face straying", e))
    }

    /// The walls among record faces `faces`: each pair whose boxes come within the largest
    /// thickness and that holds a face of `any_of` (any pair, for none), read by the kernel at a grid of points of both faces (the ball that touches both
    /// faces at each), with whether one face is the other's offset
    /// ([`solidcore_ops::offset_wall::offset_walls`]).
    ///
    /// # Errors
    /// [`KernelError::Failed`] for a mesh body, an index past the faces or one listed twice,
    /// limits the kernel refuses, and the kernel's failure.
    pub fn offset_walls(
        &self,
        faces: &[usize],
        any_of: &[usize],
        limits: &solidcraft_kernel_api::WallLimits,
    ) -> Result<Vec<solidcraft_kernel_api::OffsetWall>> {
        use solidcore_ops::offset_wall as ow;
        use solidcraft_kernel_api::{OffsetWall, WallRelation, WallSide};
        let form = self.exact_form("walls between faces")?;
        let (body, order) = &*form;
        let limits = ow::WallLimits {
            min_thickness: limits.min_thickness,
            max_thickness: limits.max_thickness,
            max_draft_degrees: limits.max_draft_degrees,
            slack: limits.slack,
            tolerance: limits.tolerance,
            tolerance_share: limits.tolerance_share,
        };
        // under this work's stop, so a cancel reaches the pass
        let walls =
            crate::watch::under_stop(|| ow::offset_walls(body, order, faces, any_of, &limits)).map_err(|e| ops_failure("walls between faces", e))?;
        let side = |s: &ow::WallSide| WallSide {
            interior: s.interior,
            met: s.met,
            missed: s.missed,
            off: s.off,
            steep: s.steep,
            too_thin: s.too_thin,
            too_thick: s.too_thick,
            edges: s.edges,
            edges_met: s.edges_met,
            draft_degrees: s.draft_degrees,
        };
        Ok(walls
            .into_iter()
            .map(|w| {
                let [first, second] = &w.sides;
                OffsetWall {
                    faces: w.faces,
                    sides: [side(first), side(second)],
                    thickness: w.thickness,
                    nearest: w.nearest,
                    blocked: w.blocked,
                    unproved_balls: w.unproved_balls,
                    inside: w.inside,
                    holes: w.holes,
                    field: w.field,
                    tolerance: w.tolerance,
                    relation: match w.relation {
                        ow::WallRelation::Exact { thickness, bound } => WallRelation::Exact { thickness, bound },
                        ow::WallRelation::Certified { thickness, bound } => WallRelation::Certified { thickness, bound },
                        ow::WallRelation::Unproved => WallRelation::Unproved,
                    },
                    refused: w.refused,
                }
            })
            .collect())
    }

    /// How far record face `sheet_face` of `sheet`, made as record face `face` of this body offset
    /// by `depth` into its material, lies from that exact offset, proved within `budget` (mm):
    /// `None` where it is not proved ([`solidcore_ops::offset_wall::offset_sheet_bound`]).
    ///
    /// # Errors
    /// [`KernelError::Failed`] for a mesh body, an index past the faces, a `depth` or `budget`
    /// that is not finite and positive, and the kernel's failure.
    pub fn offset_sheet_bound(&self, face: usize, sheet: &Body, sheet_face: usize, depth: f64, budget: f64) -> Result<Option<f64>> {
        let what = "a sheet's distance from its offset";
        let (form, made) = (self.exact_form(what)?, sheet.exact_form(what)?);
        let ((body, order), (sheet, sheet_order)) = (&*form, &*made);
        crate::watch::under_stop(|| solidcore_ops::offset_wall::offset_sheet_bound(body, order, face, sheet, sheet_order, sheet_face, depth, budget))
            .map_err(|e| ops_failure(what, e))
    }

    /// The whole surface halfway through the analytic wall `thickness` thick whose record face
    /// `face` holds (near) `inside`, as a new surface body, and the point halfway across from
    /// `inside` ([`solidcore_ops::offset_wall::mid_surface`]): the concentric sphere, the coaxial
    /// cone of the same half-angle (over the faces `span`, a thickness past them each way), or the
    /// torus of the same ring. `None` for a face that is not a sphere, cone or torus.
    ///
    /// # Errors
    /// [`KernelError::Failed`] for a mesh body, an index past the faces, a thickness or point the
    /// kernel refuses, and the kernel's failure; [`KernelError::Stopped`] for work that was
    /// stopped.
    pub fn offset_mid_surface(&self, face: usize, span: &[usize], inside: [f64; 3], thickness: f64) -> Result<Option<(Body, [f64; 3])>> {
        let what = "the surface halfway through a wall";
        let form = self.exact_form(what)?;
        let (body, order) = &*form;
        let made = crate::watch::under_stop(|| solidcore_ops::offset_wall::mid_surface(body, order, face, span, inside, thickness))
            .map_err(|e| ops_failure(what, e))?;
        let Some((sheet, mid)) = made else { return Ok(None) };
        let (record, _) = sheet.to_record().map_err(|e| ops_failure(what, e))?;
        Ok(Some((Body::from_record(record)?, mid)))
    }

    /// Whether every one of `points` lies in the wall `thickness` thick between record faces
    /// `faces`, within `slack`: its distances to the two faces' surfaces add up to no more than
    /// `thickness + slack` ([`solidcore_ops::offset_wall::offset_wall_holds`]).
    ///
    /// # Errors
    /// [`KernelError::Failed`] for a mesh body, an index past the faces, a thickness or slack the
    /// kernel refuses, and the kernel's failure.
    pub fn offset_wall_holds(&self, faces: [usize; 2], thickness: f64, points: &[[f64; 3]], slack: f64) -> Result<bool> {
        let form = self.exact_form("points in a wall")?;
        let (body, order) = &*form;
        crate::watch::under_stop(|| solidcore_ops::offset_wall::offset_wall_holds(body, order, faces, thickness, points, slack))
            .map_err(|e| ops_failure("points in a wall", e))
    }

    /// The half width of face `face`'s plane band for the zone tolerance `zone`
    /// ([`solidcore_ops::Body::face_run`]): a unit direction `d` with `|n · d|` within it, `n` the
    /// plane's unit normal, is one the face runs straight along within the zone. `None` for a face
    /// the kernel gives no plane band.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for an index past the faces; [`KernelError::Failed`] for a mesh
    /// body and the kernel's failure.
    pub fn face_plane_band(&self, face: usize, zone: f64) -> Result<Option<f64>> {
        let form = self.exact_form("face plane band")?;
        let (body, order) = &*form;
        match body.face_run(order, face, zone).map_err(|e| ops_failure("face plane band", e))? {
            solidcore_ops::measure::FaceRun::Plane { slope, .. } => Ok(Some(slope)),
            _ => Ok(None),
        }
    }

    /// The unit direction into face `face` from the middle of its edge `edge`, square to the edge
    /// in the face's tangent plane ([`solidcore_ops::Body::edge_inward`]): which side is into
    /// the face comes from its loop, so a face that is not convex is read as a convex one is.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for an index past the edges or faces, or an edge that does not
    /// bound the face; [`KernelError::Failed`] for a mesh body, a seam of the face and the
    /// kernel's failure.
    pub fn edge_inward(&self, edge: usize, face: usize) -> Result<[f64; 3]> {
        let form = self.exact_form("direction into a face")?;
        let (body, order) = &*form;
        body.edge_inward(order, edge, face).map_err(|e| ops_failure("direction into a face", e))
    }

    /// The largest normal angle and curvature jump along each seam between two faces, at
    /// `stations` even steps of its curve's parameter, its ends included, as solidcore measures
    /// them ([`solidcore_ops::Body::continuity_report`] on every such edge, between the faces'
    /// outward uses), with its verdicts at [`crate::ContinuityTolerances::default`]: whether the
    /// stations are within the angle and curvature ([`SeamExtreme::smooth_at_stations`]), and
    /// whether the kernel proves the normals part by more than the angle somewhere along the seam. Seams with no station measured are listed apart, in record
    /// indices.
    ///
    /// # Errors
    /// [`KernelError::TooLarge`] for a body with more edges than Inspect Continuity measures;
    /// [`KernelError::Failed`] for a mesh body, a station count outside
    /// [`solidcore_ops::continuity::MIN_STATIONS`]..=[`solidcore_ops::continuity::MAX_STATIONS`],
    /// a face with material on both sides and the kernel's failure.
    pub fn seam_extremes(&self, stations: usize) -> Result<SeamExtremes> {
        const WHAT: &str = "seam continuity";
        if self.record.edges.len() > crate::continuity::MAX_EDGES {
            return Err(KernelError::TooLarge(format!("{WHAT}: the body has more than {} edges", crate::continuity::MAX_EDGES)));
        }
        let form = self.exact_form(WHAT)?;
        let (body, order) = &*form;
        let defaults = crate::ContinuityTolerances::default();
        let tolerances = solidcore_ops::continuity::ContinuityTolerances {
            gap_mm: defaults.gap_mm,
            angle_rad: defaults.angle_deg.to_radians(),
            curvature_per_mm: defaults.curvature_per_mm,
            curvature_change_per_mm2: defaults.curvature_change_per_mm2,
            curvature_change_rate_per_mm3: defaults.curvature_change_rate_per_mm3,
        };
        let report = body.continuity_report(order, &[], stations, tolerances).map_err(|e| ops_failure(WHAT, e))?;
        let mut out = SeamExtremes { seams: Vec::with_capacity(report.seams.len()), unmeasured: report.unmeasured };
        for seam in &report.seams {
            match seam_extreme(seam, &tolerances) {
                Some(extreme) => out.seams.push(extreme),
                None => out.unmeasured.push(seam.edge),
            }
        }
        Ok(out)
    }

    /// The body's straight edges with exactly two planar faces, in record indices, for
    /// [`Body::edges_on_faces`] on another body and for [`crate::flush_edges`]
    /// ([`solidcore_ops::Body::side_edges`]). The body is only read.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for a `tol` that is not finite and positive; [`KernelError::Failed`]
    /// for a mesh body and the kernel's failure.
    pub fn side_edges(&self, tol: f64) -> Result<SideEdges> {
        let form = self.exact_form("straight edges")?;
        let (body, order) = &*form;
        body.side_edges(order, tol).map_err(|e| ops_failure("straight edges", e))
    }

    /// Another body's straight edges (from [`Body::side_edges`]) lying on this body's planar faces
    /// within `reach` at both ends of the stretch over the face, in an open inside corner
    /// ([`solidcore_ops::Body::edges_on_faces`]). This body is only read.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for a `reach` that is not finite and at least 0 or a `tol` that is
    /// not finite and positive; [`KernelError::Failed`] for a mesh body and the kernel's failure.
    pub fn edges_on_faces(&self, edges: &SideEdges, reach: f64, tol: f64) -> Result<Vec<EdgeOnFace>> {
        let form = self.exact_form("edges on faces")?;
        let (body, order) = &*form;
        body.edges_on_faces(order, edges, reach, tol).map_err(|e| ops_failure("edges on faces", e))
    }

    /// The stretches of another body's contact `run` (from [`Body::edges_on_faces`] or
    /// [`crate::flush_edges`], or a stretch of one this gave) that this body leaves open beside
    /// it, `gap` and `air` that contact's own ([`solidcore_ops::Body::open_stretches`]): where this
    /// body does not stand on it, with the gap at each stretch's ends. This body is only read.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for a `tol` that is not finite and positive or a coordinate or gap
    /// that is not finite; [`KernelError::Failed`] for a mesh body and the kernel's failure.
    pub fn open_stretches(&self, run: [[f64; 3]; 2], gap: [f64; 2], air: [f64; 3], tol: f64) -> Result<Vec<OpenStretch>> {
        let form = self.exact_form("open stretches")?;
        let (body, _) = &*form;
        let open = body.open_stretches(run, gap, air, tol).map_err(|e| ops_failure("open stretches", e))?;
        Ok(open.into_iter().map(open_stretch).collect())
    }

    /// Every contact between this body and `other` within `reach`, this body as body 0
    /// ([`solidcore_ops::edge_contacts::contacts`]): inside corners first (this body's edges on
    /// `other`'s faces, then `other`'s on this body's), then flush edges, a corner found from an
    /// edge of each given once. Both bodies are only read.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for a `reach` that is not finite and at least 0 or a `tol` that is
    /// not finite and positive; [`KernelError::Failed`] for a mesh body and the kernel's failure.
    pub fn contacts_with(&self, other: &Body, reach: f64, tol: f64) -> Result<Vec<Contact>> {
        const WHAT: &str = "contacts";
        let (a, b) = (self.exact_form(WHAT)?, other.exact_form(WHAT)?);
        let found = solidcore_ops::edge_contacts::contacts((&a.0, &a.1), (&b.0, &b.1), reach, tol).map_err(|e| ops_failure(WHAT, e))?;
        Ok(found.into_iter().map(contact).collect())
    }

    /// The closest points of `p` and faces `faces` (as trimmed) and edges `edges` (over their
    /// intervals), by the kernel's minimum-distance solve on the exact geometry
    /// ([`solidcore_ops::Body::closest_to_point`]). `None` where the solve finds no points.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for an index past the faces or edges or a point that is not
    /// finite; [`KernelError::Failed`] for a mesh body and the kernel's failure.
    pub fn closest_to_point(&self, faces: &[usize], edges: &[usize], p: [f64; 3]) -> Result<Option<solidcraft_kernel_api::MembersClosest>> {
        let form = self.exact_form("closest to a point")?;
        let (body, order) = &*form;
        let c = body.closest_to_point(order, faces, edges, p).map_err(|e| ops_failure("closest to a point", e))?;
        Ok(c.map(members_closest))
    }

    /// [`Body::closest_to_point`] of each of `points` against faces `faces`, in order, in one
    /// kernel call ([`solidcore_ops::Body::closest_to_points`]): the faces' shape and the solve's
    /// search structures are made once for all the points, where a call a point makes them again
    /// each time. `None` for a point the solve finds no points for or fails on alone. Stops with
    /// the work over this thread: a stop is the call's error, never a point's `None`.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for an index past the faces or a point that is not finite;
    /// [`KernelError::Failed`] for a mesh body, the kernel's failure and a stop.
    pub fn closest_to_points(&self, faces: &[usize], points: &[[f64; 3]]) -> Result<Vec<Option<solidcraft_kernel_api::MembersClosest>>> {
        let form = self.exact_form("closest to points")?;
        let (body, order) = &*form;
        let found = crate::watch::under_stop(|| body.closest_to_points(order, faces, points)).map_err(|e| ops_failure("closest to points", e))?;
        Ok(found.into_iter().map(|c| c.map(members_closest)).collect())
    }

    /// [`Body::closest_to_point`] of each pair of `pairs`, its point against its one face, in
    /// order, in one kernel call ([`solidcore_ops::Body::closest_on_faces`]): the search
    /// structures over the whole body are made once, not once a face. `None` and stops as in
    /// [`Body::closest_to_points`].
    ///
    /// # Errors
    /// As [`Body::closest_to_points`].
    pub fn closest_on_faces(&self, pairs: &[(usize, [f64; 3])]) -> Result<Vec<Option<solidcraft_kernel_api::MembersClosest>>> {
        let form = self.exact_form("closest on faces")?;
        let (body, order) = &*form;
        let found = crate::watch::under_stop(|| body.closest_on_faces(order, pairs)).map_err(|e| ops_failure("closest on faces", e))?;
        Ok(found.into_iter().map(|c| c.map(members_closest)).collect())
    }

    /// What the face of each of `balls` is like in it: its normal, how far its borders are and how
    /// much its normal turns there ([`solidcore_ops::Body::faces_in_balls`]).
    ///
    /// # Errors
    /// [`KernelError::Failed`] for a mesh body, a face it does not have or numbers that are none;
    /// the kernel's failure reading a face, and a stop.
    pub fn faces_in_balls(&self, balls: &[solidcore_ops::measure::FaceBall]) -> Result<Vec<Option<solidcore_ops::measure::FaceInBall>>> {
        let form = self.exact_form("faces in balls")?;
        let (body, order) = &*form;
        crate::watch::under_stop(|| body.faces_in_balls(order, balls)).map_err(|e| ops_failure("faces in balls", e))
    }

    /// The point of each pair's face nearest the pair's point ([`Body::closest_on_faces`]) with the
    /// face's outward unit normal there ([`solidcore_ops::Body::face_normals_at_points`]), in order:
    /// two kernel calls, each reading the whole body once, however many pairs. No normal where the
    /// face has none, which [`Body::face_normal_at`] refuses. A body another kernel holds answers a
    /// pair at a time itself, so no record is made.
    ///
    /// # Errors
    /// As [`Body::closest_to_points`].
    pub fn closest_on_faces_with_normals(&self, pairs: &[(usize, Vec3)]) -> Result<Vec<Option<(Vec3, Option<Vec3>)>>> {
        if self.held_body().is_some() {
            let one = |&(face, p): &(usize, Vec3)| {
                let at = crate::point_closest(p, self, crate::Members::Faces(&[face])).ok()??.to;
                Some((at, self.face_normal_at(face, at).ok().flatten()))
            };
            return Ok(pairs.iter().map(one).collect());
        }
        let asked: Vec<(usize, [f64; 3])> = pairs.iter().map(|&(face, p)| (face, p.into())).collect();
        let closest = self.closest_on_faces(&asked)?;
        let found: Vec<_> = pairs.iter().zip(&closest).filter_map(|((face, _), c)| c.map(|c| (*face, c.to))).collect();
        let form = self.exact_form("face normals")?;
        let (body, order) = &*form;
        let normals = crate::watch::under_stop(|| body.face_normals_at_points(order, &found)).map_err(|e| ops_failure("face normals", e))?;
        let mut normals = normals.into_iter();
        Ok(closest.into_iter().map(|c| c.map(|c| (c.to.into(), normals.next().flatten().map(|n| n.value.into())))).collect())
    }

    /// Whether the evaluated Form over `faces` of `cage` keeps an offset from this body, proved for
    /// every point of it ([`solidcore_ops::Body::form_clearance`]). Stops with the work over this
    /// thread.
    ///
    /// # Errors
    /// [`KernelError::Failed`] for a mesh body, a cage or distances the kernel refuses, and a stop.
    pub fn form_clearance(
        &self,
        cage: &form_clearance::FormCage,
        faces: &[usize],
        want: form_clearance::Want,
        looks: &mut usize,
    ) -> Result<form_clearance::Clearance> {
        let form = self.exact_form("Form clearance")?;
        crate::watch::under_stop(|| form.0.form_clearance(cage, faces, want, looks)).map_err(|e| ops_failure("Form clearance", e))
    }

    /// The smallest raises a search finds that bring the evaluated Form to an offset from this
    /// body ([`solidcore_ops::Body::form_raises`]). Stops with the work over this thread.
    ///
    /// # Errors
    /// As [`Body::form_clearance`].
    pub fn form_raises(
        &self,
        cage: &form_clearance::FormCage,
        faces: &[usize],
        want: form_clearance::Want,
        raises: &[Vec<(usize, Vec3)>],
        cap: f64,
        looks: &mut usize,
    ) -> Result<form_clearance::Raises> {
        let form = self.exact_form("Form raises")?;
        crate::watch::under_stop(|| form.0.form_raises(cage, faces, want, raises, cap, looks)).map_err(|e| ops_failure("Form raises", e))
    }

    /// The nearest points of face `face` of this body and face `other_face` of `other` held to
    /// the plane through `origin` square to `along` (a section across a path at `origin`), and
    /// their distance: each face's exact nearest point slid along the face back into that plane,
    /// by turns until the distance stops shrinking by more than `tol`
    /// ([`solidcore_ops::section_nearest::faces_nearest_in_section`]). A face sloping along
    /// `along` does not draw the points out of the plane, as [`Body::closest_to_point`]'s would.
    /// A face that does not reach the plane, and a distance not settled to `tol`, are said so
    /// ([`SectionNearest`]), never reported as a distance.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for an index past either body's faces, an `origin` or `along`
    /// that is not finite, a zero `along`, a `tol` that is not finite and positive, and a face
    /// with no normal at a point (a pole, an apex) or no side that faces out, as
    /// [`Body::face_normal_at`] gives them; [`KernelError::Failed`] for a mesh body and the
    /// kernel's failure.
    pub fn nearest_in_section(
        &self,
        face: usize,
        other: &Body,
        other_face: usize,
        origin: [f64; 3],
        along: [f64; 3],
        tol: f64,
    ) -> Result<SectionNearest> {
        use solidcore_ops::section_nearest::{SectionFace, faces_nearest_in_section};
        const WHAT: &str = "nearest points in a section";
        let mine = self.exact_form(WHAT)?;
        let theirs = other.exact_form(WHAT)?;
        let faces = [SectionFace { body: &mine.0, order: &mine.1, face }, SectionFace { body: &theirs.0, order: &theirs.1, face: other_face }];
        faces_nearest_in_section(faces, origin, along, tol).map(section_nearest).map_err(|e| section_failure(WHAT, e))
    }

    /// The closest points of edge `edge` of `other` (over its interval) and faces `faces` and
    /// edges `edges` of this body, as [`Body::closest_to_point`] measures them
    /// ([`solidcore_ops::Body::closest_to_curve`]).
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for an index past either body's faces or edges;
    /// [`KernelError::Failed`] for a mesh body, an edge without a curve and the kernel's failure.
    pub fn closest_to_edge_of(
        &self,
        faces: &[usize],
        edges: &[usize],
        other: &Body,
        edge: usize,
    ) -> Result<Option<solidcraft_kernel_api::MembersClosest>> {
        let theirs = other.exact_form("closest to an edge")?;
        let curve = theirs.0.edge_curve(&theirs.1, edge).map_err(|e| ops_failure("closest to an edge", e))?;
        let form = self.exact_form("closest to an edge")?;
        let (body, order) = &*form;
        let c = body.closest_to_curve(order, faces, edges, &curve).map_err(|e| ops_failure("closest to an edge", e))?;
        Ok(c.map(members_closest))
    }

    /// [`Body::classify_point`] for each of `points`, in order, through one classification of
    /// the body: SMLib's copy of it and its search structures are made once for all the points,
    /// where a call a point makes them again each time (on a large body far more work than a
    /// point's own solve). The first point that cannot be classified fails them all.
    pub fn classify_points(&self, points: &[Vec3]) -> Result<Vec<PointClass>> {
        if let Some(p) = points.iter().find(|p| !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite())) {
            return Err(KernelError::Invalid(format!("point classification: the point {p} is not finite")));
        }
        if points.len() < 2 {
            return points.iter().map(|&p| self.classify_point(p)).collect();
        }
        if let Some(mesh) = &self.mesh {
            // These are the imported body's own facets. Prepare them once for the whole batch.
            let mesh = mesh.to_mesh();
            let boundary = cad_geom::simplify::MeshDistance::new(&mesh);
            let tolerance = self.record.tolerance;
            return Ok(points
                .iter()
                .map(|&p| {
                    if boundary.measure(p) <= tolerance {
                        PointClass::OnBoundary
                    } else if mesh.contains(p) {
                        PointClass::Inside
                    } else {
                        PointClass::Outside
                    }
                })
                .collect());
        }
        let at: Vec<[f64; 3]> = points.iter().map(|p| [p.x, p.y, p.z]).collect();
        // Its kernel's classes of them all, before its record is made.
        // One class per point, in order: a kernel that answers fewer or more is logged and the
        // record answers, since callers pair classes with points by position.
        match self.held_answer(|h| h.point_classes(&at)) {
            Some(Ok(classes)) if classes.len() == points.len() => return Ok(classes),
            Some(Ok(classes)) => log::warn!(
                "the body {} holds answers {} classes for {} points; its record answers",
                self.held_body().map_or("?", |h| h.backend().0),
                classes.len(),
                points.len()
            ),
            Some(Err(e)) => return Err(KernelError::from(e)),
            None => {}
        }
        let classes = self.smlib()?.classify_points(&at).map_err(|e| crate::smlib_error("SMLib point classification", e))?;
        classes.into_iter().map(|c| c.map(point_class).map_err(|e| crate::smlib_error("SMLib point classification", e))).collect()
    }

    /// Points strictly inside the body's material, at most one under each face, from at most
    /// `max` faces spread over its face list ([`solidcore_ops::Body::material_points`]): exact,
    /// no mesh. Unlike points from its box, they lie in the walls of a hollow body (a tube, a
    /// shell) too. Empty where no face gives one.
    ///
    /// # Errors
    /// [`KernelError::Failed`] for a mesh body, a record the kernel refuses and the kernel's
    /// failure.
    pub fn material_points(&self, max: usize) -> Result<Vec<Vec3>> {
        let form = self.exact_form("material points")?;
        let (body, _) = &*form;
        let points = body.material_points(max).map_err(|e| ops_failure("material points", e))?;
        Ok(points.into_iter().map(Vec3::from).collect())
    }

    /// Points on every face, about `spacing` apart, each with the area of its face it stands for,
    /// the spacing coarsened to keep to about `max` points with an area at most (the points of the
    /// trims, with none, come on top; [`solidcore_ops::Body::area_samples`]): points of the faces'
    /// own surfaces inside their trims, exact, no mesh. The areas are the midpoint rule's, an
    /// estimate on any one face. A face the kernel cannot open, cut or evaluate gives none and is
    /// listed as unsampled. The points of `part` of the body, with where the next part starts.
    /// Stops with the work over this thread.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for a spacing that is not a length above zero or a `max` of
    /// zero; [`KernelError::Stopped`] for a stop; [`KernelError::Failed`] for a mesh body, a
    /// record the kernel refuses and the kernel's failure.
    pub fn area_samples(&self, spacing: f64, max: usize, part: solidcraft_kernel_api::AreaPart) -> Result<solidcraft_kernel_api::AreaSamples> {
        if !(spacing.is_finite() && spacing > 0.0) || max == 0 {
            return Err(KernelError::Invalid(format!("area samples: a spacing of {spacing} mm and at most {max} points")));
        }
        let form = self.exact_form("area samples")?;
        let (body, order) = &*form;
        let from = solidcore_ops::measure::AreaPlace { face: part.from.face, strip: part.from.strip };
        let part = solidcore_ops::measure::AreaPart { from, about: part.about };
        let made = guard("area samples", || {
            crate::watch::under_stop(|| body.area_samples(order, spacing, max, part)).map_err(|e| ops_failure("area samples", e))
        })?;
        Ok(solidcraft_kernel_api::AreaSamples {
            spacing: made.spacing,
            points: made.points.into_iter().map(|p| solidcraft_kernel_api::AreaSample { face: p.face, point: p.point, area: p.area }).collect(),
            unsampled: made.unsampled,
            next: made.next.map(|n| solidcraft_kernel_api::AreaPlace { face: n.face, strip: n.strip }),
        })
    }

    /// Whether [`Body::ray_box`] answers without working anything out: the exact box or the
    /// loose one is already kept, so a pick needs no warm-up for this body.
    pub(crate) fn has_ray_box(&self) -> bool {
        self.has_cached_bounds() || self.ray_kept.bounds.get().is_some()
    }

    /// A box every point of the body lies in, for culling and ordering rays
    /// ([`Body::ray_meets_exact_bounds`], [`Body::ray_bounds_entry`]): the exact box
    /// ([`Body::exact_bounds`]) when it is already measured, else the kernel's ray box
    /// (`solidcore_ops::Body::ray_bounds`: its vertices' and its edges' and faces' own boxes,
    /// each grown by its tolerance, and the surface box of each face linear in one direction,
    /// which the vertices and edges alone do not hold where it bulges between interior knots;
    /// no extremum solved), worked out once and kept with the body. Every hit of a ray lies in either, so culling by the looser one skips no hit; the
    /// exact box can take minutes on a large imported spline body (#7961: 229 s on a ball
    /// screw), all of it on the first pick. A body with no kernel form of its own takes the
    /// exact box as before, and so do a body another kernel holds (its kernel gives the box
    /// without an export, which would fail for good where the kernel cannot export) and a rigidly
    /// placed copy (its template's box is measured once for every copy, where a loose box would
    /// make each copy's own record). A loose box that fails (a cancellation) is not kept: the
    /// next ray tries again, and this one gets `None`, which culls nothing. `None` when no box is
    /// available.
    pub(crate) fn ray_box(&self) -> Option<Aabb3> {
        if let Some(bb) = self.cached_bounds() {
            return Some(bb);
        }
        if self.is_mesh() || self.has_cached_bounds() || self.held_body().is_some() || self.record.lazy().is_some() {
            return self.exact_bounds().ok();
        }
        if let Some(bb) = self.ray_kept.bounds.get() {
            return Some(*bb);
        }
        match self.ops_body() {
            Some(form) => {
                let (lo, hi) = form.0.ray_bounds().ok()?;
                let bb = Aabb3 { min: v3(lo), max: v3(hi) };
                Some(*self.ray_kept.bounds.get_or_init(|| bb))
            }
            None => self.exact_bounds().ok(),
        }
    }

    /// Whether the forward ray from `origin` along `dir` meets this body's box ([`Body::ray_box`]:
    /// the exact box when measured, else the loose one), with a conservative tolerance margin,
    /// from the largest of the record's tolerance and its edges' ([`Body::ray_tolerance`]).
    /// Returns `true` when no box is available or it is empty, so callers using this for culling
    /// never skip a body prematurely.
    pub fn ray_meets_exact_bounds(&self, origin: Vec3, dir: Vec3) -> bool {
        let Some(bb) = self.ray_box() else { return true };
        if bb.is_empty() {
            return true;
        }
        solidcore_ops::affine::ray_meets_box(
            [bb.min.x, bb.min.y, bb.min.z],
            [bb.max.x, bb.max.y, bb.max.z],
            [origin.x, origin.y, origin.z],
            [dir.x, dir.y, dir.z],
            self.ray_tolerance(),
        )
    }

    /// The largest of the record's own tolerance and its edges' tolerances: how far a hit on the
    /// body (an edge of a STEP part may be far more tolerant than the part) may stand off its
    /// exact box, as [`Body::fire_ray`] accepts a hit that far off a face. Worked out once and kept
    /// with the body.
    pub fn ray_tolerance(&self) -> f64 {
        *self.ray_kept.tolerance.get_or_init(|| {
            if self.held_body().is_some() {
                // The tolerances its kernel gives ([`Body::edge_tolerance`], [`Body::tolerance`]).
                let edges = self.topology().edge_count();
                return (0..edges).filter_map(|e| self.edge_tolerance(e)).fold(self.tolerance(), f64::max);
            }
            let rec = self.record();
            rec.edges.iter().map(|e| e.tolerance).fold(rec.tolerance, f64::max)
        })
    }

    /// The record's faces as a ray's hit reads them, with how far a hit may lie off a face's
    /// surface (the body's own tolerance and its edges', [`Body::ray_tolerance`]): read at the
    /// first hit and kept with the body ([`RayFaces`], sharing its record), where each hit copied
    /// the whole record again (#24499).
    pub(crate) fn ray_faces(&self) -> Result<std::sync::Arc<(crate::blend::Faces, f64)>> {
        let mut slot = self.ray_faces.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(kept) = slot.as_ref() {
            return Ok(kept.clone());
        }
        let read = crate::blend::Faces::of(self)?;
        let accept = self.ray_tolerance().max(self.size() * 1e-9) * 10.0;
        let kept = std::sync::Arc::new((read, accept));
        *slot = Some(kept.clone());
        Ok(kept)
    }

    /// Where the ray from `origin` along `dir` first meets the body, decided exactly on its faces'
    /// surfaces, edges' curves and vertices (solidcore's ray fire at the body's own tolerance, no
    /// mesh). `None` where the ray meets nothing in front of its origin. A mesh body's triangles
    /// are its exact shape.
    ///
    /// The point is on the ray at the hit's distance, the normal the outward unit normal of the
    /// face there. A ray through an edge or a vertex names it, and the face is the one of its
    /// faces that turns most toward the ray.
    pub fn fire_ray(&self, origin: Vec3, dir: Vec3) -> Result<Option<RayPick>> {
        self.fire_rays(&[(origin, dir)]).pop().unwrap_or(Ok(None))
    }

    /// [`Body::fire_ray`] for each of `rays` (`(origin, dir)`), in order: each ray's own answer
    /// or error, as [`Body::fire_ray`] gives it for that ray alone, each ray fired at the body's
    /// solidcore form in a call of its own ([`solidcore_ops::Body::fire_rays`]). The search
    /// structure the rays' solves walk is the one the solidcore form keeps (made again only
    /// after a ray's solve changed what it reads), and the record's faces a hit reads are the
    /// ones the body keeps: made once for the body, not once a ray or a call (#24499). When a
    /// ray's call is cancelled, every valid ray of the call answers with the cancellation, those
    /// fired before it too (the rays after it are not fired); an invalid ray keeps its own error.
    pub fn fire_rays(&self, rays: &[(Vec3, Vec3)]) -> Vec<Result<Option<RayPick>>> {
        let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
        let unit: Vec<Result<(Vec3, Vec3)>> = rays
            .iter()
            .map(|&(origin, dir)| {
                dir.normalized().filter(|d| finite(origin) && finite(*d)).map(|d| (origin, d)).ok_or_else(|| {
                    KernelError::Invalid(format!("ray: the origin {origin} and direction {dir} must be finite, the direction not zero"))
                })
            })
            .collect();
        if let Some(m) = &self.mesh {
            return unit
                .into_iter()
                .map(|ray| {
                    let (origin, d) = ray?;
                    Ok(crate::meshbody::mesh_ray(m, origin, d).map(|(t, normal)| RayPick {
                        face: 0,
                        edge: None,
                        vertex: None,
                        point: origin + d * t,
                        normal,
                        depth: t,
                    }))
                })
                .collect();
        }
        if let Some(given) = self.held_fire_rays(&unit) {
            return given;
        }
        let form = match self.ops_body_result("ray", || KernelError::Failed("ray: the body has no solidcore form".into())) {
            Ok(form) => form,
            Err(e) => return unit.into_iter().map(|ray| ray.and_then(|_| Err(e.clone()))).collect(),
        };
        let (ops, order) = &*form;
        let at = |(o, d): &(Vec3, Vec3)| ([o.x, o.y, o.z], [d.x, d.y, d.z]);
        let valid: Vec<([f64; 3], [f64; 3])> = unit.iter().filter_map(|ray| ray.as_ref().ok().map(at)).collect();
        let fired = ops.fire_rays(order, &valid).unwrap_or_else(|e| valid.iter().map(|_| Err(e.clone())).collect());
        let mut fired = fired.into_iter();
        let mut faces: Option<std::sync::Arc<(crate::blend::Faces, f64)>> = None;
        unit.into_iter()
            .map(|ray| {
                let (origin, d) = ray?;
                let hit = fired.next().unwrap_or(Ok(None)).map_err(|e| KernelError::Failed(format!("ray: {e}")))?;
                let Some(hit) = hit else { return Ok(None) };
                if faces.is_none() {
                    faces = Some(self.ray_faces()?);
                }
                let Some(kept) = faces.as_ref() else { return Ok(None) };
                let (faces, accept) = &**kept;
                let point = origin + d * hit.distance;
                let (edge, vertex, candidates): (_, _, Vec<usize>) = match hit.entity {
                    solidcore_ops::RayEntity::Face(f) => (None, None, vec![f]),
                    solidcore_ops::RayEntity::Edge(e) => (Some(e), None, faces.faces_of(e).into_iter().map(|f| f as usize).collect()),
                    solidcore_ops::RayEntity::Vertex(v) => {
                        let on: std::collections::BTreeSet<u32> = (0..faces.rec.edges.len())
                            .filter(|e| faces.rec.edges.get(*e).is_some_and(|x| x.vertices.contains(&(v as u32))))
                            .flat_map(|e| faces.faces_of(e))
                            .collect();
                        (None, Some(v), on.into_iter().map(|f| f as usize).collect())
                    }
                };
                let best = candidates
                    .iter()
                    .filter_map(|&f| faces.normal_at(f, point, *accept).map(|n| (f, n)))
                    .min_by(|(_, a), (_, b)| a.dot(d).total_cmp(&b.dot(d)));
                let (face, normal) = best.ok_or_else(|| KernelError::Failed("ray: no outward normal of the face it meets".into()))?;
                Ok(Some(RayPick { face, edge, vertex, point, normal, depth: hit.distance }))
            })
            .collect()
    }

    /// [`Body::fire_rays`] of the valid rays of `unit` as the kernel holding the body fires them
    /// ([`solidcraft_kernel_api::HeldBody::fire_rays`]), its face, edge and vertex ids numbered
    /// into the body's order; an invalid ray keeps its own error. `None` when no other kernel holds
    /// it, it gives no topology or no answer (an answer of another length, or a panic, is
    /// logged): the record answers then.
    fn held_fire_rays(&self, unit: &[Result<(Vec3, Vec3)>]) -> Option<Vec<Result<Option<RayPick>>>> {
        let RecordCell::Held(cell) = &self.record else { return None };
        let numbering = cell.numbering()?;
        let valid: Vec<([f64; 3], [f64; 3])> =
            unit.iter().filter_map(|ray| ray.as_ref().ok().map(|(o, d)| ([o.x, o.y, o.z], [d.x, d.y, d.z]))).collect();
        let given = match crate::guard("ray", || Ok(cell.body.fire_rays(&valid))) {
            Ok(given) => given?,
            Err(e) => {
                log::warn!("the body {} holds fires no rays ({e}); its record answers", cell.body.backend());
                return None;
            }
        };
        if given.len() != valid.len() {
            log::warn!("the body {} holds answers {} of {} rays; its record answers", cell.body.backend(), given.len(), valid.len());
            return None;
        }
        let index = |map: &std::collections::HashMap<u64, u32>, id: u64, what: &str| {
            map.get(&id)
                .map(|&i| i as usize)
                .ok_or_else(|| KernelError::Invalid(format!("ray: the kernel names a {what} {id} its topology does not have")))
        };
        let mut given = given.into_iter();
        Some(
            unit.iter()
                .map(|ray| {
                    ray.as_ref().map_err(Clone::clone)?;
                    let Some(hit) = given.next().unwrap_or(Ok(None)).map_err(KernelError::from)? else { return Ok(None) };
                    Ok(Some(RayPick {
                        face: index(&numbering.faces, hit.face, "face")?,
                        edge: hit.edge.map(|e| index(&numbering.edges, e, "edge")).transpose()?,
                        vertex: hit.vertex.map(|v| index(&numbering.vertices, v, "vertex")).transpose()?,
                        point: Vec3::from(hit.point),
                        normal: Vec3::from(hit.normal),
                        depth: hit.depth,
                    }))
                })
                .collect(),
        )
    }

    /// Where the forward ray from `origin` along `dir` enters this body's box ([`Body::ray_box`]:
    /// the exact box when measured, else the loose one, kept with the body), grown by the margin
    /// [`Body::ray_meets_exact_bounds`] grows it by (from [`Body::ray_tolerance`]): the distance along the ray, 0 when it starts
    /// inside, `None` exactly where [`Body::ray_meets_exact_bounds`] is `false`. No hit of the
    /// ray on the body ([`Body::fire_ray`]) is nearer, so a caller fires at bodies nearest entry
    /// first and stops at a body that starts beyond its nearest hit. `Some(0.0)` when no box is
    /// available or it is empty, so such a caller never skips a body it should fire at.
    pub fn ray_bounds_entry(&self, origin: Vec3, dir: Vec3) -> Option<f64> {
        let Some(bb) = self.ray_box() else { return Some(0.0) };
        if bb.is_empty() {
            return Some(0.0);
        }
        solidcore_ops::affine::ray_box_entry(
            [bb.min.x, bb.min.y, bb.min.z],
            [bb.max.x, bb.max.y, bb.max.z],
            [origin.x, origin.y, origin.z],
            [dir.x, dir.y, dir.z],
            self.ray_tolerance(),
        )
    }

    /// Where the ray from `origin` along `dir` first meets the body and how far along it, decided
    /// exactly as [`Self::fire_ray`] decides it (solidcore's ray fire at the body's own
    /// tolerance, no mesh; a mesh body's triangles are its exact shape), without the face normal
    /// there: so a ray through a point where a face has no normal (a sphere's pole, a cone's apex)
    /// still meets the body. `None` where it meets nothing in front of its origin.
    pub fn ray_meeting(&self, origin: Vec3, dir: Vec3) -> Result<Option<(Vec3, f64)>> {
        let (o, d) = ([origin.x, origin.y, origin.z], [dir.x, dir.y, dir.z]);
        let unit = solidcore_ops::unit_direction(d)
            .filter(|_| o.iter().all(|x| x.is_finite()))
            .ok_or_else(|| KernelError::Invalid(format!("ray: the origin {origin} and direction {dir} must be finite, the direction not zero")))?;
        let at = |t: f64| solidcore_ops::point_along_line(o, unit, t).map(|p| (Vec3::new(p[0], p[1], p[2]), t));
        if let Some(m) = &self.mesh {
            return Ok(crate::meshbody::mesh_ray(m, origin, Vec3::new(unit[0], unit[1], unit[2])).and_then(|(t, _)| at(t)));
        }
        let form = self.ops_body_result("ray", || KernelError::Failed("ray: the body has no solidcore form".into()))?;
        let (ops, order) = &*form;
        let hit = ops.fire_ray(order, o, unit).map_err(|e| KernelError::Failed(format!("ray: {e}")))?;
        Ok(hit.and_then(|h| at(h.distance)))
    }

    /// B-rep faces (a mesh body is one face; [`crate::measure`] counts its triangles).
    pub fn face_count(&self) -> usize {
        if let Some((faces, _)) = self.held_answer(|h| h.counts()) {
            return faces;
        }
        // A kernel that gives no counts is counted by the topology it gives.
        if let RecordCell::Held(_) = &self.record {
            return self.topology().face_count();
        }
        if self.mesh.is_some() { 1 } else { self.record.topology().faces.len() }
    }
    /// B-rep edges (none for a mesh body).
    pub fn edge_count(&self) -> usize {
        if let Some((_, edges)) = self.held_answer(|h| h.counts()) {
            return edges;
        }
        if let RecordCell::Held(_) = &self.record {
            return self.topology().edge_count();
        }
        self.record.topology().edges.len()
    }
    /// B-rep vertices (none for a mesh body).
    pub fn vertex_count(&self) -> usize {
        if let RecordCell::Held(_) = &self.record {
            return self.topology().vertex_count();
        }
        self.record.topology().vertices.len()
    }

    /// What is wrong with the body as a solid: face shells that aren't closed, faces that don't
    /// mesh, a volume that isn't positive. Empty when it is sound.
    pub fn validity(&self) -> Vec<String> {
        if let Some(own) = self.own() {
            return own.validity();
        }
        if let Some(m) = &self.mesh {
            return if m.closed { Vec::new() } else { vec!["the mesh is not closed".into()] };
        }
        let mut out = self.closure_faults();
        out.extend(self.volume_fault());
        out
    }

    /// [`Body::validity`], its volume's sign told by which way the shell faces where that can be
    /// told without integrating the volume (half a second and more for a G2-cornered fillet,
    /// which needs only the sign).
    ///
    /// The same verdict: a body whose shells close, all in one face shell whose every edge its
    /// faces use once each way round as they face out ([`Body::shell_faces_out_consistently`]),
    /// bounds the volume its faces enclose, which counts positive exactly when they face out of
    /// it; that one ray from outside the body's box meeting a face (not an edge or a vertex,
    /// not grazing it) meets it against the way it faces tells ([`Body::faces_out_by_ray`]). Any
    /// other answer, or a fault already found, is [`Body::validity`]'s volume, integrated.
    pub(crate) fn validity_facing_out(&self) -> Vec<String> {
        if let Some(own) = self.own() {
            return own.validity_facing_out();
        }
        if self.mesh.is_some() || self.held_body().is_some() {
            return self.validity();
        }
        let mut out = self.closure_faults();
        if out.is_empty() && self.shell_faces_out_consistently() && self.faces_out_by_ray() {
            return out;
        }
        out.extend(self.volume_fault());
        out
    }

    /// Whether a solid is inside out: its volume, integrated, is not positive. Asked only where a
    /// ray first says that its faces face into what they enclose ([`Body::validity_facing_out`]),
    /// so it costs little on any other: a ray alone says so of some solids of positive volume too.
    pub(crate) fn is_inside_out(&self) -> bool {
        self.shell_faces_out_consistently() && self.ray_tells_faces_out() == Some(false) && !self.has_positive_volume()
    }

    /// Whether a solid's volume, integrated, is positive.
    pub(crate) fn has_positive_volume(&self) -> bool {
        self.volume_fault().is_none()
    }

    /// Whether the record has one face shell and each of its edges is used by its faces exactly
    /// twice, once each way round as the faces face in the shell (a loop runs about its face's
    /// natural normal, so a face used against its natural normal runs its loops the other way).
    /// A closed shell oriented so faces out everywhere or nowhere.
    fn shell_faces_out_consistently(&self) -> bool {
        let rec = &self.record;
        let shells: Vec<&Vec<brep::OrientedFace>> =
            rec.shells.iter().filter_map(|s| if let Shell::Faces { faces, .. } = s { Some(faces) } else { None }).collect();
        let [faces] = shells.as_slice() else { return false };
        let mut ways = vec![[0u32; 2]; rec.edges.len()];
        for of in faces.iter() {
            let Some(face) = rec.faces.get(of.face as usize) else { return false };
            for l in &face.loops {
                let Loop::Edges { edges } = l else { continue };
                for oe in edges {
                    let Some(w) = ways.get_mut(oe.edge as usize) else { return false };
                    if let Some(slot) = w.get_mut(usize::from(oe.forward == of.forward)) {
                        *slot += 1;
                    }
                }
            }
        }
        ways.iter().all(|w| *w == [1, 1] || *w == [0, 0]) && ways.contains(&[1, 1])
    }

    /// Whether the faces of a closed, consistently oriented shell
    /// ([`Body::shell_faces_out_consistently`]) face out of what they enclose, told by a ray
    /// from outside the body's loose box ([`solidcore_ops::Body::faces_out_by_ray`]): the
    /// exact box would first build the body's SMLib form, most of this check's time. `false`
    /// where no ray tells, or the kernel refuses.
    fn faces_out_by_ray(&self) -> bool {
        self.ray_tells_faces_out() == Some(true)
    }

    /// [`Body::faces_out_by_ray`], `None` where no ray tells or the kernel refuses.
    fn ray_tells_faces_out(&self) -> Option<bool> {
        let form = self.ops_body()?;
        let (ops, order) = &*form;
        ops.faces_out_by_ray(order).ok().flatten()
    }

    /// [`Body::validity`]'s faults of closure: shells that aren't closed, faces that don't mesh.
    /// Read from its topology ([`Body::topology`]): no record read for a body another kernel
    /// holds that gives its topology.
    fn closure_faults(&self) -> Vec<String> {
        let mut out: Vec<String> = self.topology().open_face_shells().into_iter().map(|i| format!("shell {i} is open, not closed")).collect();
        let missing = self.unmeshed_faces();
        if missing > 0 {
            out.push(format!("{missing} face(s) don't mesh"));
        }
        out
    }

    /// [`Body::validity`]'s fault of volume: one that is not positive, or not measured. A body
    /// whose face shells all close round nothing (a closed surface: no material region) has none:
    /// it holds no volume by what it is, which a curved one's measure says, 0, and a flat one's
    /// faceted sum would not.
    fn volume_fault(&self) -> Option<String> {
        if self.material_region_count() == 0 && self.shell_count() > 0 && self.topology().open_face_shells().is_empty() {
            return None;
        }
        match self.validated_volume() {
            Ok(volume) if volume.is_finite() && volume > 0.0 => None,
            Ok(volume) => Some(format!("volume {volume}")),
            Err(e) => Some(format!("no measure: {e}")),
        }
    }

    /// Face shells (a mesh body is one), from its topology ([`Body::topology`]): no record read
    /// for a body another kernel holds that gives its topology.
    #[track_caller]
    pub fn shell_count(&self) -> usize {
        if self.mesh.is_some() { 1 } else { self.topology().face_shell_count() }
    }

    /// The separate pieces of a body: each material region with the voids inside it, read from
    /// the record's regions. A body in one piece comes back as itself. Pieces of a body in
    /// several carry their history over `[self]` (their faces and edges are its own), so
    /// whoever names them can follow it.
    pub fn lumps(&self) -> Result<Vec<Body>> {
        let _span = solidcraft_profile::span("kernel", "lumps");
        // A body in one piece is itself, with no record read when its topology says so.
        if self.is_mesh() || self.material_region_count() < 2 {
            return Ok(vec![self.clone()]);
        }
        let regions = self.material_region_count();
        self.parts(&(0..regions).map(|k| vec![k]).collect::<Vec<_>>())
    }

    /// How the body's lumps meet (positions as in [`Body::lumps`]): each pair that shares a face,
    /// an edge or a vertex, with the most it shares, read from the record. Pairs not listed are
    /// apart. Empty for a mesh body or a body in one piece (told by its topology, no record
    /// read). A body another kernel holds asks its kernel first
    /// ([`solidcraft_kernel_api::HeldBody::region_contacts`]): an answer naming a pair that is
    /// not two lumps, lower first, is logged and the record answers, as when the kernel gives
    /// none; its refusal or panic is returned.
    pub fn region_contacts(&self) -> Result<Vec<brep::part::RegionContact>> {
        if self.is_mesh() {
            return Ok(Vec::new());
        }
        let lumps = self.material_region_count();
        if lumps < 2 {
            return Ok(Vec::new());
        }
        if let Some(held) = self.held_body() {
            match crate::guard("region contacts", || held.region_contacts().transpose().map_err(KernelError::from))? {
                Some(given) if given.iter().all(|c| c.regions[0] < c.regions[1] && c.regions[1] < lumps) => return Ok(given),
                Some(_) => log::warn!("the body {} holds names a pair of lumps it does not have; its record answers", held.backend()),
                None => {}
            }
        }
        // Cutting a body into its lumps is solidcore's operation, on its own form of the body.
        self.kernel_record().region_contacts().map_err(|e| KernelError::Invalid(format!("region contacts: {e}")))
    }

    /// The body cut into parts: one per group of its lumps (positions as in [`Body::lumps`]),
    /// each the lumps listed with the voids inside them. The parts carry their history over
    /// `[self]`, as lumps do.
    pub fn parts(&self, groups: &[Vec<usize>]) -> Result<Vec<Body>> {
        let counts = [(self.face_count(), self.edge_count())];
        // Sources are by face position: a table of another length belongs to another body.
        if self.face_sources.as_ref().is_some_and(|all| all.len() != self.face_count()) {
            return Err(KernelError::Invalid("lumps: face source table does not match the body".into()));
        }
        // The kernel holding the body cuts it, before its record is made.
        if let Some(parts) = self.held_parts(groups)? {
            return Ok(parts);
        }
        // Solidcore's operation, on its own form of the body ([`Body::kernel_record`]).
        let record = self.kernel_record();
        let regions = record.material_regions();
        groups
            .iter()
            .map(|group| {
                let picked = group
                    .iter()
                    .map(|&k| regions.get(k).copied().ok_or_else(|| KernelError::Invalid(format!("no lump {k}"))))
                    .collect::<Result<Vec<_>>>()?;
                let part = record.part(&picked).map_err(|e| KernelError::Failed(format!("lump: {e}")))?;
                let sources = self
                    .face_sources
                    .as_ref()
                    .map(|all| std::sync::Arc::new(part.faces.iter().map(|&f| all.get(f as usize).cloned().flatten()).collect::<Vec<_>>()));
                let history = crate::history::of_part(&part, &counts);
                // A cut copies each face with the bound it states and proves none: a face built fast
                // stays unchecked in its piece (#38045).
                let unchecked = crate::rigor::unchecked_from(&history, &[self]);
                let piece =
                    Body::from_smlib_record_unchecked(part.brep, unchecked)?.with_face_sources(sources).inherit_regularization_protection(self);
                Ok(piece.with_checked_history(Some(history), &counts))
            })
            .collect()
    }

    /// [`Body::parts`] as the kernel holding this body cuts it
    /// ([`solidcraft_kernel_api::HeldBody::parts`]): each part adopted with its history over
    /// `[self]` ([`crate::adopt::made_from`]), and with what solidcore's parts keep beside the
    /// shape: each face's construction source and whether it is unchecked, from the face of this
    /// body it is (by the history), and this body's regularization protection. `Ok(None)` when no
    /// other kernel holds the body or its kernel gives no answer, or one with another number of
    /// parts than groups (logged): the record answers then. A position that is not a lump is
    /// refused as the record path refuses it; the kernel's own refusal (or panic) is returned.
    fn held_parts(&self, groups: &[Vec<usize>]) -> Result<Option<Vec<Body>>> {
        use crate::history::FaceOrigin;
        let Some(held) = self.held_body() else { return Ok(None) };
        let lumps = self.material_region_count();
        if let Some(k) = groups.iter().flatten().find(|&&k| k >= lumps) {
            return Err(KernelError::Invalid(format!("no lump {k}")));
        }
        let Some(made) = crate::guard("parts", || held.parts(groups).transpose().map_err(KernelError::from))? else { return Ok(None) };
        if made.len() != groups.len() {
            log::warn!("the body {} holds answers {} parts for {} groups; its record answers", held.backend(), made.len(), groups.len());
            return Ok(None);
        }
        let still_unchecked = |part: Body| match part.history().map(|h| crate::rigor::unchecked_from(h, &[self])) {
            Some(unchecked) => part.with_unchecked_faces(unchecked),
            None => part,
        };
        let parts = made.into_iter().map(|m| crate::adopt::made_from(m, self).map(still_unchecked)).collect::<Result<Vec<_>>>()?;
        let Some(all) = self.face_sources.as_ref() else {
            return Ok(Some(parts.into_iter().map(|p| p.inherit_regularization_protection(self)).collect()));
        };
        let with_sources = |part: Body| {
            let Some(history) = part.history() else {
                log::warn!("parts: the kernel holding the body gives no history; the faces have no construction sources");
                return part.inherit_regularization_protection(self);
            };
            let source = |f: usize| match history.faces.get(f).map(|p| p.origins.as_slice()) {
                Some([FaceOrigin::Face { operand: 0, face }]) => all.get(*face).cloned().flatten(),
                _ => None,
            };
            let sources = std::sync::Arc::new((0..part.face_count()).map(source).collect::<Vec<_>>());
            part.with_face_sources(Some(sources)).inherit_regularization_protection(self)
        };
        Ok(Some(parts.into_iter().map(with_sources).collect()))
    }

    /// Whether the two bodies share material or come within twice a ten-thousandth
    /// of the larger body's size, with a minimum reach of 2e-6 mm.
    ///
    /// An undecided contact is returned as [`KernelError::ContactUndecided`].
    pub fn meets(&self, other: &Body) -> Result<bool> {
        const WHAT: &str = "contact test";
        crate::guard(WHAT, || {
            self.require_brep_query(WHAT)?;
            other.require_brep_query(WHAT)?;
            let scale = (self.size().max(other.size()) * 1e-4).max(1e-6);
            self.record_failed(WHAT)?;
            other.record_failed(WHAT)?;
            let reach = 2.0 * scale;
            if let (Some(a), Some(b)) = (self.held_body(), other.held_body())
                && a.backend() == b.backend()
                && let Some(meets) = a.meets(b, reach)
            {
                return meets.map_err(KernelError::from);
            }
            self.require_brep(WHAT)?;
            other.require_brep(WHAT)?;
            self.meets_exact(other, reach)
        })
    }

    /// Whether the two exact bodies are proved further apart than `reach`, neither holding the
    /// other, where that is worth asking: their boxes show it, or one has a spline face (the
    /// faces whose closest points cost most) and a little work proves it. `false` otherwise.
    ///
    /// # Errors
    ///
    /// Those of [`Body::meets`], and a `reach` not finite and positive.
    pub fn apart_by(&self, other: &Body, reach: f64) -> Result<bool> {
        const WHAT: &str = "contact test";
        crate::guard(WHAT, || {
            if !(reach.is_finite() && reach > 0.0) {
                return Err(KernelError::Invalid("the reach is finite and positive".into()));
            }
            self.require_brep(WHAT)?;
            other.require_brep(WHAT)?;
            self.record_failed(WHAT)?;
            other.record_failed(WHAT)?;
            if exact_boxes_separate(self, other, reach) {
                return Ok(true);
            }
            let spline = |body: &Body| body.record.faces.iter().any(|f| matches!(f.surface, Surface::Spline { .. } | Surface::RationalSpline { .. }));
            if !spline(self) && !spline(other) {
                return Ok(false);
            }
            let (a, b) = (self.exact_form(WHAT)?, other.exact_form(WHAT)?);
            match crate::watch::under_stop(|| a.0.meets_within(&b.0, reach, APART_SPLITS)) {
                Ok(meets) => Ok(!meets),
                Err(solidcore_ops::Error::ContactUndecided { .. }) => Ok(false),
                Err(e) => Err(ops_failure(WHAT, e)),
            }
        })
    }

    /// Ask solidcore about the two exact forms at the specified reach.
    pub(crate) fn meets_exact(&self, other: &Body, reach: f64) -> Result<bool> {
        const WHAT: &str = "contact test";
        if reach.is_finite() && reach > 0.0 && exact_boxes_separate(self, other, reach) {
            return Ok(false);
        }
        let a = self.exact_form(WHAT)?;
        let b = other.exact_form(WHAT)?;
        crate::watch::under_stop(|| a.0.meets(&b.0, reach)).map_err(|e| match e {
            e @ solidcore_ops::Error::ContactUndecided { .. } => KernelError::ContactUndecided(format!("{WHAT} at {reach} mm: {e}")),
            e => ops_failure(WHAT, e),
        })
    }

    /// The same certified contact query for each tool, using the pair's own reach.
    pub fn meets_each(&self, others: &[Body]) -> Result<Vec<bool>> {
        if others.len() > 1024 {
            return Err(KernelError::Invalid("too many contact tools".into()));
        }
        others.iter().map(|other| self.meets(other)).collect()
    }
}

/// Whether the exact boxes are separated by more than `reach` plus both record tolerances.
/// Checks cheap inner boxes first so overlapping bodies skip measuring `exact_bounds`.
fn exact_boxes_separate(a: &Body, b: &Body, reach: f64) -> bool {
    let margin = reach + a.tolerance() + b.tolerance();
    if !margin.is_finite() {
        return false;
    }
    if let (Some(ia), Some(ib)) = (crate::ops::inner_box(a), crate::ops::inner_box(b))
        && !shell_groups::boxes_separate(ia, ib, margin)
    {
        return false;
    }
    let (Ok(ba), Ok(bb)) = (a.exact_bounds(), b.exact_bounds()) else {
        return false;
    };
    !ba.is_empty()
        && !bb.is_empty()
        && ba.min.is_finite()
        && ba.max.is_finite()
        && bb.min.is_finite()
        && bb.max.is_finite()
        && shell_groups::boxes_separate(ba, bb, margin)
}

/// `chord`, or a thousandth of the edge's own extent where that is finer: the body's size says
/// nothing of how finely a small edge on a large body must be followed (a 1 mm chord on a 1 m body
/// draws a Ø0.9 mm circle as two segments over its diameter, which cross a notch beside it, #19687).
fn edge_chord(e: &brep::Edge, chord: f64) -> f64 {
    let mut b = Aabb3::EMPTY;
    curve_hull(e.parameters(), e.interval, &mut b);
    if b.is_empty() {
        return chord;
    }
    chord.min((b.diagonal() * 1e-3).max(1e-9))
}

/// The curve an edge runs on, over the edge ([`Body::edge_curve`]): its parameter range from
/// the edge's start vertex to its end vertex, and the curve's points and tangents in it. The
/// parameter is the holding kernel's own; compare points, not parameters, across bodies.
#[derive(Debug)]
pub struct EdgeCurve(EdgeCurveForm);

#[derive(Debug)]
enum EdgeCurveForm {
    /// The record's curve, evaluated here: edge `edge` of `record`.
    Record { curve: solidcore_ops::eval_curve::ExactCurve, interval: [f64; 2], record: std::sync::Arc<Brep>, edge: usize },
    /// The curve the holding kernel gives.
    Held(Box<dyn solidcraft_kernel_api::HeldCurve>),
}

impl EdgeCurve {
    /// Wrap a `HeldCurve` directly for unit tests.
    #[cfg(test)]
    pub(crate) fn from_held(curve: Box<dyn solidcraft_kernel_api::HeldCurve>) -> Self {
        Self(EdgeCurveForm::Held(curve))
    }

    /// The edge's parameter range, from its start vertex to its end vertex.
    pub fn interval(&self) -> [f64; 2] {
        match &self.0 {
            EdgeCurveForm::Record { interval, .. } => *interval,
            EdgeCurveForm::Held(c) => c.interval(),
        }
    }

    /// The curve's point at `t`; `None` where it has none, or the holding kernel panics (logged).
    pub fn point(&self, t: f64) -> Option<Vec3> {
        match &self.0 {
            EdgeCurveForm::Record { curve, .. } => curve.point(t),
            EdgeCurveForm::Held(c) => Self::held("edge point", || c.point(t)),
        }
    }

    /// The curve's unit tangent at `t`; `None` where it has none (it stops there, or a value is
    /// not finite), or the holding kernel panics (logged).
    pub fn tangent(&self, t: f64) -> Option<Vec3> {
        match &self.0 {
            EdgeCurveForm::Record { curve, .. } => curve.jet(t).map(|j| j.tangent),
            EdgeCurveForm::Held(c) => Self::held("edge tangent", || c.tangent(t)),
        }
    }

    /// The curve to read exactly and the interval the edge takes on it, its ends in ascending
    /// order: the record's, or both read from the exact form the holding kernel gives, whose
    /// parameter need not be the one of [`EdgeCurve::interval`]. `None` when it gives none.
    fn exact_curve(&self) -> Option<(std::borrow::Cow<'_, solidcore_ops::eval_curve::ExactCurve>, [f64; 2])> {
        let (curve, [a, b]) = match &self.0 {
            EdgeCurveForm::Record { curve, interval, .. } => (std::borrow::Cow::Borrowed(curve), *interval),
            EdgeCurveForm::Held(_) => {
                let exact = self.exact()?;
                let interval = exact.interval;
                (std::borrow::Cow::Owned(solidcore_ops::eval_curve::ExactCurve::read(edge_of_exact(exact).parameters()).ok()?), interval)
            }
        };
        Some((curve, [a.min(b), a.max(b)]))
    }

    /// Points of the edge that its exact box touches, and its least and greatest reach along `way`:
    /// its two ends, and where it turns back along x, y, z or `way`
    /// ([`solidcore_ops::eval_curve::ExactCurve::turns_along`]). `None` where they are not known.
    pub(crate) fn extremes(&self, way: Vec3) -> Option<Vec<Vec3>> {
        let (curve, [a, b]) = self.exact_curve()?;
        let mut at = vec![a, b];
        for d in [Vec3::X, Vec3::Y, Vec3::Z, way] {
            at.extend(curve.turns_along([a, b], d)?);
        }
        at.into_iter().map(|t| curve.point(t).filter(|p| p.is_finite())).collect()
    }

    /// The point of a curved edge that lies farthest along `way`, where the curve turns back along
    /// it: a round pipe's mitred end reaches farthest at such a point of its ellipse. `None` for a
    /// straight edge, for a curve that is only cut off at its farthest point (it would run on past
    /// it), for one square to `way` all along (every point is as far), and where its turns are not
    /// known ([`solidcore_ops::eval_curve::ExactCurve::farthest_turn`]).
    pub fn farthest_turn(&self, way: Vec3) -> Option<Vec3> {
        let (curve, range) = self.exact_curve()?;
        curve.farthest_turn(range, way)
    }

    /// Which of the curve's two turns, the one farthest along `way` (`Greater`) or against it
    /// (`Less`), is the one that was farthest along `picked`; `Equal` when it is as near to both. A
    /// flat curve's are told apart also where the edge no longer reaches them. `None`
    /// when that is not known ([`solidcore_ops::eval_curve::ExactCurve::turn_side`]).
    pub fn turn_side(&self, way: Vec3, picked: Vec3) -> Option<std::cmp::Ordering> {
        let (curve, range) = self.exact_curve()?;
        curve.turn_side(range, way, picked)
    }

    /// What kind of curve it is ([`EdgeCurveKind`]): the record's label for the edge's curve, or
    /// the kind the holding kernel gives (a panic is logged and gives [`EdgeCurveKind::Other`]).
    pub fn kind(&self) -> EdgeCurveKind {
        match &self.0 {
            EdgeCurveForm::Record { record, edge, .. } => record.edges.get(*edge).map_or(EdgeCurveKind::Other, edge_kind_of_record),
            EdgeCurveForm::Held(c) => match guard("edge curve kind", || Ok(c.kind())) {
                Ok(k) => EdgeCurveKind::from_held(k),
                Err(e) => {
                    log::warn!("a held edge curve gives no kind ({e})");
                    EdgeCurveKind::Other
                }
            },
        }
    }

    /// The curve exactly, in the exchange form ([`solidcraft_kernel_api::EdgeExact`]): the
    /// record's curve, its NURBS form and the edge's interval, or what the holding kernel gives
    /// (`None` when it gives none; a panic is logged and gives none).
    pub fn exact(&self) -> Option<solidcraft_kernel_api::EdgeExact> {
        match &self.0 {
            EdgeCurveForm::Record { record, edge, .. } => record.edges.get(*edge).map(edge_exact_of),
            EdgeCurveForm::Held(c) => match guard("edge exact curve", || Ok(c.exact())) {
                Ok(exact) => exact,
                Err(e) => {
                    log::warn!("a held edge curve gives no exact curve ({e})");
                    None
                }
            },
        }
    }

    /// A held curve's answer, guarded; a panic is logged and gives none.
    fn held(what: &str, ask: impl FnOnce() -> Option<[f64; 3]>) -> Option<Vec3> {
        match guard(what, || Ok(ask())) {
            Ok(p) => p.map(Vec3::from),
            Err(e) => {
                log::warn!("a held edge curve gives no {what} ({e})");
                None
            }
        }
    }
}

/// Record edge `e`'s curve exactly, in the exchange form.
fn edge_exact_of(e: &brep::Edge) -> solidcraft_kernel_api::EdgeExact {
    solidcraft_kernel_api::EdgeExact { curve: e.curve.clone(), form: e.nurbs.as_deref().cloned(), interval: e.interval }
}

/// An edge on `exact`'s curve alone (no vertices, no uses), for reading points along it.
fn edge_of_exact(exact: solidcraft_kernel_api::EdgeExact) -> brep::Edge {
    let solidcraft_kernel_api::EdgeExact { curve, form, interval } = exact;
    brep::Edge { curve, nurbs: form.map(Into::into), interval, vertices: [0, 0], tolerance: 0.0, uses: Vec::new() }
}

/// The kind of record edge `e`, by its curve's label ([`EdgeCurveKind`]).
fn edge_kind_of_record(e: &brep::Edge) -> EdgeCurveKind {
    match &e.curve {
        Curve::Line { .. } => EdgeCurveKind::Line,
        Curve::Polyline { .. } => EdgeCurveKind::Polyline,
        Curve::Circle { .. } => {
            // The edge runs counter-clockwise about the circle's normal (its frame's z) from
            // its start to its end, over the angles of its interval on the circle itself (a
            // NURBS form is parameterised otherwise). The kernel reads the circle.
            let Ok(circle) = solidcore_ops::datum::curve_circle(&e.curve) else { return EdgeCurveKind::Other };
            let Some(axis) = solidcraft_geom::UnitVec3::from_unit(Vec3::from(circle.axis)) else { return EdgeCurveKind::Other };
            let span = if e.vertices[0] == e.vertices[1] {
                std::f64::consts::TAU
            } else {
                match solidcore_ops::label::edge_curve_interval(e) {
                    Some([a0, a1]) => (a1 - a0).min(std::f64::consts::TAU),
                    None => return EdgeCurveKind::Other,
                }
            };
            EdgeCurveKind::Circle { center: Vec3::from(circle.centre), axis, radius: circle.radius, span }.checked()
        }
        Curve::Ellipse { .. } => EdgeCurveKind::Ellipse,
        Curve::Spline { .. } | Curve::RationalSpline { .. } => EdgeCurveKind::Spline,
        Curve::SurfaceIntersection { .. } => EdgeCurveKind::Other,
    }
}

/// Exact midpoint (at half arc length) and arc length of a B-rep edge's curve via solidcore
/// ([`solidcore_ops::curve::samples_at_fractions`]), falling back to the sampled polyline only
/// when the curve is a straight line (already exact from its two endpoints) or cannot be measured
/// directly.
fn edge_mid_length(edge: &brep::Edge, points: &[Vec3]) -> (Vec3, f64) {
    let curve = edge.parameters();
    if matches!(curve, Curve::Line { .. }) {
        return polyline_mid(points);
    }
    let [t0, t1] = edge.interval;
    if t0.is_finite() && t1.is_finite() {
        let range = if t0 <= t1 { [t0, t1] } else { [t1, t0] };
        if range[1] > range[0]
            && let Ok((length, samples)) = solidcore_ops::curve::samples_at_fractions(curve, Some(range), &[0.5])
            && length.is_finite()
            && let Some(mid) = samples.first().map(|s| v3(s.point)).filter(|p| p.is_finite())
        {
            return (mid, length);
        }
    }
    polyline_mid(points)
}

#[cfg(test)]
thread_local! {
    /// Test-only (least, per edge) for [`crossed_segment_budget`] on this thread.
    pub(crate) static CROSSED_SEGMENT_BUDGET: std::cell::Cell<Option<(usize, usize)>> = const { std::cell::Cell::new(None) };
}

/// The most boundary segments [`Body::crossed_faces`] follows on a face of `edges` edges: 64 an
/// edge, and never fewer than 100,000. It grows with the face, so a face of many small loops (a
/// grille of thousands of holes) is followed whole, while the work stays bounded by the input's
/// own size: each edge is followed at most [`edge_points`]'s 4096 points. Its crossing test sweeps
/// the segments along u, so its cost follows the segments that overlap in u, not every pair.
fn crossed_segment_budget(edges: usize) -> usize {
    #[cfg(test)]
    if let Some((least, per_edge)) = CROSSED_SEGMENT_BUDGET.with(std::cell::Cell::get) {
        return least.max(per_edge.saturating_mul(edges));
    }
    100_000usize.max(64usize.saturating_mul(edges))
}

/// The first and last points [`edge_points`] gives `e`: its curve at the ends of its interval.
fn edge_end_points(e: &brep::Edge) -> Result<[Vec3; 2]> {
    let curve = solidcore_ops::eval_curve::ExactCurve::read(e.parameters()).map_err(|err| KernelError::Invalid(err.to_string()))?;
    let at = |t: f64| curve.point(t).ok_or_else(|| KernelError::Invalid(format!("edge curve has no point at {t}")));
    let [t0, t1] = e.interval;
    Ok([at(t0)?, at(t1)?])
}

#[cfg(test)]
thread_local! {
    /// Test-only: curve points [`edge_points`] evaluated on this thread.
    pub(crate) static EDGE_POINTS_EVALUATED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// An edge's curve as a spline's knots and homogeneous control points, when it is one.
pub(crate) fn edge_spline(c: &Curve) -> Option<(&[f64], Vec<solidcraft_geom::bspline::HPoint>)> {
    use solidcraft_geom::bspline::HPoint;
    match c {
        Curve::Spline { knots, points } => Some((knots, points.iter().map(|p| HPoint::weighted(v3(*p), 1.0)).collect())),
        Curve::RationalSpline { knots, homogeneous } => {
            Some((knots, homogeneous.iter().map(|h| HPoint { x: h[0], y: h[1], z: h[2], w: h[3] }).collect()))
        }
        _ => None,
    }
}

/// Points of an edge's curve over its interval: lines by their ends, the rest at the evaluator's
/// points (capped). A spline lies within `chord` of the polyline all along it
/// ([`solidcraft_geom::bspline::strays`]); another curve is judged at each segment's middle.
pub(crate) fn edge_points(e: &brep::Edge, chord: f64) -> Result<Vec<Vec3>> {
    edge_points_while(e, chord, |_| true)
}

fn edge_points_while(e: &brep::Edge, chord: f64, allowed: impl Fn(usize) -> bool) -> Result<Vec<Vec3>> {
    const MAX_POINTS: usize = 4096;
    let stopped = || KernelError::Invalid("edge sampling stopped".into());
    if !allowed(2) {
        return Err(stopped());
    }
    let curve = solidcore_ops::eval_curve::ExactCurve::read(e.parameters()).map_err(|err| KernelError::Invalid(err.to_string()))?;
    let [t0, t1] = e.interval;
    let at = |t: f64| {
        #[cfg(test)]
        EDGE_POINTS_EVALUATED.with(|n| n.set(n.get() + 1));
        curve.point(t).ok_or_else(|| KernelError::Invalid(format!("edge curve has no point at {t}")))
    };
    if let Curve::Line { .. } = e.curve {
        return Ok(vec![at(t0)?, at(t1)?]);
    }
    // Halve until every chord's midpoint is within `chord` of the curve, and no segment spans more
    // of its turn than a display facet may (#25524): `chord` follows the part's size, so a small
    // round on a large part would be left as one straight segment. Below a micron, only `chord`.
    // A segment those accept is still halved where a spline leaves it by more than `chord`
    // elsewhere: an S-shaped stretch crosses its own chord at the middle (#37225).
    let spline = edge_spline(e.parameters());
    let half_turn = (DISPLAY_ANGLE * 0.5).det_cos();
    // Depth first, the left half first. `done` holds the points from `t0` up to the start of the
    // segment looked at, `ahead` the points after it, the nearest last: the segment runs from the
    // last of `done` to the last of `ahead`. A split pushes its midpoint onto `ahead` rather than
    // inserting it in the middle of one list, and each point is evaluated once, when it is made,
    // and kept with its parameter (the curve gives the same numbers each time it is asked).
    let mut done = vec![(t0, at(t0)?)];
    let mut ahead = vec![(t1, at(t1)?)];
    while done.len() + ahead.len() < MAX_POINTS {
        let (Some(&(a, pa)), Some(&(b, pb))) = (done.last(), ahead.last()) else { break };
        let count = done.len() + ahead.len();
        if !allowed(count) {
            return Err(stopped());
        }
        let m = 0.5 * (a + b);
        let pm = at(m)?;
        let (first, second) = (pa.dist(pm), pm.dist(pb));
        // The turn between the two half chords, by the law of cosines: half the segment's own.
        let across = pa.dist(pb);
        let turns = first.min(second) > 1e-3 && (across * across - first * first - second * second) / (2.0 * first * second) < half_turn;
        let spline_strays = || spline.as_ref().is_some_and(|(knots, ctrl)| solidcraft_geom::bspline::strays(knots, ctrl, [a, b], [pa, pb], chord));
        if turns || pm.dist(pa.lerp(pb, 0.5)) > chord || spline_strays() || (spline.is_none() && strays(e.parameters(), [a, b], 2.0 * chord)) {
            if !allowed(count + 1) {
                return Err(stopped());
            }
            ahead.push((m, pm));
        } else if let Some(next) = ahead.pop() {
            done.push(next);
        }
    }
    Ok(done.into_iter().chain(ahead.into_iter().rev()).map(|(_, p)| p).collect())
}

/// Whether a control point of the piece of `c` over `interval` lies more than `far` off the segment between the piece's ends: it may
/// bend to both sides of it there, its middle on it (an S). The piece lies in the hull of those points, so within `far` where none does.
/// Never a line, a circle or an ellipse, which bend one way. [`edge_points`] asks it of curves that are no spline themselves.
pub(crate) fn strays(c: &Curve, interval: [f64; 2], far: f64) -> bool {
    use solidcraft_geom::bspline::{HPoint, MAX_SPLINE_DEGREE, segment};
    let (a, b) = (interval[0].min(interval[1]), interval[0].max(interval[1]));
    let off = |points: &[Vec3]| {
        let (Some(&first), Some(&last)) = (points.first(), points.last()) else { return false };
        points.iter().any(|p| p.dist_to_segment(first, last) > far)
    };
    // The spans the piece lies on, then the piece cut out of them; none for a piece out of the knots.
    let piece = |knots: &[f64], n: usize, ctrl: &dyn Fn(usize) -> Option<HPoint>| -> Option<Vec<Vec3>> {
        let p = knots.len().checked_sub(n + 1).filter(|p| (1..=MAX_SPLINE_DEGREE).contains(p))?;
        let (a, b) = (a.max(*knots.get(p)?), b.min(*knots.get(n)?));
        if a >= b {
            return None;
        }
        let from = knots.partition_point(|&k| k <= a).checked_sub(p + 1)?;
        let to = knots.partition_point(|&k| k < b).checked_sub(1)?;
        let own = (from..=to).map(ctrl).collect::<Option<Vec<HPoint>>>()?;
        let (_, points) = segment(p, knots.get(from..=to + p + 1)?, &own, a, b).ok()?;
        Some(points.iter().filter(|h| h.w > 0.0).filter_map(|h| h.project()).collect())
    };
    match c {
        Curve::Line { .. } | Curve::Circle { .. } | Curve::Ellipse { .. } => false,
        Curve::Polyline { points } => {
            // (segment i spans [i, i + 1]: the corners inside, between the points at the ends)
            let at = |t: f64| {
                let i = (t.max(0.0) as usize).min(points.len().checked_sub(2)?);
                Some(v3(*points.get(i)?).lerp(v3(*points.get(i + 1)?), (t - i as f64).clamp(0.0, 1.0)))
            };
            let (Some(first), Some(last)) = (at(a), at(b)) else { return false };
            let (from, to) = ((a.max(-1.0) + 1.0) as usize, b.max(0.0).ceil() as usize);
            let inside = points.get(from..to.min(points.len())).unwrap_or_default();
            inside.iter().any(|p| v3(*p).dist_to_segment(first, last) > far)
        }
        Curve::Spline { knots, points } => {
            piece(knots, points.len(), &|i| points.get(i).map(|p| HPoint::weighted(v3(*p), 1.0))).is_some_and(|points| off(&points))
        }
        Curve::RationalSpline { knots, homogeneous } => {
            let ctrl = |i: usize| homogeneous.get(i).map(|h| HPoint { x: h[0], y: h[1], z: h[2], w: h[3] });
            piece(knots, homogeneous.len(), &ctrl).is_some_and(|points| off(&points))
        }
        // (the leader against its own ends: it lies a little off the curve)
        Curve::SurfaceIntersection { leader, .. } => strays(leader, interval, far),
    }
}

/// Grow `b` by a curve's hull over `interval`: the control points of its piece there for splines
/// and polylines (an edge is often a short piece of a far larger curve), its points for lines,
/// circles and ellipses (their exact extreme points), the leader's hull for an intersection curve.
pub(crate) fn curve_hull(c: &Curve, interval: [f64; 2], b: &mut Aabb3) {
    use solidcraft_geom::bspline::HPoint;
    match c {
        Curve::Line { .. } | Curve::Circle { .. } | Curve::Ellipse { .. } => {
            if let Ok(e) = solidcore_ops::eval_curve::ExactCurve::read(c) {
                let [t0, t1] = interval;
                for i in 0..=16 {
                    if let Some(p) = e.point(t0 + (t1 - t0) * f64::from(i) / 16.0) {
                        b.add(p);
                    }
                }
            }
        }
        Curve::Polyline { points } => polyline_hull(points, interval, b),
        Curve::Spline { knots, points } => spline_hull(knots, &points.iter().map(|p| HPoint::weighted(v3(*p), 1.0)).collect::<Vec<_>>(), interval, b),
        Curve::RationalSpline { knots, homogeneous } => {
            spline_hull(knots, &homogeneous.iter().map(|h| HPoint { x: h[0], y: h[1], z: h[2], w: h[3] }).collect::<Vec<_>>(), interval, b);
        }
        Curve::SurfaceIntersection { leader, .. } => curve_hull(leader, interval, b),
    }
}

/// Grow `b` by the control points of a spline's piece on `interval`, which hold that piece. The
/// piece's points lie in the hull of all of them, so it is cut out only when all of them would
/// grow `b`; all of them when it cannot be. Points of weight 0 or less are left out.
fn spline_hull(knots: &[f64], ctrl: &[solidcraft_geom::bspline::HPoint], [t0, t1]: [f64; 2], b: &mut Aabb3) {
    use solidcraft_geom::bspline::{HPoint, MAX_SPLINE_DEGREE, segment};
    let add = |b: &mut Aabb3, points: &[HPoint]| points.iter().filter(|h| h.w > 0.0).filter_map(|h| h.project()).for_each(|p| b.add(p));
    let mut all = *b;
    add(&mut all, ctrl);
    if all == *b {
        return;
    }
    let n = ctrl.len();
    let piece = knots.len().checked_sub(n + 1).filter(|&p| p <= MAX_SPLINE_DEGREE).and_then(|p| {
        let (lo, hi) = (*knots.get(p)?, *knots.get(n)?);
        let (a, z) = (t0.max(lo), t1.min(hi));
        if a > lo || z < hi { segment(p, knots, ctrl, a, z).ok() } else { None }
    });
    match piece {
        Some((_, points)) => add(b, &points),
        None => *b = all,
    }
}

/// Grow `b` by the points of a polyline's segments that meet `interval` (segment i spans
/// [i, i + 1]); all of them when none does.
fn polyline_hull(points: &[[f64; 3]], [t0, t1]: [f64; 2], b: &mut Aabb3) {
    let near = |i: usize| (t0 - 1.0..=t1 + 1.0).contains(&(i as f64));
    let all = !(0..points.len()).any(near);
    points.iter().enumerate().filter(|&(i, _)| all || near(i)).for_each(|(_, p)| b.add(v3(*p)));
}

#[cfg(test)]
#[path = "body_lump_tests.rs"]
mod lump_tests;

#[cfg(test)]
#[path = "mesh_memo_tests.rs"]
mod mesh_memo_tests;

#[cfg(test)]
#[path = "display_mesh_tests.rs"]
mod display_mesh_tests;

#[cfg(test)]
#[path = "regularization_protection_tests.rs"]
mod regularization_protection_tests;

#[cfg(test)]
#[path = "face_corners_tests.rs"]
mod face_corners_tests;

/// The box of a record's vertices and its edges' control hulls ([`Body::outline_bounds`]).
fn record_outline(record: &Brep) -> Aabb3 {
    let mut b = Aabb3::EMPTY;
    for v in &record.vertices {
        b.add(v3(v.point));
    }
    for e in &record.edges {
        curve_hull(e.parameters(), e.interval, &mut b);
    }
    b
}

/// The box of every point [`edge_points`] samples a record's edges at ([`Body::edge_point_bounds`]):
/// each edge's curve (`parameters()`, as it samples it) at parameters within its interval,
/// evaluated by `CurveEval::point`. `None` when an edge's curve gives no such box, or a number in
/// it is not finite.
///
/// Why it holds them, in exact arithmetic (the rounding of the evaluation is the caller's margin):
/// - a line, `start + (end - start) t`: each coordinate runs between its values at the
///   interval's ends;
/// - a circle or an ellipse, `origin + r0 cos t x + r1 sin t y`: coordinate `i` is within
///   `|x_i| |r0| + |y_i| |r1|` of the origin's, and within `max(|r0|, |r1|)` once its axes are
///   orthonormal (a rigid move makes them so: [`crate::placement::moved`]); the box takes the
///   larger of the two;
/// - a polyline: on a segment between two of its points, or its first or last point;
/// - a spline: with the interval within its domain `[knots[p], knots[n]]` (degree `p` at least
///   1, `n` points, knots finite and not decreasing) the basis functions there are at least zero
///   and sum to one, and with every weight above zero each point is a convex combination of the
///   control points (their homogeneous coordinates divided by their weights). An interval past
///   the domain (where it continues as its end span's polynomial) or a weight that is not above
///   zero gives no box;
/// - an intersection curve is solved off its leader, by any amount: no box.
fn record_edge_bounds(record: &Brep) -> Option<Aabb3> {
    let mut b = Aabb3::EMPTY;
    for e in &record.edges {
        edge_curve_bounds(e.parameters(), e.interval, &mut b)?;
    }
    Some(b)
}

/// Grows `b` by a box holding `c` at parameters within `interval` ([`record_edge_bounds`]).
pub(crate) fn edge_curve_bounds(c: &Curve, [t0, t1]: [f64; 2], b: &mut Aabb3) -> Option<()> {
    if !(t0.is_finite() && t1.is_finite()) {
        return None;
    }
    let (lo, hi) = (t0.min(t1), t0.max(t1));
    match c {
        Curve::Line { start, end } => {
            let (s, d) = (v3(*start), v3(*end) - v3(*start));
            hold_point(b, s + d * lo)?;
            hold_point(b, s + d * hi)
        }
        Curve::Circle { frame, radius } => hold_conic(b, frame, [*radius, *radius]),
        Curve::Ellipse { frame, radii } => hold_conic(b, frame, *radii),
        Curve::Polyline { points } => points.iter().try_for_each(|p| hold_point(b, v3(*p))),
        Curve::Spline { knots, points } => {
            within_knots(knots, points.len(), lo, hi)?;
            points.iter().try_for_each(|p| hold_point(b, v3(*p)))
        }
        Curve::RationalSpline { knots, homogeneous } => {
            within_knots(knots, homogeneous.len(), lo, hi)?;
            homogeneous.iter().try_for_each(|h| {
                let w = h[3];
                if !(w > 0.0) {
                    return None;
                }
                hold_point(b, Vec3::new(h[0] / w, h[1] / w, h[2] / w))
            })
        }
        Curve::SurfaceIntersection { .. } => None,
    }
}

/// Grows `b` by `p`; `None` for a point that is not finite.
fn hold_point(b: &mut Aabb3, p: Vec3) -> Option<()> {
    if !p.is_finite() {
        return None;
    }
    b.add(p);
    Some(())
}

/// Grows `b` by the box of a conic on `frame` with radii `r0` and `r1` ([`record_edge_bounds`]).
fn hold_conic(b: &mut Aabb3, frame: &brep::Frame, [r0, r1]: [f64; 2]) -> Option<()> {
    let ([x0, x1, x2], [y0, y1, y2]) = (frame.x_axis, frame.y_axis);
    let round = r0.abs().max(r1.abs());
    let half = |x: f64, y: f64| (x.abs() * r0.abs() + y.abs() * r1.abs()).max(round);
    let reach = Vec3::new(half(x0, y0), half(x1, y1), half(x2, y2));
    hold_point(b, v3(frame.origin) - reach)?;
    hold_point(b, v3(frame.origin) + reach)
}

/// `Some` when `[lo, hi]` lies within the domain `[knots[p], knots[n]]` of a spline with `n`
/// points, its degree `p` at least 1 and its knots finite and not decreasing.
fn within_knots(knots: &[f64], n: usize, lo: f64, hi: f64) -> Option<()> {
    let p = knots.len().checked_sub(n + 1).filter(|&p| p >= 1)?;
    let rising = knots.iter().all(|k| k.is_finite()) && knots.windows(2).all(|w| matches!(w, [a, b] if a <= b));
    (rising && *knots.get(p)? <= lo && hi <= *knots.get(n)?).then_some(())
}

/// solidcore-ops' error of a query: an argument it refuses is the caller's input, anything else
/// the kernel's failure.
/// The direction faces `faces` (each a body and a record face index of it; several bodies may
/// take part) all run straight along within the zone tolerance, proved
/// ([`solidcore_ops::measure::straight_direction`]); [`crate::Straight`] (kernel-api's) says
/// which faces gave it, or why there is none.
///
/// # Errors
/// [`KernelError::Invalid`] for an index past a body's faces; [`KernelError::Failed`] for a mesh
/// body and the kernel's failure.
pub fn straight_direction(faces: &[(&Body, usize)]) -> Result<crate::Straight> {
    let forms = faces.iter().map(|(b, _)| b.exact_form("straight direction")).collect::<Result<Vec<_>>>()?;
    let reads: Vec<(&solidcore_ops::Body, &solidcore_ops::Order, usize)> = forms
        .iter()
        .zip(faces)
        .map(|(form, &(_, face))| {
            let (body, order) = &**form;
            (body, order, face)
        })
        .collect();
    solidcore_ops::measure::straight_direction(&reads).map(straight).map_err(|e| ops_failure("straight direction", e))
}

/// solidcore-ops' answer of [`straight_direction`] as kernel-api's, field for field.
fn straight(s: solidcore_ops::measure::Straight) -> crate::Straight {
    use crate::{Straight, StraightBy};
    use solidcore_ops::measure::{Straight as S, StraightBy as B};
    match s {
        S::Along { direction, by } => Straight::Along {
            direction,
            by: match by {
                B::Planes(a, b) => StraightBy::Planes(a, b),
                B::Axis(a) => StraightBy::Axis(a),
                B::Bands => StraightBy::Bands,
            },
        },
        S::Undetermined => Straight::Undetermined,
        S::NotStraight { face } => Straight::NotStraight { face },
        S::Unproved { face } => Straight::Unproved { face },
        S::Undecided => Straight::Undecided,
    }
}

/// Distance to the nearest solid along a ray, zero when already in contact.
///
/// # Errors
/// A solid refused the classification or the ray query.
pub fn first_support_distance<'a>(solids: impl IntoIterator<Item = &'a Body>, origin: Vec3, direction: Vec3) -> Result<Option<f64>> {
    solidcore_ops::measure::first_support_distance(
        solids,
        origin,
        direction,
        |body, point| body.classify_point(point).map(|class| class == PointClass::Outside),
        |body, at, along| body.face_hits_by_ray(at, along).map(|hits| hits.into_iter().map(|hit| hit.distance)),
    )
}

/// Whether a run supported just inside a curve leaves the part at its tip.
///
/// # Errors
/// A point classification failed on one of the solids.
pub fn leaves_support_edge<'a>(solids: impl IntoIterator<Item = &'a Body>, probes: cad_geom::plane_geom::EdgeRunProbes) -> Result<bool> {
    solidcore_ops::measure::leaves_support_edge(solids, probes, |body, point| {
        body.classify_point(point).map(|class| match class {
            PointClass::Inside => solidcore_ops::PointClass::Inside,
            PointClass::Outside => solidcore_ops::PointClass::Outside,
            PointClass::OnBoundary => solidcore_ops::PointClass::OnBoundary,
        })
    })
}

/// The stretches of a contact's `run` (from [`Body::contacts_with`]) that every body of `others`
/// leaves open beside it, each in turn on what the ones before left
/// ([`solidcore_ops::edge_contacts::open_stretches_among`]); a mesh body among them cuts nothing.
/// `gap` and `air` are the contact's own, each stretch's `t` is along `run`. The bodies are only
/// read.
///
/// # Errors
/// As [`Body::open_stretches`].
pub fn open_stretches_among(others: &[&Body], run: [[f64; 3]; 2], gap: [f64; 2], air: [f64; 3], tol: f64) -> Result<Vec<OpenStretch>> {
    const WHAT: &str = "open stretches";
    let forms = others.iter().filter(|b| !b.is_mesh()).map(|b| b.exact_form(WHAT)).collect::<Result<Vec<_>>>()?;
    let bodies: Vec<&solidcore_ops::Body> = forms.iter().map(|form| &form.0).collect();
    let open = solidcore_ops::edge_contacts::open_stretches_among(&bodies, run, gap, air, tol).map_err(|e| ops_failure(WHAT, e))?;
    Ok(open.into_iter().map(open_stretch).collect())
}

/// solidcore's open stretch as kernel-api's.
fn open_stretch(o: solidcore_ops::edge_contacts::OpenStretch) -> OpenStretch {
    OpenStretch { t: o.t, run: o.run, gap: o.gap }
}

/// solidcore's contact as kernel-api's.
fn contact(c: solidcore_ops::edge_contacts::Contact) -> Contact {
    use solidcore_ops::edge_contacts::ContactKind as Ops;
    let kind = match c.kind {
        Ops::InsideCorner => crate::ContactKind::InsideCorner,
        Ops::Flush => crate::ContactKind::Flush,
    };
    let arc = c.arc.map(|a| crate::RunArc { centre: a.centre, axis: a.axis, radius: a.radius, sweep: a.sweep });
    Contact { kind, faces: c.faces, edge: c.edge, run: c.run, arc, gap: c.gap, air: c.air }
}

/// solidcore's nearest points in a section as kernel-api's.
fn section_nearest(n: solidcore_ops::section_nearest::SectionNearest) -> SectionNearest {
    use solidcore_ops::section_nearest::SectionNearest as Ops;
    match n {
        Ops::Found { points, gap } => SectionNearest::Found { points, gap },
        Ops::NoAnswer => SectionNearest::NoAnswer,
        Ops::OffSection => SectionNearest::OffSection,
        Ops::Unsettled => SectionNearest::Unsettled,
    }
}

/// The rim edge `curve`, run over `interval` in its own parameter (from its first value to its
/// second), as the pieces it is in `plane` ([`crate::prism_curve::projected`]). `None` where it
/// isn't read exactly there.
fn rim_pieces(curve: &brep::Curve, interval: [f64; 2], plane: &solidcore_record::Plane, tolerance: f64) -> Option<Vec<solidcore_record::Seg2>> {
    let exact = solidcore_ops::eval_curve::ExactCurve::read(curve).ok()?;
    let [from, to] = interval;
    let run =
        crate::prism_curve::Run { curve, interval: [from.min(to), from.max(to)], forward: from <= to, ends: [exact.point(from)?, exact.point(to)?] };
    crate::prism_curve::projected(&run, plane, tolerance, &mut 2_000_000)
}

/// Whether solidcore's error `e` is work that was stopped (cancelled, or out of fuel) rather than
/// an answer about the input. A call made inside another ([`solidcore_ops::Error::Reentered`]) is
/// no stop of the user's: it stays a failure, which callers may fall back from.
pub(crate) fn ops_stopped(e: &solidcore_ops::Error) -> bool {
    matches!(e, solidcore_ops::Error::Cancelled | solidcore_ops::Error::OutOfFuel { .. })
}

/// solidcore's error `e`, met at `what`, as the application's: a refused argument is
/// [`KernelError::Invalid`], a caught panic [`KernelError::Internal`], stopped work
/// ([`ops_stopped`]) [`KernelError::Stopped`], so the caller passes it on rather than reading it
/// as an answer, and the rest [`KernelError::Failed`]. The words are the same for each.
pub(crate) fn ops_failure(what: &str, e: solidcore_ops::Error) -> KernelError {
    match e {
        solidcore_ops::Error::Argument => KernelError::Invalid(format!("{what}: {e}")),
        solidcore_ops::Error::Internal(message) => KernelError::Internal(format!("{what}: {message}")),
        e if ops_stopped(&e) => KernelError::Stopped(format!("{what}: {e}")),
        e => KernelError::Failed(format!("{what}: {e}")),
    }
}

/// [`Body::nearest_in_section`]'s errors: a face's normal refused as [`Body::face_normal_at`]
/// refuses it (no normal there, a pole or an apex; no side that faces out) is
/// [`KernelError::Invalid`], as it was when the caller read the normals itself; the rest as
/// [`ops_failure`].
fn section_failure(what: &str, e: solidcore_ops::Error) -> KernelError {
    match e {
        solidcore_ops::Error::Degenerate => KernelError::Invalid(format!("{what}: the face has no normal at that point")),
        solidcore_ops::Error::Unsupported(why) => KernelError::Invalid(format!("{what}: the face has no side that faces out: {why}")),
        e => ops_failure(what, e),
    }
}

/// solidcore-ops' closest points, field for field.
fn members_closest(c: solidcore_ops::measure::MembersClosest) -> solidcraft_kernel_api::MembersClosest {
    solidcraft_kernel_api::MembersClosest { distance: c.distance, from: c.from, to: c.to }
}

#[cfg(test)]
mod section_tests {
    use super::*;

    /// A pole or an apex refused by the normal query reaches the caller as `Invalid`, as
    /// `Body::face_normal_at` gives it; an argument refused stays `Invalid`, a failure `Failed`.
    #[test]
    fn a_normal_refused_in_a_section_is_invalid_as_the_face_normal_gives_it() {
        let what = "nearest points in a section";
        assert!(matches!(section_failure(what, solidcore_ops::Error::Degenerate), KernelError::Invalid(_)));
        assert!(matches!(section_failure(what, solidcore_ops::Error::Unsupported("material on both sides")), KernelError::Invalid(_)));
        assert!(matches!(section_failure(what, solidcore_ops::Error::Argument), KernelError::Invalid(_)));
        assert!(matches!(section_failure(what, solidcore_ops::Error::Internal("x".into())), KernelError::Internal(_)));
    }

    /// Area samples asked for under a stopped token end as `Stopped`, not with the points.
    #[test]
    fn area_samples_stop_with_the_work_over_the_thread() {
        let body = crate::box_solid(Vec3::ZERO, Vec3::new(2.0, 3.0, 4.0)).unwrap();
        let all = solidcraft_kernel_api::AreaPart::ALL;
        assert!(!body.area_samples(0.5, 1000, all).unwrap().points.is_empty());
        let stop = solidcraft_smlib::stop::Stop::new();
        stop.stop();
        let made = stop.within(|| body.area_samples(0.5, 1000, all));
        assert!(matches!(made, Err(KernelError::Stopped(_))), "{made:?}");
    }

    #[test]
    fn spun_profile_stops_with_the_work_over_the_thread() {
        let body = crate::box_solid(Vec3::ZERO, Vec3::new(2.0, 3.0, 4.0)).unwrap();
        let stop = solidcraft_smlib::stop::Stop::new();
        let ask = || body.spun_profile(Vec3::ZERO, Vec3::Z, &Plane::XZ, 240);
        assert!(!ask().unwrap().unwrap().is_empty());
        stop.stop();
        let made = stop.within(ask);
        assert!(matches!(made, Err(KernelError::Stopped(_))), "{made:?}");
    }

    /// Cancelled and out-of-fuel work reaches the caller as `Stopped`, in the words a failure had:
    /// a caller tells it from a refusal and passes it on. A re-entered call stays `Failed`, as
    /// before, so the callers that fall back from a failure still do. The rest keep their kinds.
    #[test]
    fn stopped_work_survives_the_adapter_as_stopped() {
        let what = "walls between faces";
        for e in [solidcore_ops::Error::Cancelled, solidcore_ops::Error::OutOfFuel { op: "offset_walls", spent: 10, limit: 5 }] {
            let words = format!("{what}: {e}");
            assert_eq!(ops_failure(what, e), KernelError::Stopped(words));
        }
        let e = solidcore_ops::Error::Reentered;
        assert_eq!(ops_failure(what, e.clone()), KernelError::Failed(format!("{what}: {e}")));
        assert_eq!(ops_failure(what, solidcore_ops::Error::Cancelled).to_string(), "the operation failed: walls between faces: cancelled");
        assert!(matches!(ops_failure(what, solidcore_ops::Error::Degenerate), KernelError::Failed(_)));
        assert!(matches!(ops_failure(what, solidcore_ops::Error::Argument), KernelError::Invalid(_)));
        assert!(matches!(section_failure(what, solidcore_ops::Error::Cancelled), KernelError::Stopped(_)));
    }

    /// Two boxes' faces parallel to the section and off it are said not to reach it; a zero or
    /// not finite direction and a tolerance that is not finite and positive are `Invalid`.
    #[test]
    fn a_section_the_faces_do_not_reach_or_cannot_be_read_is_refused() {
        let face_at = |b: &Body, x: f64| {
            (0..b.face_count())
                .find(|&f| b.face_square_level(f, [1.0, 0.0, 0.0].into(), [x, 0.0, 0.0].into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9))
                .unwrap()
        };
        let a = crate::box_solid(Vec3::new(0.0, -5.0, -5.0), Vec3::new(1.0, 5.0, 5.0)).unwrap();
        let b = crate::box_solid(Vec3::new(2.0, -5.0, -5.0), Vec3::new(3.0, 5.0, 5.0)).unwrap();
        let (fa, fb) = (face_at(&a, 1.0), face_at(&b, 2.0));
        let section = |origin: [f64; 3], along: [f64; 3], tol: f64| a.nearest_in_section(fa, &b, fb, origin, along, tol);
        assert_eq!(section([-1.0, 0.0, 0.0], [1.0, 0.0, 0.0], 1e-9).unwrap(), SectionNearest::OffSection);
        // across the gap at y = 0: the faces' points 1 apart
        match section([1.5, 0.0, 0.0], [0.0, 1.0, 0.0], 1e-9).unwrap() {
            SectionNearest::Found { gap, .. } => assert!((gap - 1.0).abs() < 1e-9, "{gap}"),
            other => panic!("{other:?}"),
        }
        for (along, tol) in [([0.0; 3], 1e-9), ([f64::NAN, 0.0, 0.0], 1e-9), ([1.0, 0.0, 0.0], f64::INFINITY), ([1.0, 0.0, 0.0], 0.0)] {
            assert!(matches!(section([1.5, 0.0, 0.0], along, tol), Err(KernelError::Invalid(_))), "{along:?} {tol}");
        }
    }
}
