use serde::Serialize;
use solidcraft_geom::prelude::*;
use solidcraft_geom::{Aabb3, Mesh};
use solidcraft_kernel_api::HeldBody;
use solidcraft_kernel_services::form_pull::form_clearance::{Answer, Clearance, FormCage, Raises, Want, Why};
use solidcraft_values::Vec3;
use solidcraft_values::wire::Arr;

use scx_brep::{EdgeId, EdgeShape, Entity, EntityKind, FaceId, VertexId};
use scx_num::units::Length;
use scx_num::vector3d::{Point3, Vec3 as XVec3};

use crate::history::BodyHistory;
use crate::{EdgeOnFace, KernelError, OpenStretch, Result, SideEdges};

#[path = "planar_regularize.rs"]
mod planar_regularize;
#[path = "planar_sources.rs"]
mod planar_sources;
#[path = "shell_groups.rs"]
pub(crate) mod shell_groups;

/// A body's kernel form ([`Body::kernel_forms`]) without the body: it keeps neither. An exact
/// body's form is its scx B-rep, shared by the body's clones.
#[derive(Clone, Debug)]
pub struct KernelForms {
    held: Option<std::sync::Weak<dyn HeldBody>>,
}

impl KernelForms {
    /// Whether the form is gone: no body keeps it any more (always, for a mesh body's).
    pub fn gone(&self) -> bool {
        self.held.as_ref().is_none_or(|w| w.strong_count() == 0)
    }
}

/// One body asked many questions in a row, where each may depend on the last answer: where rays
/// meet its faces and where points lie ([`Body::queries`]). Each answer is the one the
/// body's own call gives; a kernel keeps what a question sets up for the next. A question that
/// fails leaves the others as they were.
pub trait BodyQueries {
    /// Every point where the ray from `origin` along `direction` meets a face, nearest first.
    ///
    /// # Errors
    /// Those of [`Body::face_hits_by_ray`].
    fn face_hits_by_ray(&mut self, origin: [f64; 3], direction: [f64; 3]) -> Result<Vec<solidcraft_kernel_api::FaceHit>>;

    /// Where `point` lies against the body.
    ///
    /// # Errors
    /// Those of [`Body::classify_point`].
    fn classify_point(&mut self, point: Vec3) -> Result<PointClass>;
}

/// A solid or sheet body as its kernel holds it, or a mesh body (triangles only, like an imported
/// 3MF or STL: it renders, measures and exports, but B-rep features cannot use it). Cheap to
/// clone; never mutated in place.
///
/// A B-rep body is an scx body ([`crate::scx::ScxBody`]) held behind [`HeldBody`]; kernel code
/// reaches it through [`Body::scx`]. Faces, edges and vertices are numbered by their position in
/// scx's live id order ([`crate::scx::Ids`]), which history, naming and meshes use.
#[derive(Clone)]
pub struct Body {
    /// The body as its kernel holds it. `None` for a mesh body.
    pub(crate) held: Option<std::sync::Arc<dyn HeldBody>>,
    /// The scx body another kernel's body hands over ([`crate::scx::handover::take`]), taken on
    /// first use by [`Body::scx_held`] and shared by clones.
    pub(crate) taken: std::sync::Arc<std::sync::OnceLock<std::result::Result<Taken, solidcraft_kernel_api::BackendError>>>,
    /// Bounding-box diagonal, measured when the body was made; 0 means "not measured". Every
    /// kernel tolerance is a fraction of it.
    pub(crate) size: f64,
    /// Mass properties `(volume, area, centroid)` measured on first use and shared by clones;
    /// reset on rigid moves because the centroid moves.
    pub(crate) mass: std::sync::Arc<std::sync::Mutex<Option<(f64, f64, Vec3)>>>,
    /// The last volume measured for this body, shared by clones and rigidly moved copies.
    pub(crate) volume: std::sync::Arc<std::sync::Mutex<Option<f64>>>,
    /// [`crate::volume_to_say`]'s answer, a refusal included, so that no body is measured for a
    /// message twice; shared by clones.
    pub(crate) said_volume: std::sync::Arc<std::sync::OnceLock<std::result::Result<crate::SaidVolume, crate::Unsaid>>>,
    /// The exact box ([`Body::exact_bounds`]), measured on first use and shared by clones.
    pub(crate) bounds: std::sync::Arc<std::sync::Mutex<Option<Aabb3>>>,
    /// Set on a rigidly moved copy: the body it was moved from, whose exact box is measured once
    /// for all its copies ([`Body::conservative_bounds`]).
    pub(crate) placed: Option<std::sync::Arc<PlacedFrom>>,
    /// The body's topology in its own indices ([`Body::topology`]), read on first use and
    /// shared by clones and rigidly moved copies.
    pub(crate) topo: std::sync::Arc<std::sync::OnceLock<crate::topology::Topology>>,
    /// The largest of the body's tolerance and its edges' ([`Body::ray_tolerance`]).
    pub(crate) ray_tolerance: std::sync::Arc<std::sync::OnceLock<f64>>,
    /// The exact area of each face ([`Body::face_area`]) once measured, by face index (`None`:
    /// not measured yet), shared by clones and by rigidly moved copies because a rigid motion
    /// keeps every face's area (#23681).
    pub(crate) face_areas: std::sync::Arc<std::sync::Mutex<Vec<Option<f64>>>>,
    /// Set for mesh bodies (`held` is then `None`).
    pub(crate) mesh: Option<std::sync::Arc<crate::meshbody::TriMesh>>,
    /// Display colour (linear RGB 0..1) from an imported file; operations drop it.
    pub(crate) color: Option<[f32; 3]>,
    /// Opacity and face colours for export (set by the document; operations drop it).
    pub(crate) paint: Option<std::sync::Arc<Paint>>,
    /// Lines the user split faces along (Split Face), as polylines: export keeps the faces on
    /// either side apart where it would otherwise join pieces of one surface.
    pub(crate) splits: Option<std::sync::Arc<Vec<Vec<Vec3>>>>,
    /// Exact construction/import source identities, in this body's face order.
    pub(crate) face_sources: Option<std::sync::Arc<Vec<Option<FaceSource>>>>,
    /// Sticky transient veto: authored face boundaries must survive later rebuilds.
    pub(crate) regularization_protected: bool,
    /// Exact history of the operation that made this body, relative to that operation's
    /// operands; `None` when the operation does not report one.
    pub(crate) history: Option<std::sync::Arc<crate::history::History>>,
    /// A placed copy of a body that another body shows already (an instance of a part a STEP
    /// assembly lists many times): its display mesh is that body's, placed by the matrix, so the
    /// part is meshed once rather than once per instance. Dropped by anything that changes what
    /// the body shows (its geometry is never changed in place).
    pub(crate) display_of: Option<std::sync::Arc<(std::sync::Arc<SharedDisplay>, [[f64; 4]; 4])>>,
    /// Meshes of this body kept for reuse, set by [`Body::keeping_meshes`]: a check that
    /// intersects one large body with many small ones meshes it at the same tolerance each time.
    pub(crate) meshes: Option<std::sync::Arc<MeshMemo>>,
    /// The constant-radius rounds that made this body from another, when they did
    /// ([`crate::blend_corner::Rounds`]): a later round at a corner where they meet blends them
    /// again with it. A move that keeps lengths carries them ([`crate::blend_corner::moved_rounds`]);
    /// anything else that makes a body leaves them out, and so does every new history: the rounds
    /// are over the body its history is over, unless they carry their own step.
    pub(crate) rounds: Option<std::sync::Arc<crate::blend_corner::RoundsOf>>,
    /// The axes of the round faces Offset Face extended to make this body
    /// ([`crate::extended_rounds`]). Left out as `rounds` is, and never saved.
    pub(crate) rounds_extended: Option<std::sync::Arc<Vec<([f64; 3], [f64; 3])>>>,
    /// The physical material an export states for the body ([`Body::with_material`]); set by the
    /// document on export copies, dropped by operations.
    pub(crate) material: Option<std::sync::Arc<PhysicalMaterial>>,
}

/// The body a rigidly moved copy shows, and the motion that placed it. It does not keep that body:
/// a copy that outlives it, its box not measured by then, is measured itself.
#[derive(Debug)]
pub(crate) struct PlacedFrom {
    held: std::sync::Weak<dyn HeldBody>,
    /// The source body's own box ([`Body::exact_bounds`]), shared with it.
    bounds: std::sync::Arc<std::sync::Mutex<Option<Aabb3>>>,
    motion: crate::placement::Rigid,
}

impl PlacedFrom {
    /// The source body's exact box turned into place, and whether it is the copy's own exact box:
    /// it is where no turn is off the axes. `None` where the source has no box or is gone.
    fn bounds(&self) -> Option<(Aabb3, bool)> {
        let mut slot = self.bounds.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let source = match *slot {
            Some(b) => b,
            None => {
                let held = self.held.upgrade()?;
                let body = held.as_any().downcast_ref::<crate::scx::ScxBody>()?;
                let b = tight_box(body.brep()).ok()?;
                *slot = Some(b);
                b
            }
        };
        self.motion.transform_aabb(source).map(|b| (b, self.motion.is_axis_aligned()))
    }
}

/// A physical material as a STEP file states it (the CAx-IF practice for material identification
/// and density): its name and its density in g/cm³ (main's #25169).
#[derive(Clone, Debug, PartialEq)]
pub struct PhysicalMaterial {
    pub name: String,
    /// Density (g/cm³).
    pub density: f64,
}

/// The box of the values scx reaches on `body` ([`Body::exact_bounds`]).
fn tight_box(body: &scx_brep::Brep) -> Result<Aabb3> {
    let got = crate::scx::with_cx(|cx| scx_bodyq::tight_body_boxes(body, cx)).map_err(|e| bodyq_error("exact bounds", e))?;
    // The box of the values scx reached on the body (within its search tolerance, a
    // thousandth of the zone): its certified box is grown by the zone and by each
    // entity's accuracy, up to 1e-6 mm past a cope's curved face.
    let (lo, hi) = (sp(got.inner.min()), sp(got.inner.max()));
    if lo.is_finite() && hi.is_finite() && lo.x <= hi.x && lo.y <= hi.y && lo.z <= hi.z {
        Ok(Aabb3 { min: lo, max: hi })
    } else {
        // No value reached: the certified box less the zone it is grown by.
        let zone = body.resolution().zone().mm();
        let (lo, hi) = (sp(got.outer.min()), sp(got.outer.max()));
        let z = Vec3::new(zone, zone, zone);
        let (lo2, hi2) = (lo + z, hi - z);
        Ok(if lo2.x <= hi2.x && lo2.y <= hi2.y && lo2.z <= hi2.z { Aabb3 { min: lo2, max: hi2 } } else { Aabb3 { min: lo, max: hi } })
    }
}

/// How far `body` reaches along the normal of the plane through `origin` with axes `x` and `y`, from
/// it: `[low, high]`, the values scx reaches on it ([`tight_box`]) in the plane's own frame. Not
/// `scx_bodyq::levels_along`, whose span is grown by the zone to hold the body.
pub(crate) fn reach_along(body: &scx_brep::Brep, origin: Point3, x: XVec3, y: XVec3) -> Result<[f64; 2]> {
    let refused = |e: &dyn std::fmt::Debug| KernelError::Invalid(format!("the body's reach along the plane's normal can't be measured: {e:?}"));
    let to_plane = scx_num::math::Affine::into_plane_frame(origin, x, y).map_err(|e| refused(&e))?;
    let doc = scx_brep::Document::default();
    let mut draft = body.edit();
    draft.transform(&to_plane, &doc).map_err(|e| refused(&e))?;
    let (moved, _) = draft.finish(&doc).map_err(|e| refused(&e))?;
    let reach = tight_box(&moved)?;
    Ok([reach.min.z, reach.max.z])
}

/// What tells apart tied face pieces after their area centroids ([`Body::face_order_ties`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceOrderTies {
    /// The mean of the face's vertices, summed in sorted order; `None` for a face with none.
    pub vertex_mean: Option<Vec3>,
    /// The face's surface point at the middle of its parameter box.
    pub uv_middle: Option<Vec3>,
    /// How many loops bound the face (a loop of one vertex included).
    pub loops: usize,
    /// How many edge uses its loops have.
    pub edges: usize,
}

/// How many faces and edges, and the volume (mm³) where it was measured already: never the geometry,
/// which made one failing test's message 3.6 GB.
impl std::fmt::Debug for Body {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let volume = self.volume.try_lock().ok().and_then(|v| *v);
        let volume = volume.or_else(|| self.mass.try_lock().ok().and_then(|m| (*m).map(|(volume, ..)| volume)));
        let mut out = f.debug_struct(if self.is_mesh() { "MeshBody" } else { "Body" });
        out.field("faces", &self.face_count()).field("edges", &self.edge_count());
        if let Some(volume) = volume {
            out.field("volume", &volume);
        }
        out.finish()
    }
}

impl Body {
    /// A body with `held` (or a mesh) and nothing else set.
    pub(crate) fn bare(held: Option<std::sync::Arc<dyn HeldBody>>, mesh: Option<std::sync::Arc<crate::meshbody::TriMesh>>) -> Body {
        // The size the tolerances scale with (a display chord is a thousandth of it): scx's
        // `Brep::span`, the pin's measure (the box of the vertices and of points along each edge),
        // not scx's bounding box, which grows each face by its accuracy (a circle's control net)
        // and so planned a coarser display than the pin's (sc-911 G17, scx PF4710/MTS1). The tight
        // box is measured when asked ([`Body::exact_bounds`]).
        let scx = held.as_deref().and_then(|h| h.as_any().downcast_ref::<crate::scx::ScxBody>());
        let size = match scx {
            Some(b) => b.brep().span(),
            // Another kernel's body: the box its kernel gives, so its size needs no handover.
            None => {
                held.as_deref().and_then(HeldBody::bounds).map_or(0.0, |[lo, hi]| Vec3::new(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]).length())
            }
        };
        Body {
            held,
            taken: std::sync::Arc::default(),
            size: if size.is_finite() { size.max(0.0) } else { 0.0 },
            mass: std::sync::Arc::new(std::sync::Mutex::new(None)),
            volume: std::sync::Arc::default(),
            said_volume: std::sync::Arc::default(),
            bounds: std::sync::Arc::new(std::sync::Mutex::new(None)),
            placed: None,
            topo: std::sync::Arc::default(),
            ray_tolerance: std::sync::Arc::default(),
            face_areas: std::sync::Arc::default(),
            mesh,
            color: None,
            paint: None,
            splits: None,
            face_sources: None,
            regularization_protected: false,
            history: None,
            display_of: None,
            meshes: None,
            material: None,
            rounds: None,
            rounds_extended: None,
        }
    }

    /// A body a kernel holds in its own form ([`HeldBody`]), with the history the kernel gave
    /// for the operation that made it ([`Body::kernel_history`]) in the body's indices. The
    /// origins are not checked against the operands here (only the operation knows them):
    /// [`Body::with_kernel_history`] and [`Body::with_history`] check them.
    pub fn held(body: std::sync::Arc<dyn HeldBody>) -> Body {
        let mut b = Body::bare(Some(body), None);
        match b.kernel_history(None) {
            Some(Ok(h)) => b.history = Some(std::sync::Arc::new(h)),
            Some(Err(e)) => log::debug!("no history: {e}"),
            None => {}
        }
        b
    }

    /// A body scx made ([`crate::scx::ScxBody`]), with the history that made it.
    pub(crate) fn of_scx(body: crate::scx::ScxBody) -> Body {
        Body::held(std::sync::Arc::new(body))
    }

    /// A body of the scx body `brep`, with no history.
    pub fn of_brep(brep: scx_brep::Brep) -> Body {
        Body::of_scx(crate::scx::ScxBody::hold(brep))
    }

    /// A mesh body of `mesh`.
    pub(crate) fn of_mesh(mesh: crate::meshbody::TriMesh) -> Body {
        Body::bare(None, Some(std::sync::Arc::new(mesh)))
    }

    /// The body as its kernel holds it; `None` for a mesh body.
    pub fn held_body(&self) -> Option<&dyn HeldBody> {
        self.held.as_deref()
    }

    /// Whether a kernel other than scx holds the body (the opt-in measurement backend): what
    /// main's app code asks as `held_body().is_some()`, whose own kernel held its bodies apart.
    /// An scx body and a mesh body are held by no other kernel.
    pub fn held_elsewhere(&self) -> bool {
        self.held.as_deref().is_some_and(|h| h.as_any().downcast_ref::<crate::scx::ScxBody>().is_none())
    }

    /// The body as scx holds it, for kernel code that calls scx directly. A mesh body is refused.
    /// A body another kernel holds is handed over to scx through the neutral model, else STEP
    /// ([`crate::scx::handover::take`]), and refused as unsupported when it gives neither.
    pub fn scx(&self) -> Result<&scx_brep::Brep> {
        self.scx_held().map(crate::scx::ScxBody::brep)
    }

    /// Whether this body is a sweep whose walls fold through themselves round a bend tighter
    /// than its profile reaches (`scx_paths::SweepFold::Allow`): only a cut may take it
    /// ([`crate::FOLDED_SWEEP`] otherwise).
    pub fn is_folded_sweep(&self) -> bool {
        self.held.as_deref().and_then(|h| h.as_any().downcast_ref::<crate::scx::ScxBody>()).is_some_and(|b| b.folded.is_some())
    }

    /// The scx body as SolidCraft holds it (its body, history and ids), for kernel code that
    /// calls scx directly; refused as [`Body::scx`] refuses.
    pub fn scx_held(&self) -> Result<&crate::scx::ScxBody> {
        let held = self.held.as_deref().ok_or_else(|| KernelError::Invalid("a mesh body has no B-rep".into()))?;
        if let Some(b) = held.as_any().downcast_ref::<crate::scx::ScxBody>() {
            return Ok(b);
        }
        Ok(&self.handed_over(held)?.body)
    }

    /// `held` (this body's, another kernel's) taken over by scx through the neutral model or
    /// STEP, once, shared by clones.
    pub(crate) fn handed_over(&self, held: &dyn HeldBody) -> std::result::Result<&Taken, solidcraft_kernel_api::BackendError> {
        self.taken.get_or_init(|| crate::scx::handover::take(held)).as_ref().map_err(Clone::clone)
    }

    /// The scx body another kernel's body handed over, with its kernel's ids of the faces and
    /// edges ([`crate::scx::handover::take`]), once [`Body::scx_held`] has taken it.
    pub fn taken(&self) -> Option<&Taken> {
        self.taken.get().and_then(|t| t.as_ref().ok())
    }

    /// The scx id of face `index` (its position in the body's face order, [`crate::scx::Ids`]).
    pub fn face_id(&self, index: usize) -> Result<FaceId> {
        self.scx_held()?.ids().faces.get(index).copied().ok_or_else(|| KernelError::Invalid(format!("no face {index}")))
    }

    /// The scx id of edge `index` (its position in the body's edge order).
    pub fn edge_id(&self, index: usize) -> Result<EdgeId> {
        self.scx_held()?.ids().edges.get(index).copied().ok_or_else(|| KernelError::Invalid(format!("no edge {index}")))
    }

    /// The scx id of vertex `index` (its position in the body's vertex order).
    pub fn vertex_id(&self, index: usize) -> Result<VertexId> {
        self.scx_held()?.ids().vertices.get(index).copied().ok_or_else(|| KernelError::Invalid(format!("no vertex {index}")))
    }

    /// The live face, edge and vertex ids in the body's order; `None` for a mesh body or one
    /// another kernel holds.
    pub fn ids(&self) -> Option<&crate::scx::Ids> {
        self.scx_held().ok().map(crate::scx::ScxBody::ids)
    }

    /// The index of scx face `f` in this body's face order.
    pub fn face_index(&self, f: FaceId) -> Option<usize> {
        self.ids()?.face_index(f)
    }

    /// The index of scx edge `e` in this body's edge order.
    pub fn edge_index(&self, e: EdgeId) -> Option<usize> {
        self.ids()?.edge_index(e)
    }

    /// The index of scx vertex `v` in this body's vertex order.
    pub fn vertex_index(&self, v: VertexId) -> Option<usize> {
        self.ids()?.vertex_index(v)
    }

    /// Whether the body is a mesh body.
    pub fn is_mesh(&self) -> bool {
        self.mesh.is_some()
    }

    /// The body with `tol` (mm) stated as the accuracy of every edge and vertex, as an import
    /// states its file's tolerance (the body's resolution stays the default document's).
    pub fn with_stated_tolerance(&self, tol: f64) -> Result<Body> {
        use scx_num::cert::{Basis, Recorded};
        use scx_num::units::{Accuracy, Length};
        let brep = self.scx()?;
        let acc = Accuracy::new(Length::from_mm(tol)).ok_or_else(|| KernelError::Invalid(format!("no accuracy of {tol} mm")))?;
        let stated = std::sync::Arc::new(Recorded { acc, basis: Basis::Stated });
        let mut draft = brep.edit();
        for e in brep.edges().map(|e| e.id()).collect::<Vec<_>>() {
            if let Some(g) = draft.edge_mut(e) {
                g.accuracy = Some(std::sync::Arc::clone(&stated));
            }
        }
        for v in brep.vertices().map(|v| v.id()).collect::<Vec<_>>() {
            if let Some(r) = draft.vertex_mut(v) {
                r.accuracy = Some(std::sync::Arc::clone(&stated));
            }
        }
        let (done, _) = draft.finish(&scx_brep::Document::default()).map_err(|e| KernelError::Invalid(format!("stated tolerance: {e}")))?;
        Ok(Body::of_brep(done))
    }
}

/// The scx body another kernel's body handed over, with its ids mapped.
pub use crate::scx::handover::Received as Taken;

/// `given` (another kernel's history, in its ids) in the ids of `taken`'s scx form (face and edge
/// indices). Each of its faces and edges must have become exactly one: a split one would need its
/// origins shared, which is not guessed.
fn foreign_history(given: &solidcraft_kernel_api::HeldHistory, taken: &Taken) -> Result<solidcraft_kernel_api::HeldHistory> {
    let ids = taken.body.ids();
    let one = |what: &str, id: u64, found: Vec<usize>| -> Result<u64> {
        match found.as_slice() {
            [i] => Ok(*i as u64),
            [] => Err(KernelError::Failed(format!("handed over: {what} {id} of the history has no counterpart"))),
            _ => Err(KernelError::Failed(format!("handed over: {what} {id} of the history became {} {what}s", found.len()))),
        }
    };
    let faces = given
        .faces
        .iter()
        .map(|(id, prov)| {
            let found = taken.faces.iter().filter(|(o, _)| o == id).filter_map(|(_, f)| ids.face_index(*f)).collect();
            Ok((one("face", *id, found)?, prov.clone()))
        })
        .collect::<Result<Vec<_>>>()?;
    // An edge that became a collapsed one (another kernel's own edge at a pole) has no index.
    let collapsed = |e: &EdgeId| taken.body.brep().edge(*e).is_some_and(|e| matches!(e.shape(), EdgeShape::Collapsed));
    let edges = given
        .edges
        .iter()
        .filter_map(|(id, origins)| {
            let of = || taken.edges.iter().filter(|(o, _)| o == id).map(|(_, e)| e);
            if of().next().is_some() && of().all(collapsed) {
                return None;
            }
            let found = of().filter_map(|e| ids.edge_index(*e)).collect();
            Some(one("edge", *id, found).map(|id| (id, origins.clone())))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(solidcraft_kernel_api::HeldHistory { operands: given.operands, faces, edges })
}

/// The work one query of a body may do (scx's budget units): generous, yet bounded.
const WORK: u64 = 1 << 28;

/// A budget and the stop for one scx query.
pub(crate) fn work() -> (scx_num::budget::Budget, crate::scx::CallStop) {
    (scx_num::budget::Budget::new(WORK), crate::scx::call_stop())
}

/// scx's failure to integrate a face for `what`: stopped, or failed with its reason.
fn unmeasured_face(what: &str, e: &scx_mass::MassError) -> KernelError {
    match e {
        scx_mass::MassError::Cancelled => KernelError::Stopped(format!("{what} cancelled")),
        e => KernelError::Failed(format!("{what}: {e:?}")),
    }
}

/// The spec [`Body::edge_points`] samples an edge of `b` under: within `chord` of its curve and
/// turning at most [`DISPLAY_ANGLE`] a segment.
fn edge_spec(b: &scx_brep::Brep, chord: f64) -> Result<scx_tess::TessSpec> {
    scx_tess::TessSpec::new(Length::from_mm(crate::mesh_cache::finest_chord(chord.max(1e-6), b.resolution())), b.resolution())
        .and_then(|s| s.with_angle(DISPLAY_ANGLE))
        .map_err(|e| KernelError::Invalid(format!("edge points: {e}")))
}

/// A SolidCraft point as scx's.
pub(crate) fn xp(v: Vec3) -> Point3 {
    Point3::new(v.x, v.y, v.z)
}

/// A SolidCraft vector as scx's.
pub(crate) fn xv(v: Vec3) -> XVec3 {
    XVec3::new(v.x, v.y, v.z)
}

/// An scx point as SolidCraft's.
pub(crate) fn sp(p: Point3) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

/// An scx vector as SolidCraft's.
pub(crate) fn sv(v: XVec3) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

/// A query of scx_bodyq's error as the kernel's: a refusal is invalid input, anything else the
/// query's failure.
pub(crate) fn bodyq_error(what: &str, e: scx_bodyq::BodyqError) -> KernelError {
    match e {
        scx_bodyq::BodyqError::Refused(r) => KernelError::Invalid(format!("{what}: {r:?}")),
        scx_bodyq::BodyqError::Defect(d) => KernelError::Internal(format!("{what}: {d:?}")),
        // Stopped, it says nothing of the body.
        scx_bodyq::BodyqError::Cancelled => KernelError::Stopped(format!("{what} cancelled")),
        e => KernelError::Failed(format!("{what}: {e:?}")),
    }
}

/// Why scx's Form clearance gave no answer. "Not proved" isn't among these: it's an answer.
fn clearance_error(what: &str, e: scx_forms_clearance::ClearanceError) -> KernelError {
    use scx_forms_clearance::ClearanceError as E;
    match e {
        E::Body(e) => bodyq_error(what, e),
        E::Cancelled => KernelError::Stopped(format!("{what} cancelled")),
        e @ (E::Invalid { .. } | E::Cage(_)) => KernelError::Invalid(format!("{what}: {e}")),
    }
}

/// The app counts the looks down from scx's own first allowance.
const _: () = assert!(solidcraft_kernel_services::form_pull::form_clearance::MAX_LOOKS == scx_forms_clearance::MAX_LOOKS);

fn scx_want(want: Want) -> scx_forms_clearance::Want {
    scx_forms_clearance::Want { offset: want.offset, tolerance: want.tolerance }
}

/// The meshes made of one body (see [`Body::keeping_meshes`]), or its plans (see
/// [`Body::keeping_plans`]), by tolerance and angle. They answer only for that body: a copy
/// whose body was replaced makes its own.
#[derive(Debug)]
pub(crate) struct MeshMemo {
    body: std::sync::Arc<scx_brep::Brep>,
    made: Remembered,
    /// Meshes are kept ([`Body::keeping_meshes`]).
    meshes: bool,
    /// Plans are kept ([`Body::keeping_plans`]).
    pub(crate) plans: Option<Remembered<scx_tess::TessPlan>>,
}

/// Meshes a [`MeshMemo`] keeps at most (the oldest goes first).
const MEMO_MESHES: usize = 4;

/// Meshes (or their plans) kept for reuse, by tolerance (see [`remembered`]).
type Remembered<T = Mesh> = std::sync::Mutex<Vec<((u64, u64), std::sync::Arc<T>)>>;

/// The mesh (or plan) at `t` from `kept`, made by `make` and kept (at most [`MEMO_MESHES`]) if
/// it isn't there. The lock is held while meshing: threads asking for the same mesh wait for it
/// rather than make it too.
fn remembered<T>(kept: &Remembered<T>, t: &MeshTolerance, make: impl FnOnce() -> Result<T>) -> Result<std::sync::Arc<T>> {
    let Ok(mut made) = kept.lock() else { return make().map(std::sync::Arc::new) };
    let key = t.key();
    if let Some((_, m)) = made.iter().find(|(k, _)| *k == key) {
        return Ok(m.clone());
    }
    let m = std::sync::Arc::new(make()?);
    if made.len() >= MEMO_MESHES {
        made.remove(0);
    }
    made.push((key, m.clone()));
    Ok(m)
}

/// The display mesh of a body that several placed copies show (see `Body::display_of`): the
/// body, and its mesh and plan once made.
#[derive(Debug)]
pub(crate) struct SharedDisplay {
    pub(crate) original: Body,
    meshes: Remembered,
    plans: Remembered<scx_tess::TessPlan>,
    /// The validity check's plans of the original ([`Body::unmeshed_faces`]), one per tolerance.
    check_plans: Remembered<scx_tess::TessPlan>,
    /// The original's sampled displays ([`Body::sampled_display`]), one per tolerance: every copy
    /// draws the one made for the part (PF5448).
    sampled: Remembered<crate::SampledDisplay>,
}

impl SharedDisplay {
    pub(crate) fn new(original: Body) -> Self {
        SharedDisplay {
            original: Body { display_of: None, meshes: None, ..original },
            meshes: std::sync::Mutex::new(Vec::new()),
            plans: std::sync::Mutex::new(Vec::new()),
            check_plans: std::sync::Mutex::new(Vec::new()),
            sampled: std::sync::Mutex::new(Vec::new()),
        }
    }

    /// The original's sampled display at `t`, made by `make` and kept for every copy. Made with
    /// the lock let go, unlike [`remembered`]: a copy's refinement, sampled finer on a thread of
    /// its own, never holds back another copy's display (#32123). Two copies asking at once may
    /// both make it; the first kept is the one given out.
    pub(crate) fn sampled_display(
        &self,
        t: &MeshTolerance,
        make: impl FnOnce(&Body) -> Result<crate::SampledDisplay>,
    ) -> Result<std::sync::Arc<crate::SampledDisplay>> {
        let key = t.key();
        let find = |kept: &[((u64, u64), std::sync::Arc<crate::SampledDisplay>)]| kept.iter().find(|(k, _)| *k == key).map(|(_, m)| m.clone());
        if let Some(made) = self.sampled.lock().ok().and_then(|kept| find(&kept)) {
            return Ok(made);
        }
        let made = std::sync::Arc::new(make(&self.original)?);
        let Ok(mut kept) = self.sampled.lock() else { return Ok(made) };
        if let Some(first) = find(&kept) {
            return Ok(first);
        }
        if kept.len() >= MEMO_MESHES {
            kept.remove(0);
        }
        kept.push((key, made.clone()));
        Ok(made)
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

/// `plan` moved by the rotation and translation `m` (by columns, the translation in `m[3]`):
/// scx-tess-model's `TessPlan::transformed`, so a part placed many times is planned once.
///
/// # Errors
/// What scx refuses: a motion that does not move one of the plan's forms.
pub fn transformed_plan(plan: &scx_tess::TessPlan, m: &[[f64; 4]; 4]) -> Result<scx_tess::TessPlan> {
    plan.transformed(&affine_of(m)).map_err(|e| KernelError::Failed(format!("moved display plan: {e:?}")))
}

/// The rigid matrix `t` (by columns, translation in `t[3]`) as scx's affine map.
pub(crate) fn affine_of(t: &[[f64; 4]; 4]) -> scx_num::math::Affine {
    let col = |j: usize| XVec3::new(t[j][0], t[j][1], t[j][2]);
    scx_num::math::Affine::from_axes(col(0), col(1), col(2), Point3::new(t[3][0], t[3][1], t[3][2]))
}

/// `b` then `a`, both column-major 4x4 matrices: the motion that moves by `b` first.
fn then(b: &[[f64; 4]; 4], a: &[[f64; 4]; 4]) -> [[f64; 4]; 4] {
    let mut out = [[0.0; 4]; 4];
    for (j, col) in out.iter_mut().enumerate() {
        for (i, v) in col.iter_mut().enumerate() {
            *v = (0..4).map(|k| a[k][i] * b[j][k]).sum();
        }
    }
    out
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

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum FaceSource {
    ExtrudeSide {
        segment: solidcraft_values::Seg2,
        plane: Option<solidcraft_values::Plane>,
        coalesced: bool,
    },
    CertifiedExtrudeSide {
        producer: u64,
        sketch: u64,
        curve: String,
        plane: Option<solidcraft_values::Plane>,
    },
    ExtrudeCap {
        high: bool,
        region: solidcraft_values::Region2,
        plane: solidcraft_values::Plane,
    },
    CertifiedExtrudeCap {
        producer: u64,
        sketch: u64,
        high: bool,
        outer: Vec<String>,
        holes: Vec<Vec<String>>,
        plane: solidcraft_values::Plane,
    },
    Box {
        producer: Option<u64>,
        axis: u8,
        high: bool,
        plane: solidcraft_values::Plane,
    },
    /// A cylinder primitive's cap: `high` at the far end (its `top`), else at the base.
    CylinderCap {
        producer: u64,
        high: bool,
        plane: solidcraft_values::Plane,
    },
    ShellPlanar {
        producer: Option<u64>,
        source: Box<FaceSource>,
        inner: bool,
        plane: solidcraft_values::Plane,
    },
    Imported {
        item: u64,
        face: u64,
        payload_sha256: Option<String>,
        producer: Option<u64>,
    },
}

pub type CapSignature = (Vec<String>, Vec<Vec<String>>);
type FaceSources = std::sync::Arc<Vec<Option<FaceSource>>>;

impl FaceSource {
    /// Whether the source holds a plane, which a move moves.
    fn has_plane(&self) -> bool {
        match self {
            Self::ExtrudeSide { plane, .. } | Self::CertifiedExtrudeSide { plane, .. } => plane.is_some(),
            Self::ExtrudeCap { .. } | Self::CertifiedExtrudeCap { .. } | Self::Box { .. } | Self::CylinderCap { .. } | Self::ShellPlanar { .. } => {
                true
            }
            Self::Imported { .. } => false,
        }
    }

    fn plane_mut(&mut self) -> Option<&mut solidcraft_values::Plane> {
        match self {
            Self::ExtrudeSide { plane, .. } | Self::CertifiedExtrudeSide { plane, .. } => plane.as_mut(),
            Self::ExtrudeCap { plane, .. }
            | Self::CertifiedExtrudeCap { plane, .. }
            | Self::Box { plane, .. }
            | Self::CylinderCap { plane, .. }
            | Self::ShellPlanar { plane, .. } => Some(plane),
            Self::Imported { .. } => None,
        }
    }
}

/// How a body looks beyond its colour, for export: its opacity and its faces' own colours.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Paint {
    /// 1 = opaque.
    pub opacity: f32,
    pub faces: Vec<FacePaint>,
    /// The body colour's name in the file it came from (a STEP `COLOUR_RGB` name), if it had one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The presentation layer the body is exported on (a STEP `PRESENTATION_LAYER_ASSIGNMENT`):
    /// the browser folder it sits in, as a path (`Frame/Rails`), if it sits in one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
}

/// A face's own colour: the B-rep face index (`face_iter` order), sRGB as 0..1, opacity, and
/// its name in the file it came from, if it had one.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FacePaint {
    pub face: usize,
    pub color: [f32; 3],
    pub opacity: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// The most characters a colour name read from a file keeps (as a design look's name).
pub const COLOUR_NAME_MAX: usize = 128;

/// A colour name read from a file, made safe to show and keep: control characters dropped,
/// surrounding space trimmed, at most [`COLOUR_NAME_MAX`] characters. `None` when nothing is left.
pub fn colour_name(raw: &str) -> Option<String> {
    let cleaned: String = raw.chars().filter(|c| !c.is_control()).collect();
    let name: String = cleaned.trim().chars().take(COLOUR_NAME_MAX).collect();
    let name = name.trim_end();
    (!name.is_empty()).then(|| name.to_string())
}

/// A B-rep edge as seen by the rest of the application.
#[serde_with::serde_as]
#[derive(Clone, Debug, Serialize)]
pub struct EdgeInfo {
    pub index: usize,
    /// Polyline approximation.
    #[serde_as(as = "Vec<Arr>")]
    pub points: Vec<Vec3>,
    /// Point halfway along the polyline (used to re-find the edge).
    #[serde_as(as = "Arr")]
    pub mid: Vec3,
    pub length: f64,
}

/// A B-rep face.
#[serde_with::serde_as]
#[derive(Clone, Debug, Serialize)]
pub struct FaceInfo {
    pub index: usize,
    pub area: f64,
    #[serde_as(as = "Arr")]
    pub centroid: Vec3,
    /// Unit normal if the face is planar.
    #[serde_as(as = "Option<Arr>")]
    pub plane_normal: Option<Vec3>,
}

/// How closely [`Body::mesh`] follows the exact surfaces, and the facet angle a viewport draws
/// at: scx's tessellator's own.
pub use scx_tess::{DISPLAY_ANGLE, MeshTolerance};
/// What [`Body::export_mesh`] reports, and its default smallest angle.
pub use scx_tess::{MESH_MIN_ANGLE, PlanStats, ShapeLimit, Unshaped};

/// How [`Body::export_mesh`] meshes: the chord, the longest side asked and the smallest angle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshSpec {
    /// The farthest a facet or an edge segment may stand off the surface or curve it stands for
    /// (mm).
    pub chord: f64,
    /// The longest triangle side asked (mm); `None`: the tessellator's own.
    pub size: Option<f64>,
    /// The smallest angle refinement aims for (degrees).
    pub min_angle: f64,
}

impl MeshSpec {
    /// `chord`, no size asked and [`MESH_MIN_ANGLE`] (scx's radians, here in degrees).
    #[must_use]
    pub const fn chord(chord: f64) -> Self {
        MeshSpec { chord, size: None, min_angle: MESH_MIN_ANGLE.to_degrees() }
    }
}

/// How [`Body::export_mesh_with`] meshes each kind of face (#24520, #25950): scx's own.
pub use scx_tess::{CurvedFaces, FaceModes, PlanarFaces};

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
pub(crate) fn coarse_tolerance(span: f64) -> f64 {
    (span * 0.01).clamp(1e-3, 1.0)
}

/// Points across face `face` of `mesh`, its largest triangles first: each one's middle, then a
/// little inside each of its corners and sides, where a strip of the face may lie by itself.
fn points_across(mesh: &Mesh, face: usize) -> Vec<Vec3> {
    const TRIANGLES: usize = 64;
    let area = |[a, b, c]: &[Vec3; 3]| (*b - *a).cross(*c - *a).len();
    let mut own: Vec<[Vec3; 3]> = mesh
        .triangles
        .iter()
        .zip(&mesh.tri_face)
        .filter(|(_, f)| usize::try_from(**f).is_ok_and(|f| f == face))
        .filter_map(|(t, _)| mesh.tri(t))
        .collect();
    own.sort_by(|x, y| area(y).total_cmp(&area(x)));
    own.truncate(TRIANGLES);
    let middle = |[a, b, c]: &[Vec3; 3]| (*a + *b + *c) / 3.0;
    let mut out: Vec<Vec3> = own.iter().map(middle).collect();
    for share in [0.5, 0.02, 0.0002] {
        for t in &own {
            let (m, [a, b, c]) = (middle(t), *t);
            out.extend([a, b, c, (a + b) / 2.0, (b + c) / 2.0, (c + a) / 2.0].map(|p| p + (m - p) * share));
        }
    }
    out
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

/// How far a round's end edge may stand off the ball it ends on and still be read as that ball's
/// circle ([`Body::end_tangent_circle_projection`]): the pin's tolerance for the read (its
/// kernel-solidcore body.rs), ten times [`planar_edges_tolerance_at`]. The body's own zone is
/// tighter than the gap a variable round's end keeps (0.00064 mm on the 5-5-3 round, scx PF4616).
pub(crate) fn round_edge_tolerance_at(size: f64) -> f64 {
    (size * 1e-7).max(1e-9) * 100.0
}

/// Equal shared values: the same allocation (a clone of the body), else equal contents.
/// What [`Body::nearest_in_section`] finds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SectionNearest {
    /// Each face's point in the section, within `tol` of its plane, and their distance, settled
    /// to `tol`.
    Found {
        /// The first face's point, then the second's.
        points: [[f64; 3]; 2],
        /// Their distance.
        gap: f64,
    },
    /// A face with no nearest point, or no normal at one.
    NoAnswer,
    /// A face that does not reach the section: parallel to it off it, or trimmed short of it.
    OffSection,
    /// The distance not settled to `tol`.
    Unsettled,
}

/// A weak identity for a [`Body`] ([`Body::weak_identity`]): matches only the very same body
/// ([`Body::same`], by shared data) without keeping its scx body, mesh, paint, splits or face
/// sources alive, while preventing pointer reuse (ABA) as long as this key lives.
#[derive(Clone, Debug)]
pub struct WeakBodyIdentity {
    shape: WeakShape,
    color: Option<[f32; 3]>,
    paint: Option<std::sync::Weak<Paint>>,
    splits: Option<std::sync::Weak<Vec<Vec<Vec3>>>>,
    face_sources: Option<std::sync::Weak<Vec<Option<FaceSource>>>>,
    regularization_protected: bool,
}

/// What a [`WeakBodyIdentity`] holds of the body's shape: the shared scx body, another held body,
/// or the mesh.
#[derive(Clone, Debug)]
enum WeakShape {
    Scx(std::sync::Weak<scx_brep::Brep>),
    Held(std::sync::Weak<dyn HeldBody>),
    Mesh(std::sync::Weak<crate::meshbody::TriMesh>),
    None,
}

impl WeakBodyIdentity {
    /// Whether the referenced body's geometry (scx body or mesh) is still alive anywhere.
    pub fn is_alive(&self) -> bool {
        match &self.shape {
            WeakShape::Scx(w) => w.strong_count() > 0,
            WeakShape::Held(w) => w.strong_count() > 0,
            WeakShape::Mesh(w) => w.strong_count() > 0,
            WeakShape::None => true,
        }
    }

    /// Whether `body` is the very same body as the one this identity came from: its shape, paint,
    /// splits and face sources shared (by pointer), its colour and protection equal.
    pub fn matches(&self, body: &Body) -> bool {
        fn same<T: ?Sized>(w: &Option<std::sync::Weak<T>>, a: &Option<std::sync::Arc<T>>) -> bool {
            match (w, a) {
                (Some(w), Some(a)) => std::ptr::addr_eq(w.as_ptr(), std::sync::Arc::as_ptr(a)),
                (None, None) => true,
                _ => false,
            }
        }
        let shape = match (&self.shape, &body.held, &body.mesh) {
            (WeakShape::Scx(w), Some(h), _) => {
                h.as_any().downcast_ref::<crate::scx::ScxBody>().is_some_and(|b| std::ptr::eq(w.as_ptr(), std::sync::Arc::as_ptr(b.shared())))
            }
            (WeakShape::Held(w), Some(h), _) => {
                h.as_any().downcast_ref::<crate::scx::ScxBody>().is_none() && std::ptr::addr_eq(w.as_ptr(), std::sync::Arc::as_ptr(h))
            }
            (WeakShape::Mesh(w), None, Some(m)) => std::ptr::eq(w.as_ptr(), std::sync::Arc::as_ptr(m)),
            (WeakShape::None, None, None) => true,
            _ => false,
        };
        shape
            && self.color == body.color
            && same(&self.paint, &body.paint)
            && same(&self.splits, &body.splits)
            && same(&self.face_sources, &body.face_sources)
            && self.regularization_protected == body.regularization_protected
    }
}

fn same_shared<T: PartialEq>(a: &Option<std::sync::Arc<T>>, b: &Option<std::sync::Arc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b) || a == b,
        (None, None) => true,
        _ => false,
    }
}

/// The largest normal angle and curvature jump along one seam ([`Body::seam_extremes`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeamExtreme {
    /// The edge, by its index in the body.
    pub edge: usize,
    /// G1: the largest angle between the two faces' outward normals, degrees.
    pub normal_angle_deg: f64,
    /// G2: the largest jump of the normal sections' curvature across the seam, 1/mm.
    pub curvature_jump_per_mm: f64,
    /// Whether every station is within the angle and curvature tolerances. The gap is not
    /// judged: a fit sewn within its own tolerance may leave one past Inspect Continuity's.
    pub smooth_at_stations: bool,
    /// Whether the kernel proves the normals part by more than the angle tolerance somewhere.
    pub kink_proved: bool,
}

/// Every seam between two faces of a body, each with its extremes ([`Body::seam_extremes`]).
#[derive(Clone, Debug, PartialEq)]
pub struct SeamExtremes {
    /// The seams measured, in edge order.
    pub seams: Vec<SeamExtreme>,
    /// Seams between two faces of which no station measured, by edge index.
    pub unmeasured: Vec<usize>,
}

/// Where a ray first meets a body ([`Body::fire_ray`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayPick {
    /// The face it meets, by its index in the body (0 for a mesh body).
    pub face: usize,
    /// The edge it meets, when it passes through one.
    pub edge: Option<usize>,
    /// The vertex it meets, when it passes through one.
    pub vertex: Option<usize>,
    /// The point on the ray.
    pub point: Vec3,
    /// The face's outward unit normal there.
    pub normal: Vec3,
    /// The distance from the ray's origin to the point.
    pub depth: f64,
}

pub use solidcraft_kernel_api::PointClass;

/// Whether a face lies in a plane, for a sketch on it ([`Body::sketch_plane_of_face`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SketchPlane {
    Flat(solidcraft_values::Plane),
    NotFlat,
    /// The kernel was stopped or re-entered before it decided: not an answer to keep.
    Undecided,
}

/// The kind of surface a face lies on, as a person modelling would name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceKind {
    Plane,
    Cylinder,
    Cone,
    Sphere,
    Torus,
    /// A B-spline or NURBS surface, or a revolution of a spline.
    Freeform,
}

/// Boundary samples per curve piece of the faces' trims when a body is prepared for its outline
/// ([`Body::outline_prepared`]).
pub const OUTLINE_TRIM_SAMPLES: usize = 1024;

/// The relative accuracy [`Body::face_area`] asks scx for. Its estimate is cautious: on a
/// cut sphere 1e-6 already lands within 1e-15 of the exact area; 1e-8 keeps a margin for other
/// surfaces at about 2 ms for a sphere face (#22556).
pub const FACE_AREA_ACCURACY: f64 = 1e-8;

impl Body {
    /// Where vertex `vertex` is; `None` past the body's vertices.
    pub fn vertex_point(&self, vertex: usize) -> Option<Vec3> {
        let b = self.scx().ok()?;
        Some(sp(b.vertex(self.vertex_id(vertex).ok()?)?.point()))
    }

    /// The kind the kernel holds edge `edge` as ([`EdgeCurve::kind`]): a circle with its centre,
    /// axis (counter-clockwise from start to end), radius and span; [`EdgeCurveKind::Other`] past
    /// the edges and for a mesh body (main's `Body::edge_curve_kind`).
    pub fn edge_curve_kind(&self, edge: usize) -> EdgeCurveKind {
        self.edge_curve(edge).map_or(EdgeCurveKind::Other, |c| c.kind())
    }

    /// The curve edge `edge` runs on, over the edge ([`EdgeCurve`]); `None` past the body's
    /// edges, or for an edge collapsed to a point.
    pub fn edge_curve(&self, edge: usize) -> Option<EdgeCurve> {
        let held = self.scx_held().ok()?;
        let id = self.edge_id(edge).ok()?;
        let e = held.brep().edge(id)?;
        let EdgeShape::Curve { .. } = e.shape() else { return None };
        let [a, b] = e.ends();
        Some(EdgeCurve { body: held.shared().clone(), edge: id, closed: a == b })
    }

    /// Edge `edge`'s curve exactly, and the interval of it the edge runs over. `None` past the
    /// body's edges or for an edge collapsed to a point.
    pub fn edge_exact(&self, edge: usize) -> Option<(scx_curve::Curve, [f64; 2])> {
        let b = self.scx().ok()?;
        match b.edge(self.edge_id(edge).ok()?)?.shape() {
            EdgeShape::Curve { curve, interval } => Some((curve.clone(), [interval.min(), interval.max()])),
            EdgeShape::Collapsed => None,
        }
    }

    /// Face `face`'s surface exactly. `None` past the body's faces.
    pub fn face_exact(&self, face: usize) -> Option<scx_surface::Surface> {
        let b = self.scx().ok()?;
        Some(b.face(self.face_id(face).ok()?)?.surface().clone())
    }

    /// The knots along u and v and the rows of control points of face `face`'s surface, where that is
    /// a polynomial B-spline surface or is exactly one (an extruded spline). `None` for any other.
    pub fn face_spline(&self, face: usize) -> Option<(Vec<f64>, Vec<f64>, Vec<Vec<[f64; 3]>>)> {
        use scx_nurbs_surface::ParamAxis;
        let surface = self.face_exact(face)?;
        let net = match &surface {
            scx_surface::Surface::Nurbs(net) => net,
            scx_surface::Surface::Procedural(p) if p.net_pad() == 0.0 => p.net(),
            _ => return None,
        };
        if net.is_rational() {
            return None;
        }
        let rows = net.points().rows().map(<[_]>::to_vec).collect();
        Some((net.knots(ParamAxis::U).to_vec(), net.knots(ParamAxis::V).to_vec(), rows))
    }

    /// Which way face `face` faces: `true` when its normal out of the material is the normal of
    /// its surface ([`Body::face_exact`]), `false` when the reverse. A sheet face (no material
    /// on either side) faces as its surface does. `None` past the body's faces.
    pub fn face_sense(&self, face: usize) -> Option<bool> {
        let b = self.scx().ok()?;
        let f = b.face(self.face_id(face).ok()?)?;
        let solid = |s: scx_brep::ShellId| b.shell(s).is_some_and(|s| s.region().is_solid());
        let [front, back] = f.record().sides;
        // The natural normal points into the front side: out of the material when the front is
        // not material.
        Some(!solid(front) || solid(back))
    }

    /// Edge `edge`'s tolerance (mm); `None` past the body's edges.
    pub fn edge_tolerance(&self, edge: usize) -> Option<f64> {
        let b = self.scx().ok()?;
        let e = b.edge(self.edge_id(edge).ok()?)?;
        Some(e.accuracy().map_or(0.0, |r| r.acc.length().mm()).max(self.tolerance()))
    }

    /// Vertex `vertex`'s tolerance (mm); `None` past the body's vertices.
    pub fn vertex_tolerance(&self, vertex: usize) -> Option<f64> {
        let b = self.scx().ok()?;
        let v = b.vertex(self.vertex_id(vertex).ok()?)?;
        Some(v.accuracy().map_or(0.0, |r| r.acc.length().mm()).max(self.tolerance()))
    }

    /// The body's tolerance (mm): how far apart two of its points may be and still be one (scx's
    /// resolution zone).
    pub fn tolerance(&self) -> f64 {
        match self.scx() {
            Ok(b) => b.resolution().zone().mm(),
            Err(_) => scx_num::units::Resolution::DEFAULT.zone().mm(),
        }
    }

    /// How many bounded material regions (lumps) the body has.
    pub fn material_region_count(&self) -> usize {
        self.topology().material_region_count()
    }

    /// The body's topology, no geometry: faces, edges, vertices and how they bound each other,
    /// in the body's own order, read once and kept. Empty for a mesh body.
    pub fn topology(&self) -> crate::topology::BodyTopology<'_> {
        crate::topology::BodyTopology::Held(self.topo.get_or_init(|| match self.scx_held() {
            Ok(b) => crate::topology::of_scx(b.brep(), b.ids()),
            Err(_) => crate::topology::Topology::default(),
        }))
    }

    /// The history scx gave for the operation that made this body, in the body's indices
    /// ([`crate::topology::history_of_held`]). `operands` is not read: scx's history names its
    /// operands' faces and edges by their indices already. Not yet checked against the operands
    /// ([`Body::with_history`] does that).
    pub fn kernel_history(&self, operands: Option<&[&Body]>) -> Option<Result<crate::history::History>> {
        let _ = operands;
        let held = self.held.as_deref()?;
        if let Some(b) = held.as_any().downcast_ref::<crate::scx::ScxBody>() {
            return Some(crate::topology::history_of_held(b.history.as_ref()?, self.topology()));
        }
        // Another kernel's history, in its ids: renamed to the faces and edges they became in
        // scx's form. Asked first, so a body with none is never handed over for it.
        let given = match held.history()? {
            Ok(h) => h,
            Err(e) => return Some(Err(e.into())),
        };
        let taken = match self.handed_over(held) {
            Ok(t) => t,
            // A body scx cannot take has no indices to name its history in: it reports none.
            Err(solidcraft_kernel_api::BackendError::Unsupported(why)) => {
                log::debug!("no history: {why}");
                return None;
            }
            Err(e) => return Some(Err(e.into())),
        };
        Some(foreign_history(&given, taken).and_then(|h| crate::topology::history_of_held(&h, self.topology())))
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

    /// A weak identity for caches ([`WeakBodyIdentity`]) that matches only this very body without
    /// keeping its scx body, mesh or shared parts alive.
    pub fn weak_identity(&self) -> WeakBodyIdentity {
        let shape = match (&self.held, &self.mesh) {
            (Some(h), _) => match h.as_any().downcast_ref::<crate::scx::ScxBody>() {
                Some(b) => WeakShape::Scx(std::sync::Arc::downgrade(b.shared())),
                None => WeakShape::Held(std::sync::Arc::downgrade(h)),
            },
            (None, Some(m)) => WeakShape::Mesh(std::sync::Arc::downgrade(m)),
            (None, None) => WeakShape::None,
        };
        WeakBodyIdentity {
            shape,
            color: self.color,
            paint: self.paint.as_ref().map(std::sync::Arc::downgrade),
            splits: self.splits.as_ref().map(std::sync::Arc::downgrade),
            face_sources: self.face_sources.as_ref().map(std::sync::Arc::downgrade),
            regularization_protected: self.regularization_protected,
        }
    }

    /// The very same shape (shared scx body or mesh), whatever its colour, paint or face splits.
    pub fn same_shape(&self, other: &Body) -> bool {
        self.solid_id() == other.solid_id()
            && match (&self.mesh, &other.mesh) {
                (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }

    /// Whether this body is `source` where the rigid motion `m` puts it, read from the two
    /// bodies alone: so it holds for a body moved in several steps or read from a file, and for
    /// none whose shape was changed. The same counts of faces, edges and vertices; each vertex,
    /// five points along each edge's curve over its interval and each spline face's control net
    /// within `source`'s tolerance of where `m` puts `source`'s; and each face on a surface of the
    /// same kind. `false` for a mesh body, and a matrix that is not a rigid motion.
    pub fn is_moved_from(&self, source: &Body, m: &[[f64; 4]; 4]) -> bool {
        if self.is_mesh() || source.is_mesh() || crate::placement::Rigid::of_matrix(m).is_none() {
            return false;
        }
        let Ok(moved) = crate::ops::transform_matrix(source, *m) else { return false };
        let tol = source.tolerance();
        let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|i| (a[i] - b[i]).abs() <= tol);
        if (self.face_count(), self.edge_count(), self.vertex_count()) != (moved.face_count(), moved.edge_count(), moved.vertex_count()) {
            return false;
        }
        let vertices = (0..moved.vertex_count()).all(|v| match (self.vertex_point(v), moved.vertex_point(v)) {
            (Some(a), Some(b)) => near([a.x, a.y, a.z], [b.x, b.y, b.z]),
            _ => false,
        });
        let edges = vertices
            && (0..moved.edge_count()).all(|e| match (self.edge_exact(e), moved.edge_exact(e)) {
                (Some((a, [a0, a1])), Some((b, [b0, b1]))) => (0..5).all(|k| {
                    let f = f64::from(k) / 4.0;
                    let (p, q) = (a.point(a0 + f * (a1 - a0)), b.point(b0 + f * (b1 - b0)));
                    near([p.x, p.y, p.z], [q.x, q.y, q.z])
                }),
                _ => false,
            });
        edges
            && (0..moved.face_count()).all(|f| match (self.face_exact(f), moved.face_exact(f)) {
                (Some(scx_surface::Surface::Nurbs(a)), Some(scx_surface::Surface::Nurbs(b))) => {
                    let (a, b) = (a.points().points(), b.points().points());
                    a.len() == b.len() && a.iter().zip(b).all(|(p, q)| near(*p, *q))
                }
                (Some(a), Some(b)) => std::mem::discriminant(&a) == std::mem::discriminant(&b),
                _ => false,
            })
    }

    /// Whether face `index`'s outward normal is its surface's natural normal.
    pub fn face_forward(&self, index: usize) -> bool {
        self.face_sense(index).unwrap_or(true)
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

    /// The identity step over this body.
    fn kept_identity(&self) -> std::sync::Arc<crate::history::History> {
        std::sync::Arc::new(<crate::history::History as crate::history::BodyHistory>::identity(self))
    }

    /// A proved no-op: keep the geometry with identity history over this step's input.
    /// The preceding fillet's rounds refer to its own input, not to this one.
    pub(crate) fn unchanged_step(&self) -> Body {
        Body { history: Some(self.kept_identity()), rounds: None, rounds_extended: None, ..self.clone() }
    }

    /// Attach the history of the operation that made this body from `operands`, after checking
    /// it describes this body.
    pub(crate) fn with_history(mut self, history: crate::history::History, operands: &[&Body]) -> Result<Self> {
        history.check(&self, operands)?;
        self.history = Some(std::sync::Arc::new(history));
        self.rounds = None;
        self.rounds_extended = None;
        Ok(self)
    }

    /// [`Body::with_history`], given the operands' face and edge counts.
    pub(crate) fn with_history_counts(mut self, history: crate::history::History, operands: &[(usize, usize)]) -> Result<Self> {
        history.check_counts((self.face_count(), self.edge_count()), operands)?;
        self.history = Some(std::sync::Arc::new(history));
        self.rounds = None;
        self.rounds_extended = None;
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
        self.rounds_extended = None;
        self
    }

    /// This body with the history scx gave for the operation that made it from `operands`
    /// ([`Body::kernel_history`]), checked; with none when scx gave none or it does not hold.
    pub(crate) fn with_kernel_history(self, operands: &[&Body]) -> Self {
        let counts: Vec<(usize, usize)> = operands.iter().map(|b| (b.face_count(), b.edge_count())).collect();
        let given = match self.kernel_history(Some(operands)) {
            Some(Ok(h)) => Some(h),
            Some(Err(e)) => {
                log::debug!("no history: {e}");
                None
            }
            None => None,
        };
        self.with_checked_history(given, &counts)
    }

    /// This body with the axes of the round faces Offset Face extended to make it, each a point and
    /// a unit direction ([`crate::extended_rounds`]).
    pub(crate) fn with_rounds_extended(mut self, extended: Vec<([f64; 3], [f64; 3])>) -> Self {
        self.rounds_extended = (!extended.is_empty()).then(|| std::sync::Arc::new(extended));
        self
    }

    /// What [`Body::with_rounds_extended`] was given; empty where nothing was.
    pub(crate) fn rounds_extended(&self) -> &[([f64; 3], [f64; 3])] {
        self.rounds_extended.as_deref().map_or(&[], Vec::as_slice)
    }

    /// This body as the rounds of `edges` (each an edge of `before`, in its edge order, with its
    /// radius), turning at sharp side edges as `turn` says, made it from `before`
    /// ([`crate::blend_corner::Rounds`]). `ends`: their ends that were built by a style asked by name.
    pub(crate) fn with_rounds(mut self, before: &Body, edges: Vec<(usize, f64)>, turn: crate::FilletTurn, ends: Vec<crate::EndRule>) -> Self {
        let rounds = crate::blend_corner::Rounds { before: before.clone(), edges, turn, step: None, ends };
        self.rounds = Some(std::sync::Arc::new(crate::blend_corner::RoundsOf::Made(Box::new(rounds))));
        self
    }

    /// This body with a decision taken on a sample noted on it (scx's `Brep::noted`, a
    /// `Basis::Decided` owing `Owed::TangentSampled`): the extent of a tangent chain that made it
    /// was decided by the pin's sampled join test ([`crate::tangent_chain_sampled`], PF5626).
    /// Inspect and body details show such a note as sampled, not proved; it is no feature warning
    /// (D68). Geometry, ids, history and rounds are this body's. A body scx does not hold (another
    /// kernel's, by the opt-in backend) has no such record and is given back as it is.
    pub fn with_tangent_sampled_note(&self) -> Result<Body> {
        let Some(held) = self.held.as_deref().and_then(|h| h.as_any().downcast_ref::<crate::scx::ScxBody>()) else {
            return Ok(self.clone());
        };
        let note = scx_num::cert::Basis::Decided { owed: scx_num::cert::Owed::TangentSampled };
        let brep = held.brep();
        if brep.noted().contains(&note) {
            return Ok(self.clone());
        }
        let mut draft = brep.edit();
        draft.note(note);
        let (noted, _) = draft
            .finish(&scx_brep::Document::with_resolution(brep.resolution()))
            .map_err(|e| KernelError::Failed(format!("noting a sampled tangent chain on the body: {e}")))?;
        let mut out = self.clone();
        out.held = Some(std::sync::Arc::new(crate::scx::ScxBody {
            body: std::sync::Arc::new(noted),
            history: held.history.clone(),
            ids: held.ids.clone(),
            joins: held.joins.clone(),
            display_holes: std::sync::Arc::clone(&held.display_holes),
            folded: held.folded.clone(),
            creases_read: held.creases_read,
        }));
        Ok(out)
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

    /// The ends of the rounds [`Body::rounds`] gives that were built by a style asked by name
    /// (behaviour decision 206); empty where none was.
    pub fn round_ends(&self) -> &[crate::EndRule] {
        self.rounds.as_deref().and_then(crate::blend_corner::RoundsOf::made).map_or(&[], |r| r.ends.as_slice())
    }

    /// This body as the rounds of `edges` (turning as `turn` says) made it from `before`, their ends
    /// as [`Body::round_ends`] gave them, as [`Body::rounds`] gave them (read back from a saved model). Refused unless every edge is
    /// one of `before`'s, every radius a fillet's, and this body's history is over `before`.
    pub fn with_rounds_of(self, before: &Body, edges: Vec<(usize, f64)>, turn: crate::FilletTurn, ends: Vec<crate::EndRule>) -> Result<Body> {
        let bad = |what: &str| KernelError::Invalid(format!("rounds: {what}"));
        if edges.is_empty() || edges.len() > before.edge_count() {
            return Err(bad("no edges, or more than the body has"));
        }
        if edges.iter().any(|(e, r)| *e >= before.edge_count() || !(r.is_finite() && *r > 1e-6 && *r < 1e6)) {
            return Err(bad("an edge the body before them does not have, or a radius no fillet takes"));
        }
        if ends.len() > edges.len().saturating_mul(2) || ends.iter().any(|e| !e.at.is_finite() || !e.along.is_some_and(|d| d.is_finite())) {
            return Err(bad("more ends than the edges have, or one at no place"));
        }
        let history = self.history().filter(|h| h.operands == 1).ok_or_else(|| bad("the body has no history over the body before them"))?;
        history.check_counts((self.face_count(), self.edge_count()), &[(before.face_count(), before.edge_count())])?;
        Ok(self.with_rounds(before, edges, turn, ends))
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
        history.check_counts((self.face_count(), self.edge_count()), &[(from.face_count(), from.edge_count())])?;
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
        self.rounds_extended = None;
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
    pub fn face_plane(&self, index: usize) -> Option<solidcraft_values::Plane> {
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
    /// or a face of another kind scx finds flat (`scx_bodyq::face_sketch_plane`, #14346).
    ///
    /// A body another kernel holds is asked itself ([`HeldBody::face_plane`]) when it answers, as
    /// main asks it; scx reads it otherwise.
    pub fn planar_face(&self, index: usize) -> Option<solidcraft_values::Plane> {
        if self.held_elsewhere()
            && let Some(held) = self.held_body()
            && let Some(Ok(topology)) = held.topology()
            && let Some(given) = topology.faces.get(index).and_then(|f| held.face_plane(f.id))
        {
            let p = given.ok().flatten()?;
            return solidcraft_values::Plane::new(p.origin.into(), p.x.into(), p.y.into());
        }
        let b = self.scx().ok()?;
        let id = self.face_id(index).ok()?;
        let face = b.face(id)?;
        if let scx_surface::Surface::Plane(p) = face.surface() {
            let f = p.frame();
            let (o, u, v) = (sp(f.origin()), sv(f.x().as_vec()), sv(f.y().as_vec()));
            let v = if self.face_forward(index) { v } else { -v };
            return solidcraft_values::Plane::new(o, u, v);
        }
        match self.sketch_plane_of_face(index) {
            SketchPlane::Flat(p) => Some(p),
            SketchPlane::NotFlat | SketchPlane::Undecided => None,
        }
    }

    /// The plane a sketch on face `index` lies in, for New Sketch's picker: the face's plane,
    /// facing out of the material, when scx finds it flat.
    pub fn sketch_plane_of_face(&self, index: usize) -> SketchPlane {
        let (Ok(b), Ok(id)) = (self.scx(), self.face_id(index)) else { return SketchPlane::NotFlat };
        let (mut budget, stop) = work();
        match scx_bodyq::face_sketch_plane(b, id, &mut budget, &stop) {
            Ok(Some(p)) => solidcraft_values::Plane::from_normal(sp(p.point), sv(p.outward)).map_or(SketchPlane::NotFlat, SketchPlane::Flat),
            Ok(None) => SketchPlane::NotFlat,
            Err(scx_bodyq::BodyqError::Cancelled | scx_bodyq::BodyqError::Exhausted { .. }) => SketchPlane::Undecided,
            Err(_) => SketchPlane::NotFlat,
        }
    }

    /// The polyline of edge `e` within `chord` of its curve and turning at most
    /// [`DISPLAY_ANGLE`] a segment, start to end; one point for an edge collapsed to a point.
    fn edge_points(&self, e: EdgeId, chord: f64) -> Result<Vec<Vec3>> {
        self.edge_points_by(e, chord, None)
    }

    /// The polyline of edge `e`'s curve alone within `chord` of it and turning at most
    /// [`DISPLAY_ANGLE`] a segment, start to end, reading no face of the edge
    /// ([`scx_tess::sample_edge_curve`]): for checks on the curve itself (a planar face's
    /// boundary crossing itself), which must not depend on an adjacent face having a curvature
    /// bound (a NURBS or procedural setback corner beside a plane). One point for an edge
    /// collapsed to a point.
    fn edge_curve_points(&self, e: EdgeId, chord: f64) -> Result<Vec<Vec3>> {
        let b = self.scx()?;
        let edge = b.edge(e).ok_or_else(|| KernelError::Invalid("edge reference".into()))?;
        let (start, end) = (sp(edge.start().point()), sp(edge.end().point()));
        if let EdgeShape::Collapsed = edge.shape() {
            return Ok(vec![start]);
        }
        let (mut budget, stop) = work();
        let samples = scx_tess::sample_edge_curve(edge, &edge_spec(b, chord)?, scx_num::cert::Proofs::Prove, &mut budget, &stop)
            .map_err(|e| KernelError::Failed(format!("edge points: {e}")))?;
        let mut points = Vec::with_capacity(samples.points().len() + 2);
        points.push(start);
        points.extend(samples.points().iter().map(|p| sp(*p)));
        points.push(end);
        Ok(points)
    }

    /// One sampler of `self`'s edges at `chord` ([`scx_tess::EdgeSampler`]), for sampling many
    /// of them: it builds each NURBS face's grid once, where [`Body::edge_points`] builds the
    /// grids of an edge's faces again for every edge, and gives the same samples. `None` where
    /// the spec or the sampler cannot be made: each edge then answers alone.
    fn edge_sampler(&self, chord: f64) -> Option<scx_tess::EdgeSampler<'_>> {
        let b = self.scx().ok()?;
        scx_tess::EdgeSampler::new(b, &edge_spec(b, chord).ok()?).ok()
    }

    /// [`Body::edge_points`], sampled by `sampler` when given: one [`Body::edge_sampler`] of
    /// `self` at this `chord`.
    fn edge_points_by(&self, e: EdgeId, chord: f64, sampler: Option<&scx_tess::EdgeSampler<'_>>) -> Result<Vec<Vec3>> {
        let b = self.scx()?;
        let edge = b.edge(e).ok_or_else(|| KernelError::Invalid("edge reference".into()))?;
        let (start, end) = (sp(edge.start().point()), sp(edge.end().point()));
        if let EdgeShape::Collapsed = edge.shape() {
            return Ok(vec![start]);
        }
        let (mut budget, stop) = work();
        let samples = match sampler {
            Some(sampler) => sampler.sample(e, &mut budget, &stop),
            None => scx_tess::sample_edge(edge, &edge_spec(b, chord)?, &mut budget, &stop),
        }
        .map_err(|e| KernelError::Failed(format!("edge points: {e}")))?;
        let mut points = Vec::with_capacity(samples.points().len() + 2);
        points.push(start);
        points.extend(samples.points().iter().map(|p| sp(*p)));
        points.push(end);
        Ok(points)
    }

    /// For each edge of `self`, the faces it bounds (each once) and its exact polyline points.
    pub fn edge_faces_and_points(&self) -> Vec<(Vec<u32>, Vec<Vec3>)> {
        let Some(ids) = self.ids() else { return Vec::new() };
        let chord = (self.size() * 1e-3).max(1e-4);
        let topology = self.topology();
        let sampler = self.edge_sampler(chord);
        ids.edges
            .iter()
            .enumerate()
            .map(|(i, &e)| {
                let fs: Vec<u32> = topology.edge_faces(i).into_iter().filter_map(|f| u32::try_from(f).ok()).collect();
                (fs, self.edge_points_by(e, chord, sampler.as_ref()).unwrap_or_default())
            })
            .collect()
    }

    /// For each edge of `self` (in its edge order), the faces it bounds (sorted, each once) and
    /// its polyline within `chord` of its curve (empty where scx can't sample it): a display
    /// mesh's `edge_faces` and `edges`, read from the B-rep with no face tessellated. A mesh
    /// body's are its triangles' edges.
    pub fn edge_faces_and_lines(&self, chord: f64) -> (Vec<Vec<u32>>, Vec<Vec<Vec3>>) {
        if let Some(mb) = &self.mesh {
            let m = mb.to_mesh();
            return (m.edge_faces, m.edges);
        }
        let Some(ids) = self.ids() else { return (Vec::new(), Vec::new()) };
        let topology = self.topology();
        let sampler = self.edge_sampler(chord);
        ids.edges
            .iter()
            .enumerate()
            .map(|(i, &e)| {
                let mut fs: Vec<u32> = topology.edge_faces(i).into_iter().filter_map(|f| u32::try_from(f).ok()).collect();
                fs.sort_unstable();
                fs.dedup();
                (fs, self.edge_points_by(e, chord, sampler.as_ref()).unwrap_or_default())
            })
            .unzip()
    }

    /// The polylines [`Body::edge_faces_and_points`] samples, for the edges `edges` alone (empty
    /// for an edge it can't sample or past the edges): what numbered same-named edges before
    /// decision 27, for working out the names a design saved then holds.
    pub fn edge_polylines_of(&self, edges: &[usize]) -> Vec<Vec<Vec3>> {
        let Some(ids) = self.ids() else { return vec![Vec::new(); edges.len()] };
        let chord = (self.size() * 1e-3).max(1e-4);
        let sampler = self.edge_sampler(chord);
        edges.iter().map(|&i| ids.edges.get(i).and_then(|&e| self.edge_points_by(e, chord, sampler.as_ref()).ok()).unwrap_or_default()).collect()
    }

    /// For each edge of `self`, the faces it bounds (each once): [`Body::edge_faces_and_points`]'s
    /// faces, sampling no edge.
    pub fn edge_face_lists(&self) -> Vec<Vec<u32>> {
        let Some(ids) = self.ids() else { return Vec::new() };
        let topology = self.topology();
        (0..ids.edges.len()).map(|i| topology.edge_faces(i).into_iter().filter_map(|f| u32::try_from(f).ok()).collect()).collect()
    }

    /// The poles of `self` (a sphere's, a cone's apex): the edges collapsed to a point, which have
    /// no index. Each with how many of the edges that have one come before it in the B-rep's edge
    /// order, the indices of its faces, and its point. Only names saved while a pole counted as an
    /// edge need them (decision 57). Empty for a mesh body.
    pub fn poles(&self) -> Vec<(usize, Vec<u32>, Vec3)> {
        let Ok(b) = self.scx() else { return Vec::new() };
        let mut poles: Vec<(EdgeId, usize, Vec<u32>, Vec3)> = Vec::new();
        let mut before = 0;
        for e in b.edges() {
            match e.shape() {
                EdgeShape::Collapsed => poles.push((e.id(), before, Vec::new(), sp(e.start().point()))),
                EdgeShape::Curve { .. } => before += 1,
            }
        }
        if !poles.is_empty() {
            for (f, face) in (0u32..).zip(b.faces()) {
                for u in face.loops().flat_map(|l| l.uses()) {
                    let edge = u.record().edge;
                    if let Some((_, _, faces, _)) = poles.iter_mut().find(|p| p.0 == edge && !p.2.contains(&f)) {
                        faces.push(f);
                    }
                }
            }
        }
        poles.into_iter().map(|(_, before, faces, at)| (before, faces, at)).collect()
    }

    /// For each edge of `self` (in its edge order), the two points edges sharing a name are
    /// numbered by (decision 27): the midpoint of its two end vertices, and its curve's point at
    /// the middle of its parameter interval (its vertex for an edge collapsed to a point), which
    /// tells apart a closed edge or edges sharing both ends. Exact: nothing is sampled. `None` for
    /// an edge scx cannot evaluate there; empty for a mesh body.
    pub fn edge_order_points(&self) -> Vec<Option<(Vec3, Vec3)>> {
        let (Ok(b), Some(ids)) = (self.scx(), self.ids()) else { return Vec::new() };
        ids.edges
            .iter()
            .map(|&e| {
                let edge = b.edge(e)?;
                let (start, end) = (sp(edge.start().point()), sp(edge.end().point()));
                let middle = match edge.shape() {
                    EdgeShape::Collapsed => start,
                    EdgeShape::Curve { interval, .. } => sp(scx_bodyq::edge_at(b, e, 0.5 * (interval.min() + interval.max())).ok()?.point),
                };
                Some(((start + end) * 0.5, middle))
            })
            .collect()
    }

    /// The centre of face `face_index`'s tight box: the middle of the box of the values scx's
    /// search reached on the face (`scx_bodyq::tight_boxes`, its inner box), exact and with no
    /// mesh. What numbers a group of tied face pieces where scx_mass refuses one of them
    /// (decision 28). `None` for a mesh body or past the faces.
    ///
    /// # Errors
    /// scx's failure to bound the face.
    pub fn face_tight_centre(&self, face_index: usize) -> Result<Option<Vec3>> {
        if self.is_mesh() || face_index >= self.face_count() {
            return Ok(None);
        }
        let body = self.scx()?;
        let id = self.face_id(face_index)?;
        let got = crate::scx::with_cx(|cx| scx_bodyq::tight_boxes(body, Entity::Face(id), cx)).map_err(|e| bodyq_error("face box", e))?;
        let c = sp(got.inner.mid());
        Ok(c.is_finite().then_some(c))
    }

    /// What tells apart tied face pieces whose area centroids fall together (decision 28), in
    /// order: the mean of the face's vertices (summed in sorted order, so the same whatever order
    /// the loops list them in; `None` for a face with none), the point of its surface at the
    /// middle of its parameter box, then its loop and edge counts. Exact, no mesh. `None` for a
    /// mesh body or past the faces.
    pub fn face_order_ties(&self, face_index: usize) -> Option<FaceOrderTies> {
        if self.is_mesh() || face_index >= self.face_count() {
            return None;
        }
        let topology = self.topology();
        let loops = topology.face_loops(face_index)?;
        let mut vertices: Vec<u32> = Vec::new();
        let mut edges = 0;
        for l in &loops {
            match l {
                crate::topology::TopoLoop::Vertex(v) => vertices.push(*v),
                crate::topology::TopoLoop::Edges(es) => {
                    edges += es.len();
                    for &(e, _) in es {
                        vertices.extend(topology.edge_vertices(e as usize).into_iter().flatten());
                    }
                }
            }
        }
        vertices.sort_unstable();
        vertices.dedup();
        let mut points: Vec<Vec3> = vertices.iter().filter_map(|&v| self.vertex_point(v as usize)).collect();
        points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)).then(a.z.total_cmp(&b.z)));
        let vertex_mean = (!points.is_empty()).then(|| points.iter().fold(Vec3::ZERO, |acc, p| acc + *p) * (1.0 / points.len() as f64));
        let uv_middle = self.scx().ok().zip(self.face_id(face_index).ok()).and_then(|(b, id)| {
            let face = b.face(id)?;
            let p = sp(face.surface().point(face.uv_extent()?.mid()));
            p.is_finite().then_some(p)
        });
        Some(FaceOrderTies { vertex_mean, uv_middle, loops: loops.len(), edges })
    }

    /// The faces the ray from `origin` along `dir` crosses, nearest first, as scx picks them.
    fn face_picks(&self, origin: Vec3, dir: Vec3) -> Result<Vec<(FaceId, Point3, f64)>> {
        let b = self.scx()?;
        let d = dir
            .normalized()
            .filter(|_| origin.is_finite())
            .ok_or_else(|| KernelError::Invalid(format!("ray: the origin {origin} and direction {dir} must be finite, the direction not zero")))?;
        let (mut budget, stop) = work();
        let zone = b.resolution().zone();
        let picked = scx_bodyq::pick(b, xp(origin), xv(d), EntityKind::Face, zone, &mut budget, &stop).map_err(|e| bodyq_error("ray", e))?;
        let mut hits: Vec<(FaceId, Point3, f64)> = picked
            .into_iter()
            .filter(|p| p.distance <= zone.mm() && p.depth.is_finite())
            .filter_map(|p| match p.entity {
                Entity::Face(f) => Some((f, p.at, p.depth)),
                _ => None,
            })
            .collect();
        hits.sort_by(|a, c| a.2.total_cmp(&c.2).then(a.0.cmp(&c.0)));
        Ok(hits)
    }

    /// The first face of `self` met by the ray from `origin` along `dir`, as `(distance, face_index)`.
    pub fn raycast_face(&self, origin: Vec3, dir: Vec3) -> Option<(f64, usize)> {
        let (f, _, depth) = self.face_picks(origin, dir).ok()?.into_iter().next()?;
        Some((depth, self.face_index(f)?))
    }

    /// Whether `p` lies inside or on the boundary of `self` (for a B-rep body).
    pub fn contains(&self, p: Vec3) -> bool {
        !self.is_mesh() && matches!(self.classify_point(p), Ok(PointClass::Inside | PointClass::OnBoundary))
    }

    /// Every edge of `self` drawn as a polyline within a thousandth of the body's size, for
    /// finding the edge nearest a point ([`EdgeLines::nearest`]). Empty for a mesh body.
    pub fn edge_lines(&self) -> EdgeLines {
        let Some(ids) = self.ids() else { return EdgeLines::default() };
        let chord = (self.size() * 1e-3).max(1e-4);
        let sampler = self.edge_sampler(chord);
        EdgeLines(
            ids.edges.iter().enumerate().filter_map(|(i, &e)| self.edge_points_by(e, chord, sampler.as_ref()).ok().map(|pts| (i, pts))).collect(),
        )
    }

    /// The face of `self` nearest `p` and its exact distance, or `None` for a mesh body or empty body.
    pub fn nearest_face(&self, p: Vec3) -> Option<(f64, usize)> {
        let reach = self.size().max(1.0) * 100.0;
        self.nearest_face_query(p, reach).ok().flatten()
    }

    /// [`Body::nearest_face`], with the error where the kernel can't measure the body's faces.
    pub(crate) fn nearest_face_measured(&self, p: Vec3) -> Result<Option<(f64, usize)>> {
        self.nearest_face_query(p, self.size().max(1.0) * 100.0)
    }

    /// [`Body::nearest_face`]'s distance for each of `points`, in input order: infinite where none
    /// is answered (a mesh or empty body, a point that is not finite).
    #[must_use]
    pub fn nearest_distances(&self, points: &[Vec3]) -> Vec<f64> {
        points.iter().map(|p| if p.is_finite() { self.nearest_face(*p).map_or(f64::INFINITY, |(d, _)| d) } else { f64::INFINITY }).collect()
    }

    /// The face of `self` nearest `p` within `tol`, or `None`.
    pub fn face_at(&self, p: Vec3, tol: f64) -> Option<usize> {
        self.face_and_dist_at(p, tol).map(|(_, f)| f)
    }

    /// [`Body::face_at`] for each point in order: a point with no face is a `None` *entry*. An
    /// outer `None` asks the caller to use `face_at` one by one: a point that is not finite.
    pub fn try_faces_at(&self, points: &[Vec3], tol: f64) -> Option<Vec<Option<usize>>> {
        points.iter().all(|p| p.is_finite()).then(|| points.iter().map(|p| self.face_at(*p, tol)).collect())
    }

    /// The face of `self` nearest `p` within `tol` and its exact distance, or `None`.
    pub fn face_and_dist_at(&self, p: Vec3, tol: f64) -> Option<(f64, usize)> {
        if !p.is_finite() {
            return None;
        }
        self.nearest_face_query(p, tol).ok().flatten().filter(|(d, _)| *d <= tol)
    }

    /// The face holding `p` within the body's modelling tolerance. Distances are to the exact
    /// trimmed faces, including their circular rims, never to display triangles. At a shared
    /// edge the nearest face wins, with face order breaking an exact tie. A point away from
    /// every face (or a mesh body) holds no B-rep face.
    pub fn face_at_point(&self, p: Vec3) -> Result<Option<usize>> {
        let tolerance = self.tolerance();
        Ok(self.nearest_face_query(p, tolerance)?.filter(|(d, _)| *d <= tolerance).map(|(_, face)| face))
    }

    /// [`Body::face_at_point`] of each of `pts`, in order. (Main measures them in one solidcore pass;
    /// scx's face query is asked point by point.) `Err` as [`Body::face_at_point`] fails, for a point
    /// that is not finite too.
    pub fn faces_at_points(&self, pts: &[Vec3]) -> Result<Vec<Option<usize>>> {
        pts.iter().map(|p| self.face_at_point(*p)).collect()
    }

    /// [`Body::face_and_dist_at`] of each of `pts`, in order. A point that is not finite has no
    /// face, as its own call answers. `Err` where a point cannot be measured: each point's own call
    /// still answers then.
    pub fn faces_and_dists_at(&self, pts: &[Vec3], tol: f64) -> Result<Vec<Option<(f64, usize)>>> {
        pts.iter().map(|p| if p.is_finite() { Ok(self.nearest_face_query(*p, tol)?.filter(|(d, _)| *d <= tol)) } else { Ok(None) }).collect()
    }

    /// The face nearest `p` by exact trimmed-face distance, provided it lies within `reach`.
    pub fn face_within(&self, p: Vec3, reach: f64) -> Result<Option<usize>> {
        Ok(self.nearest_face_query(p, reach)?.filter(|(d, _)| *d <= reach).map(|(_, face)| face))
    }

    /// Where each of `faces` crosses `plane`, exactly from its surface and trims
    /// (`scx_boolean::face_section`), in order: the section's curves, each on its interval, none
    /// where the plane misses the face; a face lying in the plane gives its edges. `None` for a
    /// face whose section scx does not make, so its caller can say so for that face alone.
    ///
    /// # Errors
    /// [`KernelError::Stopped`] when the work is stopped; a mesh body, a plane with no normal and
    /// a face the body does not have.
    pub fn selected_plane_sections(
        &self,
        plane: &solidcraft_values::Plane,
        faces: &[usize],
    ) -> Result<Vec<Option<Vec<(scx_curve::Curve, [f64; 2])>>>> {
        let brep = self.scx()?;
        let cut = crate::prism::scx_plane(plane)?;
        let zone = self.tolerance();
        let by = scx_surface::Surface::Plane(cut);
        let mut out = Vec::with_capacity(faces.len());
        for &index in faces {
            let id = self.face_id(index)?;
            let face = brep.face(id).ok_or_else(|| KernelError::Invalid(format!("no face {index}")))?;
            // A face whose box lies on one side of the plane does not meet it.
            let apart = face.bounding_box().is_some_and(|b| {
                let [lo, hi] = b.span_along(cut.frame().origin(), *cut.frame().z());
                lo > zone || hi < -zone
            });
            if apart {
                out.push(Some(Vec::new()));
                continue;
            }
            match crate::scx::with_cx(|cx| scx_boolean::face_section(brep, id, &by, cx)) {
                Ok(done) => out.push(Some(
                    done.body
                        .edges()
                        .filter_map(|e| match e.shape() {
                            EdgeShape::Curve { curve, interval } => Some((curve.clone(), [interval.min(), interval.max()])),
                            EdgeShape::Collapsed => None,
                        })
                        .collect(),
                )),
                Err(scx_boolean::BooleanError::Cancelled) => return Err(KernelError::Stopped("plane section cancelled".into())),
                Err(e) => {
                    log::debug!("face {index}: no exact section: {e}");
                    out.push(None);
                }
            }
        }
        Ok(out)
    }

    /// Whether each of `points` has a face within `reach` ([`Body::face_within`]), in input
    /// order. (Main measures them in one solidcore pass; scx's face query is asked point by point.)
    ///
    /// # Errors
    /// As [`Body::face_within`]'s.
    pub fn points_within_faces(&self, points: &[Vec3], reach: f64) -> Result<Vec<bool>> {
        points.iter().map(|p| Ok(self.face_within(*p, reach)?.is_some())).collect()
    }

    /// Every face within `reach` of `p`, by its exact distance to the trimmed face, in face
    /// order. A point on an edge or corner is within reach of each face that meets there. A mesh
    /// body holds no B-rep face, so none.
    pub fn faces_within(&self, p: Vec3, reach: f64) -> Result<Vec<(usize, f64)>> {
        Ok(self.face_distances_near(p, reach)?.into_iter().filter(|(_, d)| *d <= reach).collect())
    }

    /// The exact distance from `p` to each face whose box comes within `reach` of it, in face
    /// order.
    pub(crate) fn face_distances_near(&self, p: Vec3, reach: f64) -> Result<Vec<(usize, f64)>> {
        if self.is_mesh() {
            return Ok(Vec::new());
        }
        if !p.is_finite() || !reach.is_finite() {
            return Err(KernelError::Invalid("face at point: the point and reach must be finite".into()));
        }
        let b = self.scx()?;
        let r = Vec3::new(reach.abs(), reach.abs(), reach.abs());
        let reach_box = scx_num::extent3d::Extent3d::spanning(xp(p - r), xp(p + r))
            .ok_or_else(|| KernelError::Invalid("face at point: the point and reach must be finite".into()))?;
        let (mut budget, stop) = work();
        let mut out = Vec::new();
        for face in b.faces_meeting(reach_box) {
            let Some(index) = self.face_index(face.id()) else { continue };
            let near = scx_bodyq::closest_to_point(b, &[face.id()], &[], xp(p), &mut budget, &stop).map_err(|e| bodyq_error("face at point", e))?;
            if let Some(n) = near {
                out.push((index, n.distance.mm()));
            }
        }
        out.sort_by_key(|(f, _)| *f);
        Ok(out)
    }

    fn nearest_face_query(&self, p: Vec3, reach: f64) -> Result<Option<(f64, usize)>> {
        Ok(self.face_distances_near(p, reach)?.into_iter().map(|(f, d)| (d, f)).min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1))))
    }

    /// Where the rim of `faces` cuts `outline`, a curve over `interval` lying in the plane through
    /// `point` square to `normal`: the outline's parameters, in order, each exact on the surface
    /// across the rim (`scx_bodyq::outline_cuts`). `Err` for a mesh body and for each refusal.
    pub fn outline_cuts(&self, faces: &[usize], outline: &scx_curve::Curve, interval: [f64; 2], point: Vec3, normal: Vec3) -> Result<Vec<f64>> {
        let b = self.scx()?;
        let faces = faces.iter().map(|&f| self.face_id(f)).collect::<Result<Vec<_>>>()?;
        let interval = scx_num::extent1d::Extent1d::new(interval[0], interval[1])
            .ok_or_else(|| KernelError::Invalid("outline cuts: the interval is not finite and ordered".into()))?;
        let (mut budget, stop) = work();
        scx_bodyq::outline_cuts(b, &faces, outline, &interval, xp(point), xv(normal), &mut budget, &stop).map_err(|e| match e {
            // A free sheet edge or an edge of more than two faces on the rim (scx RBE1): the pin's
            // words for a rim edge without exactly one face across it.
            e @ (scx_bodyq::BodyqError::Refused(scx_bodyq::BodyqRefusal::OneSided { .. })
            | scx_bodyq::BodyqError::Unsupported(scx_bodyq::BodyqUnsupported::NonManifold { .. })) => {
                KernelError::Invalid(format!("outline cuts: a rim edge without exactly one face across it ({e:?})"))
            }
            e => bodyq_error("outline cuts", e),
        })
    }

    /// Exact polyline samples for each edge bordering `face` of `self`.
    pub fn face_edge_polylines(&self, face: usize) -> Vec<Vec<Vec3>> {
        let (Ok(b), Ok(id)) = (self.scx(), self.face_id(face)) else { return Vec::new() };
        let Some(f) = b.face(id) else { return Vec::new() };
        let chord = (self.size() * 1e-3).max(1e-4);
        let sampler = self.edge_sampler(chord);
        f.uses().filter_map(|u| self.edge_points_by(u.record().edge, chord, sampler.as_ref()).ok()).collect()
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
                *plane = solidcraft_values::Plane::new(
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

    /// Display colour from an imported file.
    pub fn color(&self) -> Option<[f32; 3]> {
        self.color
    }

    /// The physical material an export states for the body, if one was set
    /// ([`Body::with_material`]).
    pub fn material(&self) -> Option<&PhysicalMaterial> {
        self.material.as_deref()
    }

    /// The same body with the physical material an export states for it (`None`: none). A name
    /// that is blank or a density that is not finite and positive is not kept.
    #[must_use]
    pub fn with_material(mut self, material: Option<PhysicalMaterial>) -> Body {
        self.material = material.filter(|m| !m.name.trim().is_empty() && m.density.is_finite() && m.density > 0.0).map(std::sync::Arc::new);
        self
    }

    /// The same body with a display colour.
    pub fn with_color(mut self, c: Option<[f32; 3]>) -> Body {
        self.color = c.filter(|c| c.iter().all(|x| x.is_finite())).map(|c| c.map(|x| x.clamp(0.0, 1.0)));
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
        let clean = |x: f32| if x.is_finite() { x.clamp(0.0, 1.0) } else { 1.0 };
        self.paint = p
            .map(|mut p| {
                p.opacity = clean(p.opacity);
                p.name = p.name.as_deref().and_then(colour_name);
                p.layer = p.layer.as_deref().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string);
                p.faces.retain(|f| f.color.iter().all(|x| x.is_finite()));
                for f in &mut p.faces {
                    f.color = f.color.map(|x| x.clamp(0.0, 1.0));
                    f.opacity = clean(f.opacity);
                    f.name = f.name.as_deref().and_then(colour_name);
                }
                p
            })
            // An opaque body colour's name is kept with it: the paint holds it, as it holds a layer.
            .filter(|p| p.opacity < 1.0 || !p.faces.is_empty() || p.name.is_some() || p.layer.is_some())
            .map(std::sync::Arc::new);
        self.regularization_protected |= self.paint().is_some_and(|paint| !paint.faces.is_empty());
        self
    }

    /// Error for operations that need a B-rep.
    pub fn require_brep(&self, what: &str) -> Result<()> {
        if self.is_mesh() {
            Err(KernelError::Invalid(format!("{what} needs a solid body; mesh bodies can only be moved, measured and exported")))
        } else {
            Ok(())
        }
    }

    /// This body moved by `motion` (`matrix`) in scx (`Draft::transform`); `None` for a mesh body
    /// or a motion scx does not move it by. The body keeps what a rigid move keeps (face order,
    /// colour, paint, the display it shares with its part's other copies, its face areas and
    /// volume); its history is the identity. Its face sources are left for the caller to move.
    pub(crate) fn moved_lazily(&self, motion: crate::placement::Rigid, matrix: [[f64; 4]; 4]) -> Option<Body> {
        let held = self.scx_held().ok()?;
        let a = affine_of(&matrix);
        if !a.is_rigid(1e-9) {
            return None;
        }
        let doc = scx_brep::Document::default();
        let mut draft = held.brep().edit();
        if let Err(e) = draft.transform(&a, &doc) {
            log::warn!("a body did not move in scx: {e:?}");
            return None;
        }
        let moved = match draft.finish(&doc) {
            Ok((body, _)) => body,
            Err(e) => {
                log::warn!("a moved body did not finish in scx: {e:?}");
                return None;
            }
        };
        // A move keeps every id, so every index: the same topology.
        if moved.faces().len() != held.brep().faces().len() || moved.edges().len() != held.brep().edges().len() {
            return None;
        }
        let display_of = self.display_of.as_deref().map(|(shared, t)| std::sync::Arc::new((shared.clone(), then(t, &matrix))));
        let mut moved = crate::scx::ScxBody::hold(moved);
        crate::scx::queries::keep_folds(held, &mut moved, &a);
        let mut out = Body::of_scx(moved);
        out.size = self.size;
        out.volume = self.volume.clone();
        out.topo = self.topo.clone();
        out.face_areas = self.face_areas.clone();
        out.placed = self.placed_by(motion, &matrix);
        out.color = self.color;
        out.paint = self.paint.clone();
        out.regularization_protected = self.regularization_protected;
        out.history = Some(self.kept_identity());
        out.display_of = display_of;
        Some(out)
    }

    /// What a copy of this body moved by `motion` (`matrix`) was moved from: this body, or, for a
    /// copy, the body it was itself moved from.
    fn placed_by(&self, motion: crate::placement::Rigid, matrix: &[[f64; 4]; 4]) -> Option<std::sync::Arc<PlacedFrom>> {
        if let Some(from) = &self.placed
            && let Some(motion) = crate::placement::Rigid::of_matrix(&then(&from.motion.matrix(), matrix))
        {
            return Some(std::sync::Arc::new(PlacedFrom { held: from.held.clone(), bounds: from.bounds.clone(), motion }));
        }
        let held = std::sync::Arc::downgrade(self.held.as_ref()?);
        Some(std::sync::Arc::new(PlacedFrom { held, bounds: self.bounds.clone(), motion }))
    }

    /// The body's kernel form without the body ([`KernelForms`]): what tells, later, whether
    /// anything still keeps the body.
    pub fn kernel_forms(&self) -> KernelForms {
        KernelForms { held: self.held.as_ref().map(std::sync::Arc::downgrade) }
    }

    /// For tests: whether the body keeps a kernel form now. An exact body's form is its scx B-rep,
    /// held for as long as the body is and never let go apart from it; a mesh body has none.
    #[doc(hidden)]
    pub fn holds_kernel_form(&self) -> bool {
        self.held.is_some()
    }

    /// For tests: whether this body is a placed copy whose moved B-rep is still to be made. scx
    /// moves a placed body when it is placed, so never.
    #[doc(hidden)]
    pub fn has_pending_lazy_record(&self) -> bool {
        false
    }

    /// Identity of the solid: clones of a body (and bodies a feature passed through unchanged)
    /// share it.
    pub fn solid_id(&self) -> usize {
        match (&self.held, &self.mesh) {
            (Some(h), _) => match h.as_any().downcast_ref::<crate::scx::ScxBody>() {
                Some(b) => std::sync::Arc::as_ptr(b.shared()) as usize,
                None => std::sync::Arc::as_ptr(h) as *const u8 as usize,
            },
            (None, Some(m)) => std::sync::Arc::as_ptr(m) as usize,
            (None, None) => 0,
        }
    }

    /// Hashable keys implied by [`Body::same_shape`]: any two bodies for which
    /// `a.same_shape(b)` is true share the first key.
    pub fn shape_keys(&self) -> (Option<usize>, Option<u64>) {
        (Some(self.solid_id()), None)
    }

    /// Characteristic size (bounding box diagonal) for tolerances, measured when the body was
    /// made; mesh bodies measure their triangles.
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
        if let Ok(body) = self.scx() {
            for v in body.vertices() {
                b.add(sp(v.point()));
            }
        }
        let d = b.diagonal();
        if d.is_finite() && d > 0.0 { d } else { 1.0 }
    }

    /// A box around the body worked out without meshing it: scx's box of the body (every face,
    /// edge and vertex, each grown by its accuracy), a little larger than the tight one
    /// ([`Body::exact_bounds`]). A mesh body's box is its triangles'.
    pub fn outline_bounds(&self) -> Aabb3 {
        if let Some(kept) = self.bounds.lock().ok().and_then(|g| *g) {
            return kept;
        }
        let mut b = Aabb3::EMPTY;
        if let Some(m) = &self.mesh {
            for p in &m.positions {
                b.add(*p);
            }
            return b;
        }
        if let Some(e) = self.scx().ok().and_then(scx_brep::Brep::bounding_box) {
            b.add(sp(e.min()));
            b.add(sp(e.max()));
        }
        b
    }

    /// A box of points on the body, worked out without meshing it or searching its faces: its
    /// vertices, and seven points along each curved edge's exact curve (a line's ends are
    /// vertices). Every point is on the body, so the box lies inside the body's true box, as a
    /// display mesh's box does (its points are on the faces): for a pre-filter that asks whether
    /// something lies inside the body's box. A mesh body's box is its triangles'.
    pub fn on_body_bounds(&self) -> Aabb3 {
        const STEPS: u8 = 8;
        let mut b = Aabb3::EMPTY;
        if let Some(m) = &self.mesh {
            for p in &m.positions {
                b.add(*p);
            }
            return b;
        }
        let Ok(brep) = self.scx() else { return b };
        let mut add = |p: Vec3| {
            if p.is_finite() {
                b.add(p);
            }
        };
        for v in brep.vertices() {
            add(sp(v.point()));
        }
        for edge in brep.edges() {
            let EdgeShape::Curve { curve, interval } = edge.shape() else { continue };
            if matches!(curve, scx_curve::Curve::Line(_)) {
                continue;
            }
            let (t0, t1) = (interval.min(), interval.max());
            for step in 1..STEPS {
                add(sp(curve.point(t0 + (t1 - t0) * (f64::from(step) / f64::from(STEPS)))));
            }
        }
        b
    }

    /// Whether [`Body::exact_bounds`] has a populated tight bounding box cache entry.
    #[doc(hidden)]
    pub fn has_cached_exact_bounds(&self) -> bool {
        self.bounds.lock().ok().is_some_and(|g| g.is_some())
    }

    /// Whether [`crate::measure_mass`] has a populated mass-properties cache entry.
    #[doc(hidden)]
    pub fn has_cached_mass(&self) -> bool {
        self.mass.lock().ok().is_some_and(|g| g.is_some())
    }

    /// Cached mass properties (`[volume, area, cx, cy, cz]`) and tight bounds (`[min_x, min_y,
    /// min_z, max_x, max_y, max_z]`) as exact IEEE-754 bit patterns, for local persistent caches.
    /// Neither for a mesh body.
    #[doc(hidden)]
    pub fn cached_measure_bits(&self) -> (Option<[u64; 5]>, Option<[u64; 6]>) {
        if self.is_mesh() {
            return (None, None);
        }
        let mass = self.mass.lock().ok().and_then(|g| *g).map(|(v, a, c)| [v.to_bits(), a.to_bits(), c.x.to_bits(), c.y.to_bits(), c.z.to_bits()]);
        let bounds = self
            .bounds
            .lock()
            .ok()
            .and_then(|g| *g)
            .map(|b| [b.min.x.to_bits(), b.min.y.to_bits(), b.min.z.to_bits(), b.max.x.to_bits(), b.max.y.to_bits(), b.max.z.to_bits()]);
        (mass, bounds)
    }

    /// Validates and seeds cached mass properties and tight bounds from exact IEEE-754 bit
    /// patterns ([`Body::cached_measure_bits`] of the same body, as a persistent cache kept them).
    /// `false`, seeding nothing, if any supplied bit pattern is not finite, has negative area, or
    /// forms an inverted box, or for a mesh body given either.
    #[doc(hidden)]
    pub fn seed_cached_measure_bits(&self, mass_bits: Option<[u64; 5]>, bounds_bits: Option<[u64; 6]>) -> bool {
        if self.is_mesh() && (mass_bits.is_some() || bounds_bits.is_some()) {
            return false;
        }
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
        if let Some(m) = mass
            && let Ok(mut slot) = self.mass.lock()
        {
            *slot = Some(m);
        }
        if let Some(b) = bounds
            && let Ok(mut slot) = self.bounds.lock()
        {
            *slot = Some(b);
        }
        true
    }

    /// Whether [`Body::exact_bounds`] is already cached for this body.
    pub(crate) fn has_cached_bounds(&self) -> bool {
        self.is_mesh() || self.bounds.lock().ok().is_some_and(|g| g.is_some())
    }

    /// A box that holds the whole body, and whether it is the exact one ([`Body::exact_bounds`]).
    /// A copy placed without a turn off the axes takes its source's exact box, moved; one turned
    /// off them the box around it, a little larger; the source is measured once for all its copies
    /// (#32748). Any other body is measured.
    ///
    /// # Errors
    /// As [`Body::exact_bounds`].
    pub fn conservative_bounds(&self) -> Result<(Aabb3, bool)> {
        if let Some(b) = self.bounds.lock().ok().and_then(|g| *g) {
            return Ok((b, true));
        }
        if let Some((b, exact)) = self.placed.as_deref().and_then(PlacedFrom::bounds) {
            if exact {
                *self.bounds.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(b);
            }
            return Ok((b, exact));
        }
        Ok((self.exact_bounds()?, true))
    }

    /// The exact box of the body's faces, edges and vertices (`scx_bodyq::tight_body_box`); a
    /// mesh body's is its triangles'. Measured once per body. A failure is not kept.
    pub fn exact_bounds(&self) -> Result<Aabb3> {
        let _span = solidcraft_profile::span("kernel", "exact_bounds");
        // Held while measuring, so callers on other threads wait for this measurement.
        let mut slot = self.bounds.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(b) = *slot {
            return Ok(b);
        }
        let b = if self.is_mesh() {
            let mut b = Aabb3::EMPTY;
            if let Some(m) = &self.mesh {
                for p in &m.positions {
                    b.add(*p);
                }
            }
            b
        } else {
            tight_box(self.scx()?)?
        };
        *slot = Some(b);
        Ok(b)
    }

    /// The body's volume, measured with exact mass properties for B-rep bodies, or from mesh
    /// triangles for mesh bodies.
    pub fn volume_at(&self, _tol: f64) -> Option<f64> {
        self.measured_volume().ok()
    }

    /// The body's volume as [`crate::measure_mass`] measures it, measured once and kept: its
    /// clones, and every later caller, read it back (#18458).
    pub(crate) fn measured_volume(&self) -> Result<f64> {
        if let Some(v) = self.volume.lock().ok().and_then(|g| *g) {
            return Ok(v);
        }
        let volume = crate::measure_mass(self)?.volume;
        if let Ok(mut slot) = self.volume.lock() {
            *slot = Some(volume);
        }
        Ok(volume)
    }

    /// A faceted solid's volume, exactly (`scx_mass::faceted_volume`: every face flat, every
    /// edge straight, closed shells).
    pub fn faceted_volume(&self) -> Result<f64> {
        scx_mass::faceted_volume(self.scx()?).map_err(|e| KernelError::Invalid(format!("faceted volume: {e}")))
    }

    /// The volume a check of this body compares: a faceted solid's exactly
    /// (`scx_mass::faceted_volume`: every face flat, every edge straight, closed shells), else
    /// [`Body::measured_volume`] (#18458).
    pub(crate) fn validated_volume(&self) -> Result<f64> {
        if let Ok(b) = self.scx()
            && let Ok(volume) = scx_mass::faceted_volume(b)
        {
            return Ok(volume);
        }
        self.measured_volume()
    }

    /// Rough heap footprint, for the evaluation cache's byte budget: the B-rep topology is what
    /// makes a kept timeline snapshot expensive, so it dominates the estimate.
    pub fn retained_bytes(&self) -> usize {
        if let Some(m) = &self.mesh {
            return m
                .positions
                .len()
                .saturating_mul(24)
                .saturating_add(m.triangles.len().saturating_mul(12))
                .saturating_add(m.corner_normals.len().saturating_mul(72));
        }
        let topology = self.topology();
        topology.face_count() * 2048 + topology.loop_places() * (512 + 96)
    }

    /// The body's triangles, `t` from its exact surfaces: scx's display plan, evaluated on the
    /// CPU, with its edges flagged for display (seams, tangent joins, protected creases).
    /// Triangles carry their face index and the edges their polylines, in the body's order;
    /// neighbouring faces share every boundary node, so the mesh is watertight wherever the
    /// B-rep is. A mesh body gives its own triangles.
    pub fn mesh(&self, t: &MeshTolerance) -> Result<Mesh> {
        crate::profile::timed(crate::profile::Kind::Tessellate, "mesh", || self.mesh_untimed(t))
    }

    fn mesh_untimed(&self, t: &MeshTolerance) -> Result<Mesh> {
        if let Some(m) = &self.mesh {
            return Ok(m.to_mesh());
        }
        // A placed copy shows its original's mesh, moved: the part is meshed once for every copy.
        if let Some((shared, m)) = self.display_of.as_deref() {
            let made = remembered(&shared.meshes, t, || shared.original.mesh_untimed(t))?;
            if let Some(placed) = placed_mesh(&made, m) {
                return Ok(placed);
            }
        }
        // Another kernel's body is drawn from its own kernel's triangles where it gives them.
        if let Some(made) = crate::mesh_cache::held_mesh(self, t) {
            return made;
        }
        match self.memo().filter(|memo| memo.meshes) {
            Some(memo) => {
                let kept: std::sync::Arc<Mesh> = remembered(&memo.made, t, || self.mesh_of(&*self.mesh_plan_shared_untimed(t)?))?;
                Ok(Mesh::clone(&kept))
            }
            // The meshes made lately are kept by body (`mesh_cache`): a feature asks for its
            // body's mesh at one tolerance several times, and the next feature for its result's.
            None if self.display_of.is_none() => crate::mesh_cache::mesh(self, t, || self.mesh_of(&*self.mesh_plan_shared_untimed(t)?)),
            None => self.mesh_of(&*self.mesh_plan_shared_untimed(t)?),
        }
    }

    /// The memo of this body's meshes or plans, when this body keeps one for its scx body.
    pub(crate) fn memo(&self) -> Option<&MeshMemo> {
        // No memo, no handover: another kernel's body is not taken over just to look.
        let memo = self.meshes.as_deref()?;
        let body = self.scx_held().ok()?.shared();
        std::sync::Arc::ptr_eq(&memo.body, body).then_some(memo)
    }

    /// The plan [`Body::mesh`] evaluates: every face's triangulation in its own parameters, each
    /// edge sampled once so faces meet exactly. For an evaluator of its own (the GPU viewport);
    /// [`Body::mesh_of`] gives its mesh without planning again.
    pub fn mesh_plan(&self, t: &MeshTolerance) -> Result<scx_tess::TessPlan> {
        self.mesh_plan_shared(t).map(std::sync::Arc::unwrap_or_clone)
    }

    /// [`Body::mesh_plan`], shared: a body keeping its display plan ([`Body::keeping_plans`])
    /// gives the plan it made at [`display_tolerance`] before, the same allocation, rather than
    /// planning again. A plan at any other tolerance is made each time.
    pub fn mesh_plan_shared(&self, t: &MeshTolerance) -> Result<std::sync::Arc<scx_tess::TessPlan>> {
        self.mesh_plan_shared_untimed(t)
    }

    fn mesh_plan_shared_untimed(&self, t: &MeshTolerance) -> Result<std::sync::Arc<scx_tess::TessPlan>> {
        let plan = || crate::profile::timed(crate::profile::Kind::Tessellate, "mesh_plan", || self.mesh_plan_untimed(t));
        match self.memo().and_then(|memo| memo.plans.as_ref()) {
            // Only the display plan: other qualities' plans and the coarse check's are made for
            // their moment and not kept for the part's whole life.
            Some(plans) if !self.is_mesh() && self.display_of.is_none() && t.key() == display_tolerance(self.size()).key() => {
                remembered(plans, t, plan)
            }
            _ => plan().map(std::sync::Arc::new),
        }
    }

    /// Display-only paths embedded as actual triangle sides on certified native spline
    /// rectangles. Leaves the body's topology unchanged.
    pub fn mesh_with_guides(&self, t: &MeshTolerance, guides: &[crate::DisplayGuide]) -> Result<crate::GuidedMesh> {
        self.require_brep("a guided display mesh")?;
        crate::mesh_cache::mesh_with_guides(self, t, guides)
    }

    fn mesh_plan_untimed(&self, t: &MeshTolerance) -> Result<scx_tess::TessPlan> {
        if self.is_mesh() {
            return Err(KernelError::Invalid("a mesh body has no surfaces to mesh".into()));
        }
        // Another kernel's body that gives its own triangles is drawn from them ([`Body::mesh`]):
        // it has no plan of scx's surfaces, and none is made from its triangles.
        if crate::mesh_cache::held_triangles(self, t).is_some() {
            return Err(KernelError::Invalid("drawn from its own kernel's triangles: no display plan".into()));
        }
        // A placed copy is planned as its original, moved (as `Body::mesh` shows the original's
        // mesh): the part is planned once for every copy.
        if let Some((shared, m)) = self.display_of.as_deref()
            && crate::placement::Rigid::of_matrix(m).is_some()
        {
            let plan = remembered(&shared.plans, t, || shared.original.mesh_plan_untimed(t))?;
            return plan.transformed(&affine_of(m)).map_err(KernelError::from);
        }
        crate::mesh_cache::display_plan(self, t)
    }

    /// The sampled display mesh at `t` ([`crate::SampledDisplay`]): drawn while the proved mesh
    /// ([`Body::mesh`]) is made in the background, never read by a decision. A placed copy's is
    /// its original's, moved, made once for every copy. An error for a body that has none (a mesh
    /// body, one another kernel draws from its own triangles): it is drawn from the mesh it has.
    pub fn sampled_display(&self, t: &MeshTolerance) -> Result<crate::SampledDisplay> {
        crate::profile::timed(crate::profile::Kind::Tessellate, "sampled_display", || crate::sampled_display::make(self, t))
    }

    /// [`Body::mesh_plan_shared`] at `t` and the mesh it gives ([`Body::mesh_of`]): the plan
    /// made once for both.
    pub fn mesh_plan_and_mesh(&self, t: &MeshTolerance) -> Result<(std::sync::Arc<scx_tess::TessPlan>, Mesh)> {
        let plan = self.mesh_plan_shared(t)?;
        let mesh = self.mesh_of(&plan)?;
        Ok((plan, mesh))
    }

    /// The mesh of `plan`, a plan [`Body::mesh_plan`] made of this body: what [`Body::mesh`]
    /// gives at the plan's tolerance.
    pub fn mesh_of(&self, plan: &scx_tess::TessPlan) -> Result<Mesh> {
        self.flagged(crate::mesh_cache::mesh_of_plan(self, plan)?)
    }

    /// The body meshed for export to `spec`, with what the tessellator reported about the faces:
    /// never the viewport ([`Body::mesh`]). Strict: a face it cannot mesh is an error naming it.
    /// A mesh body gives its own triangles.
    pub fn export_mesh(&self, spec: &MeshSpec) -> Result<(Mesh, PlanStats)> {
        self.export_mesh_with(spec, FaceModes::default())
    }

    /// [`Body::export_mesh`], with its faces on a plane and its curved faces meshed as `faces`
    /// says (main's #24520, #25950; `scx_tess::TessSpec::with_faces`): a [`PlanarFaces`] alone
    /// leaves the curved faces shaped.
    ///
    /// # Errors
    /// As [`Body::export_mesh`].
    pub fn export_mesh_with(&self, spec: &MeshSpec, faces: impl Into<FaceModes>) -> Result<(Mesh, PlanStats)> {
        let faces = faces.into();
        crate::profile::timed(crate::profile::Kind::Tessellate, "export_mesh", || {
            if let Some(m) = &self.mesh {
                return Ok((m.to_mesh(), PlanStats::default()));
            }
            crate::mesh_cache::export_mesh(self, &MeshTolerance::chord(spec.chord), spec.size, Some(spec.min_angle), faces)
        })
    }

    /// A copy of this body that keeps the meshes made of it for reuse, for as long as the copy
    /// (or a clone of it) lives: for many operations on one large body at the same tolerance,
    /// such as cutting it down to the region of each of many contacts.
    pub fn keeping_meshes(&self) -> Body {
        let Ok(held) = self.scx_held() else { return self.clone() };
        Body {
            meshes: Some(std::sync::Arc::new(MeshMemo {
                body: held.shared().clone(),
                made: std::sync::Mutex::new(Vec::new()),
                meshes: true,
                plans: None,
            })),
            ..self.clone()
        }
    }

    /// A copy of this body that keeps its display plan ([`Body::mesh_plan_shared`]) for
    /// reuse, for as long as the copy (or a clone of it) lives: a caller that plans it at display
    /// tolerance (as [`Body::unmeshed_display_faces`] does) and then draws it takes that one plan
    /// for its display mesh and the viewport's plan, rather than planning the part again. (No
    /// import check plans parts this way now: an import's holes show through
    /// [`Body::display_holes`] once the part is drawn.)
    pub fn keeping_plans(&self) -> Body {
        let Ok(held) = self.scx_held() else { return self.clone() };
        Body {
            meshes: Some(std::sync::Arc::new(MeshMemo {
                body: held.shared().clone(),
                made: std::sync::Mutex::new(Vec::new()),
                meshes: false,
                plans: Some(std::sync::Mutex::new(Vec::new())),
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
        if self.is_mesh() {
            return Ok(Vec::new());
        }
        // The crossing test below sweeps the segments along u, so its cost follows the segments
        // that overlap in u, not every pair: the cap only bounds hostile input.
        const MAX_SEGMENTS: usize = 100_000;
        let body = self.scx()?;
        let size = self.size();
        let tol = (size * 1e-6).max(1e-9);
        let chord = (size * 1e-3).max(1e-4);
        // An edge's chord: a thousandth of its own box, at most the body's.
        let edge_chord =
            |e: EdgeId| body.edge(e).and_then(|e| e.bounding_box()).map_or(chord, |b| chord.min(((b.max() - b.min()).length() * 1e-3).max(1e-9)));
        let mut crossed = Vec::new();
        for (fi, face) in body.faces().enumerate() {
            let Some(plane) = self.planar_face(fi) else { continue };
            let (o, u, v) = (plane.origin, plane.x, plane.y);
            let flat = |p: Vec3| {
                let d = p - o;
                (d.dot(u), d.dot(v))
            };
            let segments = |fine: f64| -> Result<Option<Vec<((f64, f64), (f64, f64))>>> {
                let mut segs = Vec::new();
                for use_ in face.uses() {
                    let e = use_.record().edge;
                    let pts = self.edge_curve_points(e, if fine > 0.0 { edge_chord(e) / fine } else { chord })?;
                    segs.extend(pts.windows(2).filter_map(|q| Some((flat(*q.first()?), flat(*q.get(1)?)))));
                    if segs.len() > MAX_SEGMENTS {
                        return Ok(None);
                    }
                }
                Ok(Some(segs))
            };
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
                continue;
            };
            if !crosses(&all) {
                continue;
            }
            // Sampled finer, a crossing that was only the chords' goes away.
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

    /// What the display plans made of this body left out (scx PF2907): a line per face with no
    /// triangles, with scx's cause where it gave one, in the order found: the sampled display's
    /// once one is made, which is what is drawn (behaviour decision 42), else the proved plans'. A placed copy's are its
    /// original's, which is planned for it. Empty while what is drawn is whole; asking never
    /// plans it.
    pub fn display_holes(&self) -> Vec<String> {
        if let Some((shared, _)) = self.display_of.as_deref() {
            return shared.original.display_holes();
        }
        let Ok(held) = self.scx_held() else { return Vec::new() };
        held.display_holes.lock().map(|kept| kept.drawn()).unwrap_or_default()
    }

    /// How many plans of this body were made so far, (proved, sampled): display plans under
    /// `Proofs::Prove` and proved export meshes, and display plans under `Proofs::Defer` and
    /// sampled export meshes. Shared by its clones; a placed copy's are its original's. For the
    /// tests of behaviour decision 42 (the display is never proved; an export is proved only when
    /// certified).
    #[doc(hidden)]
    pub fn display_plans_made(&self) -> (usize, usize) {
        if let Some((shared, _)) = self.display_of.as_deref() {
            return shared.original.display_plans_made();
        }
        let Ok(held) = self.scx_held() else { return (0, 0) };
        held.display_holes.lock().map(|kept| kept.made()).unwrap_or_default()
    }

    /// A line per face of this body that `mesh`, a mesh of it, has no triangles for: what a
    /// mesh written out would leave as a hole. Empty for a mesh body (its triangles are all it
    /// has) and for a whole mesh.
    pub fn mesh_holes(&self, mesh: &Mesh) -> Vec<String> {
        if self.is_mesh() {
            return Vec::new();
        }
        let mut has = vec![false; self.face_count()];
        for &f in &mesh.tri_face {
            if let Some(seen) = has.get_mut(f as usize) {
                *seen = true;
            }
        }
        has.iter()
            .enumerate()
            .filter(|(_, seen)| !**seen)
            .map(|(f, _)| format!("face {}: no triangles", solidcraft_values::numbering::shown(f)))
            .collect()
    }

    /// Faces with no triangles in the display plan.
    pub fn unmeshed_display_faces(&self) -> usize {
        if self.is_mesh() {
            return 0;
        }
        match self.mesh_plan_shared(&display_tolerance(self.size())) {
            Ok(plan) => self.faces_without_triangles(&plan),
            Err(_) => self.face_count(),
        }
    }

    /// Faces with no triangles in a coarse plan.
    pub fn unmeshed_faces(&self) -> usize {
        self.unmeshed_faces_or_why().unwrap_or_else(|_| self.face_count())
    }

    /// [`Body::unmeshed_faces`], with the plan's error where no plan can be made (every face is
    /// then left out): for the validity report to name it.
    ///
    /// The coarse plan is planned as the pin's mesher plans it, sampled (decision 42: the
    /// display is never proved; [`crate::mesh_cache::check_plan`]). Under Prove a face scx's
    /// proved refinement cannot hold (a crescent closing tangentially at a cusp, scx PF4997,
    /// sc-964 [68]) has no triangles though the body is sound. The check's plan is never drawn,
    /// so it leaves the body's display holes as they are.
    pub(crate) fn unmeshed_faces_or_why(&self) -> Result<usize> {
        if self.is_mesh() {
            return Ok(0);
        }
        let t = MeshTolerance::chord(coarse_tolerance(self.size()));
        self.check_plan_untimed(&t).map(|plan| self.faces_without_triangles(&plan))
    }

    /// The validity check's plan at `t`, routed as [`Body::mesh_plan`] routes a display plan:
    /// refused for a body another kernel draws from its own triangles (scx has no plan of it; the
    /// pin asks that kernel), and a rigidly placed copy planned once as its original, moved.
    fn check_plan_untimed(&self, t: &MeshTolerance) -> Result<std::sync::Arc<scx_tess::TessPlan>> {
        if crate::mesh_cache::held_triangles(self, t).is_some() {
            return Err(KernelError::Invalid("drawn from its own kernel's triangles: no display plan".into()));
        }
        if let Some((shared, m)) = self.display_of.as_deref()
            && crate::placement::Rigid::of_matrix(m).is_some()
        {
            let plan = remembered(&shared.check_plans, t, || shared.original.check_plan_untimed(t).map(std::sync::Arc::unwrap_or_clone))?;
            return plan.transformed(&affine_of(m)).map(std::sync::Arc::new).map_err(KernelError::from);
        }
        crate::mesh_cache::check_plan(self, t).map(std::sync::Arc::new)
    }

    /// How many of the body's faces `plan` gives no triangles.
    fn faces_without_triangles(&self, plan: &scx_tess::TessPlan) -> usize {
        let Ok(body) = self.scx() else { return 0 };
        let has = plan.faces_with_triangles(body.face_slots());
        body.faces().filter(|f| !has.get(f.id().index()).copied().unwrap_or(false)).count()
    }

    fn flagged(&self, mut m: Mesh) -> Result<Mesh> {
        self.flag_mesh_edges(&mut m);
        Ok(m)
    }

    /// Sets a mesh's seam, smooth and sharp edge flags from this body.
    pub fn flag_mesh_edges(&self, mesh: &mut Mesh) {
        if !self.is_mesh() {
            mesh.seams = crate::topo::seam_flags(self, mesh);
            (mesh.smooth_edges, mesh.sharp_edges) = crate::smooth_edges::flags(self, mesh);
        }
    }

    /// Which of a mesh's edges join their faces tangentially.
    pub fn tangent_joins(&self, mesh: &Mesh) -> Vec<bool> {
        if self.is_mesh() { Vec::new() } else { crate::smooth_edges::tangent_joins(self, mesh) }
    }

    /// Every edge as a polyline within `tol` of its curve, with its midpoint and length.
    pub fn edges(&self, tol: f64) -> Result<Vec<EdgeInfo>> {
        self.each_edge(tol, |index, edge, points| {
            let (mid, length) = match edge {
                Some(edge) => edge_mid_length(edge, &points),
                None => polyline_mid(&points),
            };
            EdgeInfo { index, points, mid, length }
        })
    }

    /// Every edge as a polyline within `tol` of its curve.
    pub fn edge_polylines(&self, tol: f64) -> Result<Vec<Vec<Vec3>>> {
        self.each_edge(tol, |_, _, points| points)
    }

    /// Each edge's two ends, in the body's edge order: its two vertices' points, sampling no
    /// curve. `tol` is the polylines' chord, which only a mesh body's edges read; a mesh edge
    /// without points is left out.
    pub fn edge_ends(&self, tol: f64) -> Result<Vec<[Vec3; 2]>> {
        if self.mesh.is_some() {
            let ends = self.each_edge(tol, |_, _, points| Some([*points.first()?, *points.last()?]))?;
            return Ok(ends.into_iter().flatten().collect());
        }
        let b = self.scx()?;
        (0..self.edge_count())
            .map(|index| {
                let edge = b.edge(self.edge_id(index)?).ok_or_else(|| KernelError::Invalid("edge reference".into()))?;
                Ok([sp(edge.start().point()), sp(edge.end().point())])
            })
            .collect()
    }

    /// Edge `index` (in the body's edge order) as a polyline within `tol` of its curve: the one
    /// [`Body::edge_polylines`] gives for it, sampling no other edge. `None` when there is no
    /// such edge.
    pub fn edge_polyline(&self, index: usize, tol: f64) -> Result<Option<Vec<Vec3>>> {
        if let Some(mb) = &self.mesh {
            return Ok(mb.to_mesh().edges.into_iter().nth(index));
        }
        let body = self.scx()?;
        let Some(edge) = crate::scx::edges_of(body).nth(index) else { return Ok(None) };
        Ok(Some(self.edge_points(edge.id(), tol)?))
    }

    /// Two boxes, one of which holds every point [`Body::edges`] and [`Body::edge_polylines`]
    /// give, up to the rounding of evaluating them, read from scx's edge boxes (each edge grown by
    /// its accuracy and the body's resolution) without sampling the edges. The same box twice: an
    /// scx body is never placed lazily. `None` for a mesh body or an edge scx cannot enclose. A
    /// body with no edge has empty boxes.
    pub fn edge_point_bounds(&self) -> Option<[Aabb3; 2]> {
        if self.mesh.is_some() {
            return None;
        }
        let body = self.scx().ok()?;
        let mut b = Aabb3::EMPTY;
        for edge in body.edges() {
            let e = edge.bounding_box()?;
            let (lo, hi) = (e.min(), e.max());
            b.add(Vec3::new(lo.x, lo.y, lo.z));
            b.add(Vec3::new(hi.x, hi.y, hi.z));
        }
        Some([b, b])
    }

    /// Whether an edge of the body may lie within `reach` of `p`, as [`Body::nearest_edge`]
    /// measures it: `false` only when `p` is out of `reach` of both of its
    /// [`Body::edge_point_bounds`] (one of which holds every point its edges are sampled at, so
    /// every segment between two of them), past a margin for rounding. `true` where no box is
    /// proved (a mesh body, an edge scx cannot enclose), and for anything not finite.
    #[must_use]
    pub fn edges_may_reach(&self, p: Vec3, reach: f64) -> bool {
        let Some(boxes) = self.edge_point_bounds() else {
            return true;
        };
        boxes.iter().any(|b| point_may_reach_box(b, p, reach))
    }

    /// Each face's box, in face order (scx's face boxes): a point further than `r` from a face's
    /// box is further than `r` from the face. `None` for a mesh body, or a face scx cannot box.
    pub fn face_boxes(&self) -> Option<Vec<Aabb3>> {
        if self.mesh.is_some() {
            return None;
        }
        let body = self.scx().ok()?;
        (0..self.face_count())
            .map(|f| {
                let e = body.face(self.face_id(f).ok()?)?.bounding_box()?;
                let (lo, hi) = (e.min(), e.max());
                Some(Aabb3 { min: Vec3::new(lo.x, lo.y, lo.z), max: Vec3::new(hi.x, hi.y, hi.z) })
            })
            .collect()
    }

    /// For each face, in face order, whether its box ([`Body::face_boxes`]) lies within `tol` plus
    /// the body's tolerance of `p` (main's #31281 culling): [`Body::point_lies_on_face`] takes a
    /// foot within `tol` of the face, so a face whose box is further than that cannot hold `p`.
    /// `None` for a mesh body, or one scx cannot box.
    #[must_use]
    pub fn faces_near(&self, p: Vec3, tol: f64) -> Option<Vec<bool>> {
        let reach = tol + self.tolerance().max(tol);
        Some(self.face_boxes()?.iter().map(|b| b.distance_to(p) <= reach).collect())
    }

    fn each_edge<T>(&self, tol: f64, mut make: impl FnMut(usize, Option<scx_brep::Edge<'_>>, Vec<Vec3>) -> T) -> Result<Vec<T>> {
        if let Some(mb) = &self.mesh {
            let m = mb.to_mesh();
            return Ok(m.edges.into_iter().enumerate().map(|(index, points)| make(index, None, points)).collect());
        }
        let body = self.scx()?;
        let mut out = Vec::with_capacity(self.edge_count());
        let sampler = self.edge_sampler(tol);
        for (index, edge) in crate::scx::edges_of(body).enumerate() {
            let points = self.edge_points_by(edge.id(), tol, sampler.as_ref())?;
            out.push(make(index, Some(edge), points));
        }
        Ok(out)
    }

    /// How far [`Body::planar_edges`] lets a piece lie from its edge's curve: see
    /// [`planar_edges_tolerance_at`].
    pub fn planar_edges_tolerance(&self) -> f64 {
        planar_edges_tolerance_at(self.size())
    }

    /// [`Body::planar_edges_tolerance`] by the body's exact size.
    pub fn exact_planar_edges_tolerance(&self) -> Result<f64> {
        self.require_brep("the precision of a body's faces")?;
        let size = self.exact_bounds()?.diagonal();
        if !size.is_finite() {
            return Err(KernelError::Failed("the precision of a body's faces: its exact box has no finite size".into()));
        }
        Ok(planar_edges_tolerance_at(size))
    }

    /// The frame of a SolidCraft plane, as scx's projections take it.
    fn frame_of(plane: &solidcraft_values::Plane) -> Option<scx_num::frame::Frame> {
        scx_num::frame::Frame::from_axes(xp(plane.origin), xv(plane.x), xv(plane.normal())).ok()
    }

    /// Edges `indices` read exactly in `plane` (`scx_bodyq::project_edges`): each edge's pieces,
    /// `None` for an edge that does not lie in a plane parallel to it.
    pub fn planar_edges(&self, plane: &solidcraft_values::Plane, indices: &[usize]) -> Vec<Option<Vec<scx_planar::SketchPiece>>> {
        let none = || vec![None; indices.len()];
        let (Ok(body), Some(frame)) = (self.scx(), Self::frame_of(plane)) else { return none() };
        let Ok(edges) = indices.iter().map(|&i| self.edge_id(i)).collect::<Result<Vec<_>>>() else { return none() };
        // Only an edge in a parallel plane is read (a drawing must not measure a flattened
        // image), or a cylinder's free-form rim read along its axis.
        let read = crate::scx::with_cx(|cx| {
            let mut out = Vec::with_capacity(edges.len());
            for &e in &edges {
                if scx_bodyq::edge_has_parallel_projection(body, e, &frame, cx)? {
                    out.push(scx_bodyq::project_edges(body, &frame, &[e], cx)?.pop().flatten());
                } else {
                    let rim = scx_bodyq::cylinder_edge_projection(body, e, &frame);
                    out.push(rim.map(|segs| segs.into_iter().map(scx_planar::SketchPiece::Seg).collect()));
                }
            }
            Ok::<_, scx_planar::SketchProjectionError>(out)
        });
        read.unwrap_or_else(|e| {
            log::warn!("planar edges: {e:?}");
            none()
        })
    }

    /// [`Body::planar_edges`]; `nets` is not read (scx refuses past its budget instead).
    pub fn planar_edges_within(
        &self,
        plane: &solidcraft_values::Plane,
        indices: &[usize],
        nets: &mut usize,
    ) -> Vec<Option<Vec<scx_planar::SketchPiece>>> {
        let _ = nets;
        self.planar_edges(plane, indices)
    }

    /// Edge `edge` projected onto `plane` and classified into sketch geometry
    /// (`scx_bodyq::projected_edge`), each image within `max_coord`, at most `limit` pieces. A
    /// free-form rim of a cylinder seen along its axis is read first as its circle's arc.
    pub fn projected_edge(
        &self,
        plane: &solidcraft_values::Plane,
        edge: usize,
        limit: usize,
        max_coord: f64,
    ) -> std::result::Result<Option<Vec<scx_planar::SketchImage>>, crate::projection::ProjectionRefused> {
        let refused = |why: String| crate::projection::ProjectionRefused(why);
        let (Ok(body), Ok(e)) = (self.scx(), self.edge_id(edge)) else { return Ok(None) };
        let frame = Self::frame_of(plane).ok_or_else(|| refused("the sketch plane is not a frame".into()))?;
        if let Some(arcs) = scx_bodyq::cylinder_edge_projection(body, e, &frame).filter(|arcs| !arcs.is_empty() && arcs.len() <= limit.max(1)) {
            return Ok(Some(arcs.into_iter().map(scx_planar::SketchImage::Segment).collect()));
        }
        crate::scx::with_cx(|cx| scx_bodyq::projected_edge(body, e, &frame, limit, max_coord, cx)).map_err(|e| refused(format!("{e:?}")))
    }

    /// [`Body::projected_edge`]; `nets` is not read.
    pub fn projected_edge_within(
        &self,
        plane: &solidcraft_values::Plane,
        edge: usize,
        limit: usize,
        max_coord: f64,
        nets: &mut usize,
    ) -> std::result::Result<Option<Vec<scx_planar::SketchImage>>, crate::projection::ProjectionRefused> {
        let _ = nets;
        self.projected_edge(plane, edge, limit, max_coord)
    }

    /// A free-form edge on a cylinder whose axis is square to `plane`, read along the axis: its
    /// arcs (`scx_bodyq::cylinder_edge_projection`).
    pub fn cylinder_edge_projection(&self, plane: &solidcraft_values::Plane, edge: usize) -> Option<Vec<scx_planar::Seg2>> {
        let (body, e) = (self.scx().ok()?, self.edge_id(edge).ok()?);
        scx_bodyq::cylinder_edge_projection(body, e, &Self::frame_of(plane)?)
    }

    /// Edge `edge`, lying in a plane parallel to `plane` and held as a free-form curve, as the
    /// arc of the circle its ends and the directions it leaves them in give
    /// (`scx_bodyq::end_tangent_circle_projection`): the end of a variable round, read as the
    /// circle of the ball it ends on. `None` for a mesh body, an edge not in a plane parallel to
    /// `plane`, an analytic curve, and an edge that is no such arc.
    pub fn end_tangent_circle_projection(&self, plane: &solidcraft_values::Plane, edge: usize) -> Option<Vec<scx_planar::SketchPiece>> {
        let (body, e, frame) = (self.scx().ok()?, self.edge_id(edge).ok()?, Self::frame_of(plane)?);
        let read = crate::scx::with_cx(|cx| {
            if !scx_bodyq::edge_has_parallel_projection(body, e, &frame, cx)? {
                return Ok(None);
            }
            let tolerance = scx_num::units::Length::from_mm(round_edge_tolerance_at(self.size()));
            scx_bodyq::end_tangent_circle_projection(body, e, &frame, tolerance, cx)
        });
        read.ok().flatten().map(|seg| vec![scx_planar::SketchPiece::Seg(seg)])
    }

    /// The nearest points of face `face` of this body and face `other_face` of `other` held to
    /// the plane through `origin` square to `along` (a section across a path at `origin`), and
    /// their distance: each face's exact nearest point slid along the face back into that plane,
    /// by turns until the distance stops shrinking by more than `tol`
    /// (`scx_bodyq::faces_nearest_in_section`). A face that does not reach the plane, and a
    /// distance not settled to `tol`, are said so ([`SectionNearest`]), never a distance.
    ///
    /// # Errors
    /// An index past either body's faces, inputs not finite, a zero `along`, a `tol` not finite
    /// and positive, a mesh body, and scx's refusals.
    pub fn nearest_in_section(
        &self,
        face: usize,
        other: &Body,
        other_face: usize,
        origin: [f64; 3],
        along: [f64; 3],
        tol: f64,
    ) -> Result<SectionNearest> {
        let faces = [(self.scx()?, self.face_id(face)?), (other.scx()?, other.face_id(other_face)?)];
        let (mut budget, stop) = work();
        let found =
            scx_bodyq::faces_nearest_in_section(faces, crate::scx::point(origin), XVec3::new(along[0], along[1], along[2]), tol, &mut budget, &stop)
                .map_err(|e| bodyq_error("nearest points in a section", e))?;
        Ok(match found {
            scx_bodyq::SectionNearest::Found { points, gap, .. } => SectionNearest::Found { points: points.map(|p| [p.x, p.y, p.z]), gap },
            scx_bodyq::SectionNearest::NoAnswer => SectionNearest::NoAnswer,
            scx_bodyq::SectionNearest::OffSection => SectionNearest::OffSection,
            scx_bodyq::SectionNearest::Unsettled => SectionNearest::Unsettled,
        })
    }

    /// Each face's area, centroid and plane normal (when flat). A B-rep's are exact (no tolerance):
    /// the area and its centroid integrated over the face's surface and trim
    /// ([`Body::face_centroid`]), the outward normal of a face on a plane
    /// (`scx_bodyq::face_plane_normal`). A face of no area, and one scx cannot
    /// measure, keeps its index with area 0, its centroid at the origin and no normal; a stop is
    /// passed on. A mesh body's are its triangles'.
    pub fn faces(&self, _tol: f64) -> Result<Vec<FaceInfo>> {
        let stopped = || KernelError::Stopped("face measurement cancelled".into());
        if crate::watch::stopped() {
            return Err(stopped());
        }
        let Some(mb) = &self.mesh else {
            self.scx()?;
            return (0..self.face_count())
                .map(|index| {
                    if crate::watch::stopped() {
                        return Err(stopped());
                    }
                    let unmeasured = FaceInfo { index, area: 0.0, centroid: Vec3::ZERO, plane_normal: None };
                    let read = self.face_centroid(index).and_then(|measured| Ok((measured, self.face_plane_normal(index)?)));
                    let (measured, normal) = match read {
                        Ok(read) => read,
                        Err(e) if matches!(e.peeled(), KernelError::Stopped(_)) => return Err(e),
                        Err(_) => return Ok(unmeasured),
                    };
                    let Some((area, centroid)) = measured else { return Ok(unmeasured) };
                    let plane_normal = normal.map(|n| Vec3::new(n.value[0], n.value[1], n.value[2]));
                    Ok(FaceInfo { index, area, centroid, plane_normal })
                })
                .collect();
        };
        crate::meshbody::face_info(&mb.positions, &mb.triangles).map(|face| vec![face])
    }

    /// The edge nearest `p` and its distance: for a B-rep, the exact distance to each edge's own
    /// curve over its interval (`scx_bodyq::edge_distance`), the edges read nearest box first and
    /// none whose box lies farther than the nearest found; an edge whose curve scx can't invert is
    /// measured to its polyline within `tol`. Ties go to the lower index. A mesh body's edges are
    /// its polylines.
    pub fn nearest_edge(&self, p: Vec3, tol: f64) -> Result<Option<(usize, f64)>> {
        if self.mesh.is_none() && p.is_finite() {
            return self.nearest_edge_exact(p, tol);
        }
        Ok(Body::nearest_edge_on_lines(&self.edge_polylines(tol)?, p))
    }

    /// The edge of `lines` (each edge's polyline, as [`Body::edge_polylines`] gives them) closest
    /// to `p`, and its distance, for a caller that samples them once for many points. For a B-rep
    /// [`Body::nearest_edge`] measures the exact curves instead, so the two agree within the
    /// polylines' tolerance only. Edges in order, a segment replacing the best only when strictly
    /// nearer, so the first of equally near edges; `None` with no segment.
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

    /// [`Body::nearest_edge`] of a B-rep body, exactly.
    fn nearest_edge_exact(&self, p: Vec3, tol: f64) -> Result<Option<(usize, f64)>> {
        let body = self.scx()?;
        let at = xp(p);
        // Each edge by how near its box comes to `p`, a lower bound on its distance (scx's edge
        // box holds the edge, grown by its accuracy); an edge with no box is read first.
        let mut order: Vec<(f64, usize, EdgeId)> = crate::scx::edges_of(body)
            .enumerate()
            .map(|(index, edge)| {
                let below = edge.bounding_box().map_or(0.0, |b| {
                    let (lo, hi) = (b.min(), b.max());
                    let gap = |v: f64, l: f64, h: f64| (l - v).max(v - h).max(0.0);
                    let d = Vec3::new(gap(p.x, lo.x, hi.x), gap(p.y, lo.y, hi.y), gap(p.z, lo.z, hi.z));
                    if d.is_finite() { d.len() } else { 0.0 }
                });
                (below, index, edge.id())
            })
            .collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut best: Option<(usize, f64)> = None;
        for (below, index, id) in order {
            if best.is_some_and(|(_, d)| below > d) {
                break;
            }
            let (mut budget, stop) = work();
            let d = match scx_bodyq::edge_distance(body, id, at, &mut budget, &stop) {
                Ok(d) if d.mm().is_finite() => d.mm(),
                // A curve scx can't invert: its polyline within `tol`.
                _ => self
                    .edge_points(id, tol)?
                    .windows(2)
                    .filter_map(|w| Some(p.dist_to_segment(*w.first()?, *w.get(1)?)))
                    .fold(f64::INFINITY, f64::min),
            };
            if d.is_finite() && best.is_none_or(|(bi, bd)| d < bd || (d == bd && index < bi)) {
                best = Some((index, d));
            }
        }
        Ok(best)
    }

    /// Where `p` lies against `mesh`, this mesh body's own facets.
    fn classify_in_mesh(&self, mesh: &solidcraft_geom::Mesh, p: Vec3) -> PointClass {
        let tolerance = self.tolerance();
        let near = mesh
            .triangles
            .iter()
            .filter_map(|t| mesh.tri(t))
            .any(|[a, b, c]| solidcraft_geom::compare::closest_on_triangle(p, a, b, c).dist(p) <= tolerance);
        if near {
            PointClass::OnBoundary
        } else if mesh.contains(p) {
            PointClass::Inside
        } else {
            PointClass::Outside
        }
    }

    /// Where `p` lies against the body (`scx_bodyq::classify_point`): in its material, outside
    /// it, or within its tolerance of its boundary. A mesh body classifies by its triangles.
    pub fn classify_point(&self, p: Vec3) -> Result<PointClass> {
        let _span = solidcraft_profile::span("kernel", "classify_point");
        if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            return Err(KernelError::Invalid(format!("point classification: the point {p} is not finite")));
        }
        if let Some(m) = &self.mesh {
            return Ok(self.classify_in_mesh(&m.to_mesh(), p));
        }
        let body = self.scx()?;
        let (mut budget, stop) = work();
        match scx_bodyq::classify_point(body, xp(p), &mut budget, &stop).map_err(|e| bodyq_error("point classification", e))? {
            scx_bodyq::PointClass::In(r) => Ok(if body.region(r).is_some_and(|r| r.is_solid()) { PointClass::Inside } else { PointClass::Outside }),
            _ => Ok(PointClass::OnBoundary),
        }
    }

    /// The point of face `face_index`'s outline nearest `point` within `tolerance`, if any.
    pub fn point_within_face_outline(&self, face_index: usize, point: Vec3, tolerance: f64) -> Result<Option<Vec3>> {
        let (Ok(body), Ok(face)) = (self.scx(), self.face_id(face_index)) else { return Ok(None) };
        let (mut budget, stop) = work();
        match scx_bodyq::point_within_face_outline(body, face, xp(point), Length::from_mm(tolerance), &mut budget, &stop) {
            Ok(found) => Ok(found.map(sp)),
            Err(scx_bodyq::BodyqError::Refused(_)) => Ok(None),
            Err(e) => Err(bodyq_error("point within face outline", e)),
        }
    }

    /// The point of face `face_index` within `tolerance` of `point`, if `point` lies on it: the
    /// foot inside the face's loops or on one of its edges, as the pin's `point_on_face`
    /// (`scx_bodyq::point_on_face`, sc-911 G10 [170]). A tolerance not above 0 finds nothing.
    pub fn point_lies_on_face(&self, face_index: usize, point: Vec3, tolerance: f64) -> Result<Option<Vec3>> {
        let (Ok(body), Ok(face)) = (self.scx(), self.face_id(face_index)) else { return Ok(None) };
        let (mut budget, stop) = work();
        match scx_bodyq::point_on_face(body, face, xp(point), Length::from_mm(tolerance), &mut budget, &stop) {
            Ok(found) => Ok(found.map(sp)),
            Err(scx_bodyq::BodyqError::Refused(_)) => Ok(None),
            Err(e) => Err(bodyq_error("point on face", e)),
        }
    }

    /// Face `face_index`'s exact area (`scx_mass::face_area`), kept once measured; `None` past
    /// the body's faces.
    pub fn face_area(&self, face_index: usize) -> Result<Option<f64>> {
        if let Some(area) = self.kept_face_area(face_index) {
            return Ok(Some(area));
        }
        let (Ok(body), Ok(id)) = (self.scx(), self.face_id(face_index)) else { return Ok(None) };
        let Some(face) = body.face(id) else { return Ok(None) };
        let accuracy = scx_mass::RelAccuracy::new(FACE_AREA_ACCURACY).map_err(|e| KernelError::Internal(format!("face area: {e:?}")))?;
        let (mut budget, stop) = work();
        let mut scratch = scx_brep::op::Scratch::new();
        let area = scx_mass::face_area(face, accuracy, &mut scratch, &mut budget, &stop).map_err(|e| unmeasured_face("face area", &e))?.value;
        if let Ok(mut kept) = self.face_areas.lock() {
            if kept.len() <= face_index {
                kept.resize(face_index + 1, None);
            }
            if let Some(slot) = kept.get_mut(face_index) {
                *slot = Some(area);
            }
        }
        Ok(Some(area))
    }

    /// The area of face `face_index` and the centroid of that area, from its exact surface and
    /// trim: the face alone as a sheet ([`crate::surfaces::face_sheet`]), its area and first
    /// moment of area integrated by `scx_mass::mass` at [`FACE_AREA_ACCURACY`]; no mesh. `None`
    /// for a mesh body, an index out of range or a face of no area.
    ///
    /// # Errors
    /// scx's failure to integrate the face.
    pub fn face_centroid(&self, face_index: usize) -> Result<Option<(f64, Vec3)>> {
        if self.is_mesh() || face_index >= self.face_count() {
            return Ok(None);
        }
        let sheet = crate::surfaces::face_sheet(self, face_index)?;
        let body = sheet.scx()?;
        let accuracy = scx_mass::RelAccuracy::new(FACE_AREA_ACCURACY).map_err(|e| KernelError::Internal(format!("face centroid: {e:?}")))?;
        let (mut budget, stop) = work();
        let mut scratch = scx_brep::op::Scratch::new();
        let m = scx_mass::mass(body, &scx_mass::MassSpec::new(accuracy), &mut scratch, &mut budget, &stop)
            .map_err(|e| unmeasured_face("face centroid", &e))?;
        Ok(m.area_centroid().filter(|_| m.area > 0.0).map(|c| (m.area, sp(c))))
    }

    fn kept_face_area(&self, face_index: usize) -> Option<f64> {
        self.face_areas.lock().ok().and_then(|kept| kept.get(face_index).copied().flatten())
    }

    /// For tests: whether [`Body::face_area`] is kept for face `face_index`.
    #[doc(hidden)]
    pub fn has_kept_face_area(&self, face_index: usize) -> bool {
        self.kept_face_area(face_index).is_some()
    }

    /// Face `face_index`'s outward unit normal at the point of it nearest `point`
    /// (`scx_bodyq::face_normal_at`); `None` past the faces.
    pub fn face_normal_at(&self, face_index: usize, point: Vec3) -> Result<Option<Vec3>> {
        let (Ok(body), Ok(face)) = (self.scx(), self.face_id(face_index)) else { return Ok(None) };
        if !point.is_finite() {
            return Ok(None);
        }
        let (mut budget, stop) = work();
        match scx_bodyq::face_normal_at(body, face, xp(point), &mut budget, &stop) {
            Ok(n) => Ok(n.map(sv)),
            Err(e) => Err(bodyq_error("face normal", e)),
        }
    }

    /// Points strictly inside the body's material, at most one just under each face, from at most
    /// `max` faces spread evenly over its face list (main's `Body::material_points`, #31598):
    /// from a face's inner point (`scx_brep::Face::inner_point`) the probe steps along the
    /// face's normal there, to either side, and keeps the first point that classifies inside
    /// ([`Body::classify_point`]). The first step is a hundredth of the body box's diagonal (at
    /// least four times the body's tolerance); each round that finds no material tries a
    /// quarter as far (a thin wall), down to that floor, six rounds at most. Unlike points of
    /// the body's box these lie in the walls of a hollow body too. A face whose point, normal
    /// or classification fails gives none. Exact, no mesh.
    ///
    /// # Errors
    /// A mesh body; a cancelled evaluation.
    pub fn material_points(&self, max: usize) -> Result<Vec<Vec3>> {
        const ROUNDS: usize = 6;
        let body = self.scx()?;
        let count = self.face_count();
        if max == 0 || count == 0 {
            return Ok(Vec::new());
        }
        let stride = count.div_ceil(max).max(1);
        let floor = 4.0 * self.tolerance();
        if !(floor.is_finite() && floor > 0.0) {
            return Ok(Vec::new());
        }
        let first = body.bounding_box().map_or(0.0, |e| 0.01 * (e.max() - e.min()).length());
        let mut out = Vec::new();
        for index in (0..count).step_by(stride) {
            if crate::watch::cancelled() {
                return Err(crate::watch::cancelled_error("material points"));
            }
            let Some(p) = self.face_id(index).ok().and_then(|f| body.face(f)).and_then(|f| f.inner_point()).map(sp) else { continue };
            let Ok(Some(n)) = self.face_normal_at(index, p) else { continue };
            let mut step = if first.is_finite() && first > floor { first } else { floor };
            'rounds: for _ in 0..ROUNDS {
                for q in [p - n * step, p + n * step] {
                    if matches!(self.classify_point(q), Ok(PointClass::Inside)) {
                        out.push(q);
                        break 'rounds;
                    }
                }
                if step <= floor {
                    break;
                }
                step = (step * 0.25).max(floor);
            }
        }
        Ok(out)
    }

    /// The faces among `among` flush with face `face`: on one plane with it, their outward sides
    /// the same way round, with or without an edge between them (`scx_bodyq::faces_flush_with`,
    /// main's `Body::faces_flush_with`, #24180 W19). `face` itself and a face that is not flat
    /// are never among them: the pieces of a plate's face a notch or a slot splits apart.
    ///
    /// # Errors
    /// An index past the faces; a mesh body; scx's errors.
    pub fn faces_flush_with(&self, face: usize, among: &[usize]) -> Result<Vec<usize>> {
        let body = self.scx()?;
        let f = self.face_id(face)?;
        let ids = among.iter().map(|&g| self.face_id(g).map(|id| (g, id))).collect::<Result<Vec<_>>>()?;
        let asked: Vec<FaceId> = ids.iter().map(|&(_, id)| id).collect();
        let flush = scx_bodyq::faces_flush_with(body, f, &asked).map_err(|e| bodyq_error("faces flush with a face", e))?;
        Ok(ids.into_iter().filter(|(_, id)| *id != f && flush.contains(id)).map(|(g, _)| g).collect())
    }

    /// Face `face_index`'s principal curvatures at `point`, signed by its outward normal; `None`
    /// past the faces or where `point` is not on the face (`scx_bodyq::face_normal_at` decides
    /// that, within the face's coincidence: `scx_bodyq::principal_curvatures` reads the
    /// untrimmed surface).
    pub fn face_principal_curvatures_at(&self, face_index: usize, point: Vec3) -> Result<Option<[f64; 2]>> {
        if self.face_normal_at(face_index, point)?.is_none() {
            return Ok(None);
        }
        let (Ok(body), Ok(face)) = (self.scx(), self.face_id(face_index)) else { return Ok(None) };
        let (mut budget, stop) = work();
        match scx_bodyq::principal_curvatures(body, face, xp(point), &mut budget, &stop) {
            Ok(p) => Ok(Some([p.k1, p.k2])),
            Err(e) => Err(bodyq_error("face curvature", e)),
        }
    }

    /// Each point's material class and, on the boundary, its face and outward normal
    /// (`scx_bodyq::classify_with_normals`). A boundary point where the face has no normal (a
    /// cone's apex) is on it with none, and the other points keep their answers (decision 105).
    pub fn classify_points_with_normals(
        &self,
        points: &[Vec3],
        face: Option<crate::points::PointNormalFace>,
    ) -> Result<Vec<crate::points::ClassifiedPoint>> {
        use crate::points::{ClassifiedPoint, PointNormalFace, UnitNormal};
        let body = self.scx()?;
        let points: Vec<Point3> = points.iter().map(|p| xp(*p)).collect();
        let face = match face {
            Some(PointNormalFace::Index(i)) => Some(scx_bodyq::NormalFace::Face(self.face_id(i)?)),
            Some(PointNormalFace::Point(p)) => Some(scx_bodyq::NormalFace::At(Point3::new(p[0], p[1], p[2]))),
            None => None,
        };
        let (mut budget, stop) = work();
        let classes =
            scx_bodyq::classify_with_normals(body, &points, face, &mut budget, &stop).map_err(|e| bodyq_error("classify points with normals", e))?;
        classes
            .into_iter()
            .map(|c| match c {
                scx_bodyq::ClassifiedPoint::Inside => Ok(ClassifiedPoint::Inside),
                scx_bodyq::ClassifiedPoint::Outside => Ok(ClassifiedPoint::Outside),
                scx_bodyq::ClassifiedPoint::On { face, normal } => {
                    let face =
                        self.face_index(face).ok_or_else(|| KernelError::Internal("a classified point on a face the body does not have".into()))?;
                    // Rounded once from the exact normal: within a few ulps of it.
                    let normal = normal.map(|n| UnitNormal { value: [n.x, n.y, n.z], bound: 1e-12 });
                    Ok(ClassifiedPoint::On { face, normal })
                }
                _ => Err(KernelError::Internal("a point class scx gives that is not read here".into())),
            })
            .collect()
    }

    /// Which sides of the plane through `p` square to `normal` have material next to `p`.
    pub fn material_sides_at(&self, p: Vec3, normal: Vec3) -> Result<crate::MaterialSides> {
        if !p.is_finite() || !normal.is_finite() {
            return Ok(crate::MaterialSides::default());
        }
        if self.is_mesh() {
            let Some(unit) = normal.normalized() else { return Ok(crate::MaterialSides::default()) };
            let step = (self.size() * 1e-5).max(self.tolerance() * 4.0).max(1e-5);
            let in_dir = |s: f64| matches!(self.classify_point(p + unit * s), Ok(PointClass::Inside));
            return Ok(crate::MaterialSides { negative: in_dir(-step), positive: in_dir(step) });
        }
        let body = self.scx()?;
        let (mut budget, stop) = work();
        match scx_bodyq::material_sides_at(body, xp(p), xv(normal), &mut budget, &stop) {
            Ok(sides) => Ok(sides),
            Err(scx_bodyq::BodyqError::Refused(_)) => Ok(crate::MaterialSides::default()),
            Err(e) => Err(bodyq_error("material sides", e)),
        }
    }

    /// Where the line through `through` along `direction` meets face `face_index`, nearest
    /// `through` (`scx_bodyq::face_line_nearest`).
    pub fn face_line_hit(&self, face_index: usize, through: Vec3, direction: Vec3) -> Result<Option<Vec3>> {
        if let Some(m) = &self.mesh {
            let Some(d) = direction.normalized().filter(|_| through.is_finite()) else { return Ok(None) };
            if face_index != 0 {
                return Ok(None);
            }
            let ahead = crate::meshbody::mesh_ray(m, through, d).map(|(t, _)| t);
            let behind = crate::meshbody::mesh_ray(m, through, d * -1.0).map(|(t, _)| -t);
            let nearer = match (ahead, behind) {
                (Some(a), Some(b)) => Some(if a <= -b { a } else { b }),
                (a, b) => a.or(b),
            };
            return Ok(nearer.map(|t| through + d * t));
        }
        let (Ok(body), Ok(face)) = (self.scx(), self.face_id(face_index)) else { return Ok(None) };
        let tie = Length::from_mm((self.size() * 1e-9).max(1e-9));
        let (mut budget, stop) = work();
        match scx_bodyq::face_line_nearest(body, face, xp(through), xv(direction), tie, &mut budget, &stop) {
            Ok(hit) => Ok(hit.map(sp)),
            Err(scx_bodyq::BodyqError::Refused(_)) => Ok(None),
            Err(e) => Err(bodyq_error("line meets face", e)),
        }
    }

    /// A point of face `face_index` near `near` that keeps clear of the face's edges, so a pick
    /// there finds the face alone (the nearest such point past an edge or a square corner): at
    /// least `reach` from every edge of it but its seams, or less on a face narrower than twice
    /// that (`scx_bodyq::face_point_clear_of_edges`), decided exactly on the face's surface,
    /// trims and edges, no mesh. `None` for a mesh body, an index out of range, a point or reach
    /// that is not usable, and a face with no point clear of its edges; `Err` for the kernel's
    /// failure. Past a round edge the point comes back the margin clear but some way round the
    /// edge from straight in from the pick, as solidcore's did (PF5539).
    ///
    /// The body and face are looked up first: a body whose B-rep cannot be handed to scx (another
    /// kernel's) also answers `None`, as solidcore's `ops_body()` lookup did.
    pub fn face_point_clear_of_edges(&self, face_index: usize, near: Vec3, reach: f64) -> Result<Option<Vec3>> {
        if self.mesh.is_some() {
            return Ok(None);
        }
        let (Ok(body), Ok(face)) = (self.scx(), self.face_id(face_index)) else { return Ok(None) };
        let (mut budget, stop) = work();
        match scx_bodyq::face_point_clear_of_edges(body, face, xp(near), reach, &mut budget, &stop) {
            Ok(found) => Ok(found.map(sp)),
            // The argument errors solidcore's query gave as `Error::Argument`: no face of that
            // index, a point that is not finite, a reach that is not finite and positive.
            Err(scx_bodyq::BodyqError::Refused(
                scx_bodyq::BodyqRefusal::NoEntity { .. } | scx_bodyq::BodyqRefusal::NotFinite | scx_bodyq::BodyqRefusal::BadOption { name: "reach" },
            )) => Ok(None),
            Err(e) => Err(bodyq_error("face point clear of edges", e)),
        }
    }

    /// A point on face `face` inside its trims, off its boundary (main's `point_inside_face`), for
    /// a pick that must fall in the face's own region (a profile drawn from the face): scx's
    /// internal point of the face (`scx_brep::Face::inner_point`, the pin's
    /// `CalculateAnInternalPoint`). A mesh body's face is a facet of its display mesh, in this
    /// body's frame, so a placed copy answers placed: the centroid of the facet's largest
    /// triangle, as main's `solidcore_tess::facet_inside`.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for a face the body does not have or a facet with no triangle;
    /// [`KernelError::Failed`] for a face scx places no inside point in.
    pub fn point_inside_face(&self, face: usize) -> Result<Vec3> {
        if let Some(m) = &self.mesh {
            let facet = u32::try_from(face).map_err(|_| KernelError::Invalid("a point inside a face: no such facet".into()))?;
            let mesh = m.to_mesh();
            let area = |[a, b, c]: &[Vec3; 3]| (*b - *a).cross(*c - *a).len();
            return mesh
                .triangles
                .iter()
                .zip(&mesh.tri_face)
                .filter(|(_, tf)| **tf == facet)
                .filter_map(|(t, _)| mesh.tri(t))
                .max_by(|x, y| area(x).total_cmp(&area(y)))
                .map(|[a, b, c]| (a + b + c) / 3.0)
                .ok_or_else(|| KernelError::Invalid("a point inside a face: the facet has no triangle".into()));
        }
        let id = self.face_id(face)?;
        let f = self.scx()?.face(id).ok_or_else(|| KernelError::Invalid("a point inside a face: no such face".into()))?;
        f.inner_point().map(sp).ok_or_else(|| KernelError::Failed("a point inside a face: scx places no point inside it".into()))
    }

    /// The distance from `p` to `q` across the surface at `foot` (`p`'s foot on it).
    #[must_use]
    pub fn distance_across_surface(p: Vec3, foot: Vec3, q: Vec3) -> f64 {
        scx_bodyq::distance_across_surface(xp(p), xp(foot), xp(q))
    }

    /// Face `face_index`'s level along `direction` from `origin`, when it is a plane square to it.
    pub fn face_square_level(&self, face_index: usize, direction: Vec3, origin: Vec3) -> Result<Option<solidcraft_kernel_api::SquareFaceLevel>> {
        let (Ok(body), Ok(face)) = (self.scx(), self.face_id(face_index)) else { return Ok(None) };
        let (mut budget, stop) = work();
        match scx_bodyq::face_square_level(body, face, xv(direction), xp(origin), &mut budget, &stop) {
            Ok(found) => Ok(found.map(|f| solidcraft_kernel_api::SquareFaceLevel { level: f.level, tolerance: f.tolerance })),
            Err(scx_bodyq::BodyqError::Refused(_)) => Ok(None),
            Err(e) => Err(bodyq_error("face square level", e)),
        }
    }

    /// The range of angles face `face_index`'s outward normal makes with `direction`.
    pub fn face_normal_angle_interval(&self, face_index: usize, direction: Vec3) -> Result<Option<[f64; 2]>> {
        let (Ok(body), Ok(face)) = (self.scx(), self.face_id(face_index)) else { return Ok(None) };
        let (mut budget, stop) = work();
        match scx_bodyq::face_normal_angle(body, face, xv(direction), &mut budget, &stop) {
            Ok(interval) => Ok(interval),
            // A sheet's face has air on both sides, which scx refuses: read it against the
            // face's own normal.
            Err(scx_bodyq::BodyqError::Refused(_)) if !body.regions().any(|r| r.is_solid()) => {
                let Some(f) = body.face(face) else { return Ok(None) };
                let Some(uv) = f.uv_box() else { return Ok(None) };
                let mut outside = |cell| f.side_of_cell(cell) == Some(scx_brep::UvSide::Outside);
                f.surface()
                    .normal_angle_over(uv, xv(direction), &mut outside, &mut budget, &stop)
                    .map_err(|e| KernelError::Failed(format!("face normal angle: {e:?}")))
            }
            Err(scx_bodyq::BodyqError::Refused(_)) => Ok(None),
            Err(e) => Err(bodyq_error("face normal angle", e)),
        }
    }

    /// The walls between faces `faces` (each paired with any of `any_of`) read point by point,
    /// with how each pair's thickness is known (main's freeform wall reading for Midsurface,
    /// `query::offset_wall`). scx has no reading of an offset wall between freeform faces yet.
    ///
    /// # Errors
    /// Unported (`Gap::Queries`).
    pub fn offset_walls(
        &self,
        faces: &[usize],
        any_of: &[usize],
        limits: &solidcraft_kernel_api::WallLimits,
    ) -> Result<Vec<solidcraft_kernel_api::OffsetWall>> {
        let _ = (faces, any_of, limits);
        Err(KernelError::from(crate::scx::gaps::unported(crate::scx::gaps::Gap::Queries, "the offset walls between freeform faces (Midsurface)")))
    }

    /// Whether `points` lie in the wall between faces `faces` of `thickness`, within `slack`
    /// (main's freeform pair rims). scx proves this for flat, drafted and round walls
    /// (`scx_bodyq::wall_holds`), not between freeform faces.
    ///
    /// # Errors
    /// Unported (`Gap::Queries`).
    pub fn offset_wall_holds(&self, faces: [usize; 2], thickness: f64, points: &[[f64; 3]], slack: f64) -> Result<bool> {
        let _ = (faces, thickness, points, slack);
        Err(KernelError::from(crate::scx::gaps::unported(
            crate::scx::gaps::Gap::Queries,
            "whether points lie in the wall between two freeform faces",
        )))
    }

    /// A proved bound on how far face `sheet_face` of `sheet` lies from face `face`'s exact offset
    /// by `depth`, `None` where not proved within `budget` (main's Midsurface check).
    ///
    /// # Errors
    /// Unported (`Gap::Queries`).
    pub fn offset_sheet_bound(&self, face: usize, sheet: &Body, sheet_face: usize, depth: f64, budget: f64) -> Result<Option<f64>> {
        let _ = (face, sheet, sheet_face, depth, budget);
        Err(KernelError::from(crate::scx::gaps::unported(
            crate::scx::gaps::Gap::Queries,
            "a proved bound of a sheet face from a face's exact offset",
        )))
    }

    /// The whole analytic surface halfway through a sphere, cone or torus wall of `thickness`
    /// from face `face` towards `inside`, and a point halfway across (main's Midsurface of round
    /// walls); `None` for other faces.
    ///
    /// # Errors
    /// Unported (`Gap::Queries`).
    pub fn offset_mid_surface(&self, face: usize, span: &[usize], inside: [f64; 3], thickness: f64) -> Result<Option<(Body, [f64; 3])>> {
        let _ = (face, span, inside, thickness);
        Err(KernelError::from(crate::scx::gaps::unported(crate::scx::gaps::Gap::Queries, "the halfway surface of a sphere, cone or torus wall")))
    }

    /// [`Body::face_normal_angle_interval`], for a caller that needs a face on a round that runs
    /// a whole turn (a ring torus) bounded too (main's overhang report, #31821). scx's interval
    /// already is: it is proved over the face's normal cones piece by piece, so a whole tube or
    /// ring is bounded where the pin's one cone over the face (which main's own entry tightened
    /// by the face's heights over the torus's major circle) proved nothing. The same answer.
    ///
    /// # Errors
    /// As [`Body::face_normal_angle_interval`].
    pub fn face_normal_angle_interval_on_rounds(&self, face_index: usize, direction: Vec3) -> Result<Option<[f64; 2]>> {
        self.face_normal_angle_interval(face_index, direction)
    }

    /// Read the surface and trims of face `face` while holding the body once (scx-bodyq's
    /// `trimmed_face`): inside `measure`, the supplied face answers without reentering the
    /// kernel. `None` for a mesh body, a face past the body's, and a face with material on both
    /// sides (no outward use).
    pub fn with_trimmed_face<R>(&self, face: usize, measure: impl FnOnce(&mut dyn solidcraft_kernel_api::TrimmedFace) -> R) -> Result<Option<R>> {
        let (Ok(body), Ok(id)) = (self.scx(), self.face_id(face)) else { return Ok(None) };
        let trimmed = match scx_bodyq::trimmed_face(body, id) {
            Ok(t) => t,
            Err(scx_bodyq::BodyqError::Refused(_)) => return Ok(None),
            Err(e) => return Err(bodyq_error("trimmed face", e)),
        };
        let (budget, stop) = work();
        Ok(Some(measure(&mut TrimmedFace { face: trimmed, budget, stop })))
    }

    /// Every face the ray from `origin` along `direction` crosses, nearest first.
    pub fn face_hits_by_ray(&self, origin: [f64; 3], direction: [f64; 3]) -> Result<Vec<solidcraft_kernel_api::FaceHit>> {
        let finite = origin.iter().chain(&direction).all(|v| v.is_finite());
        if !finite || direction.iter().all(|v| *v == 0.0) {
            return Err(KernelError::Invalid("faces along a ray: the ray is not a finite point and direction".into()));
        }
        let hits = self.face_picks(Vec3::from(origin), Vec3::from(direction))?;
        hits.into_iter()
            .map(|(f, at, depth)| {
                let face = self.face_index(f).ok_or_else(|| KernelError::Internal("a ray met a face the body does not have".into()))?;
                Ok(solidcraft_kernel_api::FaceHit { face, point: [at.x, at.y, at.z], distance: depth, enters: None })
            })
            .collect()
    }

    /// This body asked many questions in a row, each as the body's own call answers it: scx keeps
    /// what a body's queries set up with the body itself.
    pub fn queries(&self) -> Box<dyn BodyQueries + '_> {
        struct Queries<'a>(&'a Body);
        impl BodyQueries for Queries<'_> {
            fn face_hits_by_ray(&mut self, origin: [f64; 3], direction: [f64; 3]) -> Result<Vec<solidcraft_kernel_api::FaceHit>> {
                self.0.face_hits_by_ray(origin, direction)
            }

            fn classify_point(&mut self, point: Vec3) -> Result<PointClass> {
                self.0.classify_point(point)
            }
        }
        Box::new(Queries(self))
    }

    /// A display-mesh pick on face `face` refined onto the exact face (behaviour decision 58):
    /// `seed` is where the ray from `origin` along `direction` met the face's mesh. The answer is
    /// where that line meets the exact face nearest the seed (`scx_bodyq::face_line_hits`, within
    /// the face's trim), else the face's point nearest the seed (`scx_bodyq::closest_to_point`),
    /// as `(depth along the ray from origin, point)`. `None` for a mesh body; an error when scx
    /// does not settle the read, so the caller keeps the mesh hit and never a guessed point.
    pub fn refined_face_pick(&self, face: usize, origin: [f64; 3], direction: [f64; 3], seed: [f64; 3]) -> Result<Option<(f64, [f64; 3])>> {
        if self.is_mesh() {
            return Ok(None);
        }
        let body = self.scx()?;
        let f = self.face_id(face)?;
        let d = Vec3::from(direction).normalized().ok_or_else(|| KernelError::Invalid("a refined pick: the ray has no direction".into()))?;
        let (o, s) = (Vec3::from(origin), Vec3::from(seed));
        if !o.is_finite() || !s.is_finite() {
            return Err(KernelError::Invalid("a refined pick: the ray or its mesh hit is not finite".into()));
        }
        let depth = |p: Vec3| (p - o).dot(d);
        let (mut budget, stop) = work();
        let hits = scx_bodyq::face_line_hits(body, f, xp(s), xv(d), &mut budget, &stop).map_err(|e| bodyq_error("a refined pick", e))?;
        if let Some(h) = hits.iter().min_by(|a, b| a.t.abs().total_cmp(&b.t.abs())) {
            let p = Vec3::new(h.point.x, h.point.y, h.point.z);
            return Ok(Some((depth(p), [p.x, p.y, p.z])));
        }
        let near = scx_bodyq::closest_to_point(body, &[f], &[], xp(s), &mut budget, &stop).map_err(|e| bodyq_error("a refined pick", e))?;
        Ok(near.map(|n| {
            let p = Vec3::new(n.point.x, n.point.y, n.point.z);
            (depth(p), [p.x, p.y, p.z])
        }))
    }

    /// Face `face`'s outward normal when it is flat (`scx_bodyq::face_plane_normal`).
    pub fn face_plane_normal(&self, face: usize) -> Result<Option<solidcraft_kernel_api::UnitNormal>> {
        let body = self.scx()?;
        let (mut budget, stop) = work();
        let n = match scx_bodyq::face_plane_normal(body, self.face_id(face)?, &mut budget, &stop) {
            // Solid on both sides (a partition): neither way is out of the material.
            Err(scx_bodyq::BodyqError::Refused(scx_bodyq::BodyqRefusal::NoMaterialSide { .. })) => None,
            n => n.map_err(|e| bodyq_error("flat face normal", e))?,
        };
        // Rounded once from the exact normal: within a few ulps of it.
        Ok(n.map(|n| solidcraft_kernel_api::UnitNormal { value: [n.x, n.y, n.z], bound: 1e-12 }))
    }

    /// The edges round the rim of `faces` (`scx_bodyq::rim_edges`), by index. An edge collapsed to
    /// a point (a ball's pole) has no index and is none of them.
    pub fn rim_edges(&self, faces: &[usize]) -> Result<Vec<usize>> {
        let body = self.scx()?;
        let faces = faces.iter().map(|&f| self.face_id(f)).collect::<Result<Vec<_>>>()?;
        let edges = scx_bodyq::rim_edges(body, &faces).map_err(|e| bodyq_error("rim edges", e))?;
        let collapsed = |e: &EdgeId| body.edge(*e).is_some_and(|e| matches!(e.shape(), EdgeShape::Collapsed));
        let drawn = edges.into_iter().filter(|e| !collapsed(e));
        drawn.map(|e| self.edge_index(e).ok_or_else(|| KernelError::Internal("a rim edge the body does not have".into()))).collect()
    }

    /// How far face `face` strays from straight along `direction` (`scx_bodyq::face_straying`).
    pub fn face_straying(&self, face: usize, direction: [f64; 3]) -> Result<Option<f64>> {
        let body = self.scx()?;
        let f = self.face_id(face)?;
        crate::scx::with_cx(|cx| scx_bodyq::face_straying(body, f, XVec3::new(direction[0], direction[1], direction[2]), cx))
            .map_err(|e| bodyq_error("face straying", e))
    }

    /// The slope of face `face`'s band about a plane within `zone`, when it runs along one
    /// (`scx_bodyq::face_run`).
    pub fn face_plane_band(&self, face: usize, zone: f64) -> Result<Option<f64>> {
        let body = self.scx()?;
        let f = self.face_id(face)?;
        match crate::scx::with_cx(|cx| scx_bodyq::face_run(body, f, Length::from_mm(zone), cx)).map_err(|e| bodyq_error("face plane band", e))? {
            scx_bodyq::FaceRun::Plane { slope, .. } => Ok(Some(slope)),
            _ => Ok(None),
        }
    }

    /// The direction from edge `edge` into face `face` (`scx_bodyq::edge_inward`).
    pub fn edge_inward(&self, edge: usize, face: usize) -> Result<[f64; 3]> {
        let body = self.scx()?;
        let (e, f) = (self.edge_id(edge)?, self.face_id(face)?);
        let d = crate::scx::with_cx(|cx| scx_bodyq::edge_inward(body, e, f, cx)).map_err(|e| bodyq_error("direction into a face", e))?;
        Ok([d.x, d.y, d.z])
    }

    /// Every seam between two faces with its largest normal angle and curvature jump
    /// (`scx_bodyq::continuity`, at scx's own stations: `stations` is not read).
    pub fn seam_extremes(&self, stations: usize) -> Result<SeamExtremes> {
        const WHAT: &str = "seam continuity";
        // scx proves each order along the whole edge; the stations are only checked, as the
        // callers' contract has it (the two ends and the middle at least).
        if !(crate::continuity::MIN_SAMPLES..=crate::continuity::MAX_SAMPLES).contains(&stations) {
            return Err(KernelError::Invalid(format!(
                "{WHAT}: {stations} stations; {}…{} take the two ends and the middle",
                crate::continuity::MIN_SAMPLES,
                crate::continuity::MAX_SAMPLES
            )));
        }
        let body = self.scx()?;
        if body.edges().len() > crate::continuity::MAX_EDGES {
            return Err(KernelError::TooLarge(format!("{WHAT}: the body has more than {} edges", crate::continuity::MAX_EDGES).into()));
        }
        let tol = crate::ContinuityTolerances::default().to_scx();
        let topology = self.topology();
        let mut out = SeamExtremes { seams: Vec::new(), unmeasured: Vec::new() };
        let (mut budget, stop) = work();
        for (index, edge) in crate::scx::edges_of(body).enumerate() {
            if topology.edge_faces(index).len() != 2 {
                continue;
            }
            let c = match scx_bodyq::continuity(body, edge.id(), &tol, &mut budget, &stop) {
                Ok(c) => c,
                Err(scx_bodyq::BodyqError::Cancelled) => return Err(KernelError::Stopped(format!("{WHAT}: stopped"))),
                Err(_) => {
                    out.unmeasured.push(index);
                    continue;
                }
            };
            let [_, g1, g2, ..] = c.measured;
            let (angle, jump) = (g1.bracket.hi, g2.bracket.hi);
            if !angle.is_finite() || !jump.is_finite() {
                out.unmeasured.push(index);
                continue;
            }
            let kink_proved = matches!(c.limit, Some(scx_bodyq::Limit::Refuted { order: scx_bodyq::Order::G0 | scx_bodyq::Order::G1, .. }));
            out.seams.push(SeamExtreme {
                edge: index,
                normal_angle_deg: angle.to_degrees(),
                curvature_jump_per_mm: jump,
                // a value that is not a number fails
                smooth_at_stations: angle <= tol.angle && jump <= tol.curvature,
                kink_proved,
            });
        }
        Ok(out)
    }

    /// The body's straight edges (`scx_bodyq::side_edges`).
    pub fn side_edges(&self, tol: f64) -> Result<SideEdges> {
        let body = self.scx()?;
        crate::scx::with_cx(|cx| scx_bodyq::side_edges(body, Length::from_mm(tol), cx)).map_err(|e| bodyq_error("straight edges", e))
    }

    /// This body's circular edges between a planar face and a cylinder about the circle's axis
    /// (`scx_bodyq::side_arcs`), for [`scx_bodyq::flush_arcs`].
    pub fn side_arcs(&self, tol: f64) -> Result<Vec<scx_bodyq::SideArc>> {
        let body = self.scx()?;
        scx_bodyq::side_arcs(body, Length::from_mm(tol)).map_err(|e| bodyq_error("circular edges", e))
    }

    /// Which of another body's straight `edges` lie on this body's faces within `reach`
    /// (`scx_bodyq::edges_on_faces`).
    pub fn edges_on_faces(&self, edges: &SideEdges, reach: f64, tol: f64) -> Result<Vec<EdgeOnFace>> {
        let body = self.scx()?;
        crate::scx::with_cx(|cx| scx_bodyq::edges_on_faces(body, edges, Length::from_mm(reach), Length::from_mm(tol), cx))
            .map_err(|e| bodyq_error("edges on faces", e))
    }

    /// The stretches of `run` open to `air` (`scx_bodyq::open_stretches`).
    pub fn open_stretches(&self, run: [[f64; 3]; 2], gap: [f64; 2], air: [f64; 3], tol: f64) -> Result<Vec<OpenStretch>> {
        let body = self.scx()?;
        let run = run.map(|p| Point3::new(p[0], p[1], p[2]));
        crate::scx::with_cx(|cx| scx_bodyq::open_stretches(body, run, gap, XVec3::new(air[0], air[1], air[2]), Length::from_mm(tol), cx))
            .map_err(|e| bodyq_error("open stretches", e))
    }

    /// The point of `faces` and `edges` nearest `p` (`scx_bodyq::closest_to_point`).
    pub fn closest_to_point(&self, faces: &[usize], edges: &[usize], p: [f64; 3]) -> Result<Option<solidcraft_kernel_api::MembersClosest>> {
        let body = self.scx()?;
        let faces = faces.iter().map(|&f| self.face_id(f)).collect::<Result<Vec<_>>>()?;
        let edges = edges.iter().map(|&e| self.edge_id(e)).collect::<Result<Vec<_>>>()?;
        let (mut budget, stop) = work();
        let near = scx_bodyq::closest_to_point(body, &faces, &edges, Point3::new(p[0], p[1], p[2]), &mut budget, &stop)
            .map_err(|e| bodyq_error("closest to a point", e))?;
        Ok(near.map(|n| solidcraft_kernel_api::MembersClosest { distance: n.distance.mm(), from: p, to: [n.point.x, n.point.y, n.point.z] }))
    }

    /// [`Body::closest_to_point`] of each of `points` against faces `faces`, in order, in one call
    /// (main's #32523 `closest_to_points`, for Forms Pull): each point is one
    /// `scx_bodyq::closest_to_point` query under its own work budget. `None` for a point the query
    /// finds no point for or fails on alone. Stops with the work over this thread: a stop is the
    /// call's error, never a point's `None`.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for an index past the faces or a point that is not finite;
    /// [`KernelError::Stopped`] when the work over this thread stops; the body's own errors (a mesh
    /// body has no exact faces).
    pub fn closest_to_points(&self, faces: &[usize], points: &[[f64; 3]]) -> Result<Vec<Option<solidcraft_kernel_api::MembersClosest>>> {
        const WHAT: &str = "closest to points";
        let stopped = || KernelError::Stopped(format!("{WHAT} cancelled"));
        let is_stopped = || crate::stop::current().is_some_and(|s| s.is_stopped());
        if points.iter().flatten().any(|c| !c.is_finite()) {
            return Err(KernelError::Invalid(format!("{WHAT}: a point is not finite")));
        }
        let body = self.scx()?;
        let faces = faces.iter().map(|&f| self.face_id(f)).collect::<Result<Vec<_>>>()?;
        let mut found = Vec::with_capacity(points.len());
        for p in points {
            if is_stopped() {
                return Err(stopped());
            }
            let near = {
                let (mut budget, stop) = (crate::scx::budget(), crate::scx::call_stop());
                scx_bodyq::closest_to_point(body, &faces, &[], Point3::new(p[0], p[1], p[2]), &mut budget, &stop)
            };
            match near {
                Ok(near) => found.push(near.map(|n| solidcraft_kernel_api::MembersClosest {
                    distance: n.distance.mm(),
                    from: *p,
                    to: [n.point.x, n.point.y, n.point.z],
                })),
                Err(_) if is_stopped() => return Err(stopped()),
                Err(scx_bodyq::BodyqError::Refused(r)) => return Err(KernelError::Invalid(format!("{WHAT}: {r:?}"))),
                Err(_) => found.push(None),
            }
        }
        if is_stopped() {
            return Err(stopped());
        }
        Ok(found)
    }

    /// Whether the evaluated Form over `faces` of `cage` keeps an offset from this body, proved for
    /// every point of it or not at all (`scx_forms_clearance::clearance`). `looks` counts down the
    /// work that is left for all answers about one edit. Stops with the work over this thread.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for a cage, faces or distances scx refuses;
    /// [`KernelError::Stopped`] when the work over this thread stops; the body's own errors (a mesh
    /// body has no exact faces).
    pub fn form_clearance(&self, cage: &FormCage, faces: &[usize], want: Want, looks: &mut usize) -> Result<Clearance> {
        use scx_forms_clearance as scx;
        let (cage, error) = cage.placed();
        let found = scx::clearance(self.scx()?, (&cage, error), faces, scx_want(want), looks, &crate::scx::call_stop())
            .map_err(|e| clearance_error("Form clearance", e))?;
        let answer = match found.answer {
            scx::Answer::Kept => Answer::Kept,
            scx::Answer::Broken => Answer::Broken,
            scx::Answer::Unproven(why) => Answer::Unproven(match why {
                scx::Why::WorkLimit => Why::WorkLimit,
                scx::Why::TargetSurface => Why::TargetSurface,
                scx::Why::TargetTolerance => Why::TargetTolerance,
                scx::Why::Side => Why::Side,
                scx::Why::Sheet => Why::Sheet,
            }),
        };
        Ok(Clearance { answer, least: found.least.map(|(distance, p)| (distance, Vec3::new(p.x, p.y, p.z))) })
    }

    /// The smallest raises a search finds that bring the evaluated Form to an offset from this body
    /// (`scx_forms_clearance::raise`): a guide, which only [`Body::form_clearance`] proves. Each
    /// raise names the control points it moves and how far each goes, in the body's space, a
    /// millimetre of it.
    ///
    /// # Errors
    /// As [`Body::form_clearance`], and for a raise of points the cage doesn't have.
    pub fn form_raises(
        &self,
        cage: &FormCage,
        faces: &[usize],
        want: Want,
        raises: &[Vec<(usize, Vec3)>],
        cap: f64,
        looks: &mut usize,
    ) -> Result<Raises> {
        let (cage, error) = cage.placed();
        let raises: Vec<Vec<_>> = raises.iter().map(|moves| moves.iter().map(|&(id, by)| (id, XVec3::new(by.x, by.y, by.z))).collect()).collect();
        let stop = crate::scx::call_stop();
        let found = scx_forms_clearance::raise(self.scx()?, (&cage, error), faces, scx_want(want), (&raises, cap), looks, &stop)
            .map_err(|e| clearance_error("Form raises", e))?;
        Ok(Raises { raises: found.raises, enough: found.enough, rounds: found.rounds })
    }

    /// The points of `faces` and `edges` and of `other`'s edge `edge` nearest each other.
    pub fn closest_to_edge_of(
        &self,
        faces: &[usize],
        edges: &[usize],
        other: &Body,
        edge: usize,
    ) -> Result<Option<solidcraft_kernel_api::MembersClosest>> {
        let body = self.scx()?;
        let faces = faces.iter().map(|&f| self.face_id(f)).collect::<Result<Vec<_>>>()?;
        let edges = edges.iter().map(|&e| self.edge_id(e)).collect::<Result<Vec<_>>>()?;
        if faces.is_empty() && edges.is_empty() {
            return Ok(None);
        }
        let probe = other.scx()?;
        let id = other.edge_id(edge)?;
        let Some(scx_brep::EdgeShape::Curve { curve, interval }) = probe.edge(id).map(|e| e.shape()) else {
            return Err(KernelError::Invalid(format!("closest points: edge {edge} has no curve")));
        };
        let scale = || crate::distance::largest_coordinate(&[self, other]);
        let found = crate::distance::curve_closest(curve, *interval, body, &faces, &edges, self.size().max(other.size()), &scale)?.nearest;
        Ok(Some(solidcraft_kernel_api::MembersClosest {
            distance: found.distance,
            from: [found.from.x, found.from.y, found.from.z],
            to: [found.to.x, found.to.y, found.to.z],
        }))
    }

    /// Where each point lies against the body ([`Body::classify_point`]).
    pub fn classify_points(&self, points: &[Vec3]) -> Result<Vec<PointClass>> {
        if let Some(m) = &self.mesh {
            if let Some(p) = points.iter().find(|p| !p.is_finite()) {
                return Err(KernelError::Invalid(format!("point classification: the point {p} is not finite")));
            }
            // One copy of the facets for the whole batch.
            let mesh = m.to_mesh();
            return Ok(points.iter().map(|&p| self.classify_in_mesh(&mesh, p)).collect());
        }
        points.iter().map(|&p| self.classify_point(p)).collect()
    }

    /// Whether the ray meets the body's exact box, grown by [`Body::ray_tolerance`].
    pub fn ray_meets_exact_bounds(&self, origin: Vec3, dir: Vec3) -> bool {
        self.ray_bounds_entry(origin, dir).is_some()
    }

    /// The largest of the body's tolerance and its edges' (mm): how far a hit may stand off the
    /// exact box.
    pub fn ray_tolerance(&self) -> f64 {
        *self.ray_tolerance.get_or_init(|| (0..self.edge_count()).filter_map(|e| self.edge_tolerance(e)).fold(self.tolerance(), f64::max))
    }

    /// The first face the ray from `origin` along `dir` meets, with the edge or vertex it passes
    /// through there.
    pub fn fire_ray(&self, origin: Vec3, dir: Vec3) -> Result<Option<RayPick>> {
        self.fire_rays(&[(origin, dir)]).pop().unwrap_or(Ok(None))
    }

    /// [`Body::fire_ray`] for each ray.
    pub fn fire_rays(&self, rays: &[(Vec3, Vec3)]) -> Vec<Result<Option<RayPick>>> {
        rays.iter().map(|&(origin, dir)| self.fire_one(origin, dir)).collect()
    }

    fn fire_one(&self, origin: Vec3, dir: Vec3) -> Result<Option<RayPick>> {
        let d = dir
            .normalized()
            .filter(|d| origin.is_finite() && d.is_finite())
            .ok_or_else(|| KernelError::Invalid(format!("ray: the origin {origin} and direction {dir} must be finite, the direction not zero")))?;
        if let Some(m) = &self.mesh {
            return Ok(crate::meshbody::mesh_ray(m, origin, d).map(|(t, normal)| RayPick {
                face: 0,
                edge: None,
                vertex: None,
                point: origin + d * t,
                normal,
                depth: t,
            }));
        }
        let Some((f, at, depth)) = self.face_picks(origin, d)?.into_iter().next() else { return Ok(None) };
        let body = self.scx()?;
        let face = self.face_index(f).ok_or_else(|| KernelError::Internal("ray: a face the body does not have".into()))?;
        let (mut budget, stop) = work();
        let normal = scx_bodyq::face_normal_at(body, f, at, &mut budget, &stop)
            .map_err(|e| bodyq_error("ray", e))?
            .map(sv)
            .ok_or_else(|| KernelError::Failed("ray: no outward normal of the face it meets".into()))?;
        // The edge or vertex the ray passes through where it meets the face.
        let zone = body.resolution().zone();
        let through = |want: EntityKind| -> Option<Entity> {
            let (mut budget, stop) = work();
            scx_bodyq::pick(body, xp(origin), xv(d), want, zone, &mut budget, &stop)
                .ok()?
                .into_iter()
                .filter(|p| p.distance <= zone.mm() && (p.depth - depth).abs() <= zone.mm() * 4.0)
                .min_by(|a, b| a.distance.total_cmp(&b.distance))
                .map(|p| p.entity)
        };
        let vertex = match through(EntityKind::Vertex) {
            Some(Entity::Vertex(v)) => self.vertex_index(v),
            _ => None,
        };
        let edge = match through(EntityKind::Edge) {
            Some(Entity::Edge(e)) => self.edge_index(e),
            _ => None,
        };
        Ok(Some(RayPick { face, edge, vertex, point: sp(at), normal, depth }))
    }

    /// The distance along the ray to where it enters the body's exact box grown by
    /// [`Body::ray_tolerance`] (0 from inside it, or when the box is not known); `None` when
    /// the ray misses it.
    pub fn ray_bounds_entry(&self, origin: Vec3, dir: Vec3) -> Option<f64> {
        let Ok(bb) = self.exact_bounds() else { return Some(0.0) };
        if bb.is_empty() {
            return Some(0.0);
        }
        let grow = self.ray_tolerance();
        // In mm along the ray, as a hit's depth is: the direction made unit first (a zero one
        // is left to the firing to refuse).
        let dir = dir.normalized().unwrap_or(dir);
        let (o, d) = ([origin.x, origin.y, origin.z], [dir.x, dir.y, dir.z]);
        let (lo, hi) = ([bb.min.x - grow, bb.min.y - grow, bb.min.z - grow], [bb.max.x + grow, bb.max.y + grow, bb.max.z + grow]);
        let (mut enter, mut leave) = (f64::NEG_INFINITY, f64::INFINITY);
        for k in 0..3 {
            if d[k] == 0.0 {
                if o[k] < lo[k] || o[k] > hi[k] {
                    return None;
                }
                continue;
            }
            let (a, b) = ((lo[k] - o[k]) / d[k], (hi[k] - o[k]) / d[k]);
            enter = enter.max(a.min(b));
            leave = leave.min(a.max(b));
        }
        (leave >= enter.max(0.0)).then_some(enter.max(0.0))
    }

    /// The first point where the ray from `origin` along `dir` meets the body, and its distance.
    pub fn ray_meeting(&self, origin: Vec3, dir: Vec3) -> Result<Option<(Vec3, f64)>> {
        let d = dir
            .normalized()
            .filter(|_| origin.is_finite())
            .ok_or_else(|| KernelError::Invalid(format!("ray: the origin {origin} and direction {dir} must be finite, the direction not zero")))?;
        if let Some(m) = &self.mesh {
            return Ok(crate::meshbody::mesh_ray(m, origin, d).map(|(t, _)| (origin + d * t, t)));
        }
        Ok(self.face_picks(origin, d)?.into_iter().next().map(|(_, at, depth)| (sp(at), depth)))
    }

    /// How many faces (1 for a mesh body).
    pub fn face_count(&self) -> usize {
        if self.mesh.is_some() { 1 } else { self.ids().map_or(0, |ids| ids.faces.len()) }
    }

    /// How many edges.
    pub fn edge_count(&self) -> usize {
        self.ids().map_or(0, |ids| ids.edges.len())
    }

    /// How many vertices.
    pub fn vertex_count(&self) -> usize {
        self.ids().map_or(0, |ids| ids.vertices.len())
    }

    /// What is wrong with the body, in words: an open shell, faces that do not mesh, a volume
    /// that is not positive. Empty for a sound body.
    pub fn validity(&self) -> Vec<String> {
        if let Some(m) = &self.mesh {
            return if m.closed { Vec::new() } else { vec!["the mesh is not closed".into()] };
        }
        let mut out = Vec::new();
        if let Ok(body) = self.scx() {
            for (i, shell) in body.shells().enumerate() {
                // A face with this shell on both sides: a sheet, open.
                if shell.faces().any(|(f, _)| f.record().sides[0] == f.record().sides[1]) {
                    out.push(format!("shell {i} is open, not closed"));
                }
            }
        }
        let closed = out.is_empty();
        // A plan that cannot be made is named, its error said; one that leaves faces out says
        // how many ([`Body::unmeshed_faces`]).
        match self.unmeshed_faces_or_why() {
            Ok(0) => {}
            Ok(missing) => out.push(format!("{missing} face(s) don't mesh")),
            Err(e) => out.push(format!("the body does not mesh: {e}")),
        }
        match self.validated_volume() {
            Ok(volume) if volume.is_finite() && volume > 0.0 => {}
            // A closed surface, no material on any side, holds no volume by what it is, whichever
            // way its faces look (#35179).
            Ok(_) if closed && self.material_region_count() == 0 && self.shell_count() > 0 => {}
            Ok(volume) => out.push(format!("volume {volume}")),
            Err(e) => out.push(format!("no measure: {e}")),
        }
        out
    }

    /// Whether a shell of the body's faces is closed: some face has another region behind it than
    /// in front. An open sheet lies in one region (main's `open_face_shells` counts those). False
    /// for a mesh body.
    pub fn has_closed_shell(&self) -> bool {
        let region = |f: scx_brep::Face<'_>, side| f.shell(side).region().id();
        self.scx().is_ok_and(|b| b.faces().any(|f| region(f, scx_brep::FaceSide::Front) != region(f, scx_brep::FaceSide::Back)))
    }

    /// How many shells of faces (1 for a mesh body).
    pub fn shell_count(&self) -> usize {
        if self.mesh.is_some() { 1 } else { self.topology().face_shell_count() }
    }

    /// The body's lumps, each a body of its own (`Brep::part`); the body itself when it has one.
    pub fn lumps(&self) -> Result<Vec<Body>> {
        let _span = solidcraft_profile::span("kernel", "lumps");
        if self.is_mesh() || self.material_region_count() < 2 {
            return Ok(vec![self.clone()]);
        }
        let regions = self.material_region_count();
        self.parts(&(0..regions).map(|k| vec![k]).collect::<Vec<_>>())
    }

    /// Each face against the faces of the body's other solids, in face order (main's #41893): a
    /// body of several solids that touch, as a STEP file's stacked blocks, has faces that lie on
    /// each other there, where a point names either. Which do is scx's own answer, over their whole
    /// overlap (`scx_bodyq::flush_contact`); a pair it leaves open is told by the points tried.
    /// `None` where a face lies between two solids or bounds none.
    ///
    /// # Errors
    /// A mesh body; scx's errors; a face of which some part is clear of the other solids, where no
    /// point tried is.
    pub fn touching_faces(&self) -> Result<Option<Vec<solidcraft_kernel_api::TouchingFace>>> {
        use solidcraft_kernel_api::TouchingFace;
        const WHAT: &str = "faces of touching solids";
        self.require_brep(WHAT)?;
        let count = self.face_count();
        let mut solid: Vec<Option<usize>> = vec![None; count];
        for (k, faces) in self.lump_faces().unwrap_or_default().iter().enumerate() {
            for &f in faces {
                match solid.get_mut(f) {
                    Some(of @ None) => *of = Some(k),
                    _ => return Ok(None),
                }
            }
        }
        if solid.contains(&None) {
            return Ok(None);
        }
        let lumps = self.lumps()?;
        // For each face, the area other solids' faces cover, and the faces that may lie on it.
        let (mut covered, mut open) = (vec![0.0f64; count], vec![Vec::<usize>::new(); count]);
        let index = |f: FaceId| self.face_index(f).ok_or_else(|| KernelError::Internal(format!("{WHAT}: a face the body does not have")));
        for [i, j] in crate::ops::overlapping_piece_pairs(&lumps) {
            let (Some(a), Some(b)) = (lumps.get(i), lumps.get(j)) else { continue };
            let (mut budget, stop) = work();
            // A part keeps its faces' ids.
            let met = scx_bodyq::flush_contact(a.scx()?, b.scx()?, &mut budget, &stop).map_err(|e| bodyq_error(WHAT, e))?;
            for flush in &met.flush {
                for f in [index(flush.a)?, index(flush.b)?] {
                    if let Some(c) = covered.get_mut(f) {
                        *c += flush.area;
                    }
                }
            }
            for pair in &met.unsettled {
                let (f, g) = (index(pair.a)?, index(pair.b)?);
                for (f, g) in [(f, g), (g, f)] {
                    if let Some(near) = open.get_mut(f) {
                        near.push(g);
                    }
                }
            }
        }
        let tol = self.tolerance();
        let mut mesh = None;
        let mut out = Vec::with_capacity(count);
        for face in 0..count {
            let inside = self.point_inside_face(face).ok();
            let (area, may) = (covered.get(face).copied().unwrap_or(0.0), open.get(face).map(Vec::as_slice).unwrap_or_default());
            if area <= 0.0 && may.is_empty() {
                let point = inside.map(|p| [p.x, p.y, p.z]);
                out.push(TouchingFace { free: point, point, touched: false });
                continue;
            }
            if mesh.is_none() {
                mesh = Some(self.mesh(&display_tolerance(self.size()))?);
            }
            let tried = mesh.as_ref().map(|m| points_across(m, face)).unwrap_or_default();
            let (mut free, mut point, mut touched) = (None, None, area > 0.0);
            for p in inside.into_iter().chain(tried) {
                if crate::watch::cancelled() {
                    return Err(crate::watch::cancelled_error(WHAT));
                }
                // The exact point of the face there: a mesh point of a curved face lies off it.
                let Some(near) = self.closest_to_point(&[face], &[], [p.x, p.y, p.z])? else { continue };
                let on = Vec3::new(near.to[0], near.to[1], near.to[2]);
                let other = |g: usize| solid.get(g) != solid.get(face);
                let there: Vec<usize> = self.faces_within(on, tol)?.into_iter().map(|(g, _)| g).filter(|&g| other(g)).collect();
                point = point.or(Some(near.to));
                if there.is_empty() {
                    free = Some(near.to);
                } else if !touched && there.iter().any(|g| may.contains(g)) {
                    let normal = self.face_normal_at(face, on)?;
                    for &g in there.iter().filter(|g| may.contains(g)) {
                        let facing = normal.zip(self.face_normal_at(g, on)?);
                        touched |= facing.is_some_and(|(m, n)| m.dot(n) < 0.0 && m.cross(n).len() < 1e-2);
                    }
                }
                if free.is_some() && (touched || may.is_empty()) {
                    break;
                }
            }
            if free.is_none() && may.is_empty() && self.face_area(face)?.is_some_and(|whole| area < whole * (1.0 - 1e-6)) {
                return Err(KernelError::Failed(format!(
                    "{WHAT}: part of face {} is clear of the solid beside it, but no point of that part was found",
                    solidcraft_values::numbering::shown(face)
                )));
            }
            out.push(TouchingFace { free, point: free.or(point), touched });
        }
        Ok(Some(out))
    }

    /// How the body's lumps meet (`Brep::region_contacts`).
    pub fn region_contacts(&self) -> Result<Vec<scx_brep::RegionContact>> {
        if self.is_mesh() {
            return Ok(Vec::new());
        }
        Ok(self.scx()?.region_contacts())
    }

    /// How the body's lumps meet, each pair by the lumps' positions among them (the order
    /// [`Body::parts`] takes) and the most they share; a contact of a region that is not a lump
    /// is left out. None for a mesh body.
    pub fn lump_contacts(&self) -> Result<Vec<([usize; 2], scx_brep::Contact)>> {
        if self.is_mesh() {
            return Ok(Vec::new());
        }
        let b = self.scx()?;
        let lumps: Vec<scx_brep::RegionId> = b.lumps().collect();
        let at = |r: scx_brep::RegionId| lumps.iter().position(|&l| l == r);
        Ok(b.region_contacts().into_iter().filter_map(|c| Some(([at(c.regions[0])?, at(c.regions[1])?], c.contact))).collect())
    }

    /// The faces (indices) of each of the body's lumps, in the order [`Body::parts`] takes them,
    /// shell after shell; `None` for a mesh body.
    pub fn lump_faces(&self) -> Option<Vec<Vec<usize>>> {
        let b = self.scx().ok()?;
        let faces = |r: scx_brep::RegionId| -> Vec<usize> {
            b.region(r).map_or_else(Vec::new, |region| {
                region.shells().flat_map(|s| s.faces().filter_map(|(f, _)| self.face_index(f.id())).collect::<Vec<_>>()).collect()
            })
        };
        Some(b.lumps().map(faces).collect())
    }

    /// The bodies of `groups` of the body's lumps (each lump by its position among them), each
    /// with its history over this body.
    pub fn parts(&self, groups: &[Vec<usize>]) -> Result<Vec<Body>> {
        let held = self.scx_held()?;
        let body = held.brep();
        let regions: Vec<scx_brep::RegionId> = body.lumps().collect();
        let counts = [(self.face_count(), self.edge_count())];
        if self.face_sources.as_ref().is_some_and(|all| all.len() != self.face_count()) {
            return Err(KernelError::Invalid("lumps: face source table does not match the body".into()));
        }
        groups
            .iter()
            .map(|group| {
                let picked = group
                    .iter()
                    .map(|&k| regions.get(k).copied().ok_or_else(|| KernelError::Invalid(format!("no lump {k}"))))
                    .collect::<Result<Vec<_>>>()?;
                let doc = scx_brep::Document::default();
                let (part, _) = body.part(&picked, &doc).map_err(|e| KernelError::Failed(format!("lump: {e}")))?;
                // A part keeps its faces' and edges' ids.
                let history = crate::history::of_part(&part, &[(held.ids(), None)]);
                let sources = self.face_sources.as_ref().map(|all| {
                    std::sync::Arc::new(
                        part.faces().map(|f| held.ids().face_index(f.id()).and_then(|i| all.get(i).cloned().flatten())).collect::<Vec<_>>(),
                    )
                });
                let piece = Body::of_brep(part).with_face_sources(sources).inherit_regularization_protection(self);
                Ok(piece.with_checked_history(Some(history), &counts))
            })
            .collect()
    }

    /// Whether the body touches or overlaps `other` within two ten-thousandths of the larger,
    /// certified on their exact geometry (main's #32820, over scx's contact search): every
    /// material region of either is checked for containment in the other.
    ///
    /// # Errors
    /// [`KernelError::Stopped`] when the job is stopped and [`KernelError::ContactUndecided`]
    /// when the search proves neither answer.
    pub fn meets(&self, other: &Body) -> Result<bool> {
        self.require_brep("contact test")?;
        other.require_brep("contact test")?;
        let tol = contact_tolerance(self, other);
        let reach = 2.0 * tol;
        if exact_boxes_separate(self, other, reach, tol) {
            return Ok(false);
        }
        crate::distance::meets_within(self, other, reach)
    }

    /// The same certified contact query ([`Body::meets`]) for each tool, using the pair's own
    /// reach (main's #33048: whether bodies meet is decided from exact geometry).
    ///
    /// # Errors
    /// More than 1024 tools; [`Body::meets`]'s errors.
    pub fn meets_each(&self, others: &[Body]) -> Result<Vec<bool>> {
        if others.len() > 1024 {
            return Err(KernelError::Invalid("too many contact tools".into()));
        }
        others.iter().map(|other| self.meets(other)).collect()
    }
}

/// The chord of the meshes [`Body::meets`] tests `a` and `b` with: a ten-thousandth of the larger.
fn contact_tolerance(a: &Body, b: &Body) -> f64 {
    (a.size().max(b.size()) * 1e-4).max(1e-6)
}

/// Meshes kept at most at once by [`ContactMeshes`], in bytes.
const CONTACT_MESH_BYTES: usize = 256 << 20;

/// Contact tests ([`Body::meets`]) of many pairs among the same bodies, sharing their meshes:
/// each body is meshed once at each chord its pairs need, rather than once for every pair it is
/// in, and its mesh is let go after the last pair listed for it (main's #31598). The answers are
/// [`Body::meets`]'s: the meshes are the ones it makes. At most [`CONTACT_MESH_BYTES`] of meshes
/// are kept at once; past that, a mesh serves only the pairs testing with it at that moment.
pub struct ContactMeshes<'a> {
    bodies: Vec<&'a Body>,
    kept: std::sync::Mutex<ContactKept>,
}

/// The meshes a [`ContactMeshes`] keeps, by body position and chord bits.
#[derive(Default)]
struct ContactKept {
    slots: std::collections::HashMap<(usize, u64), ContactSlot>,
    bytes: usize,
}

/// One body's mesh at one chord: the listed pairs still to test with it, and the mesh once made.
#[derive(Default)]
struct ContactSlot {
    left: usize,
    mesh: std::sync::Arc<std::sync::OnceLock<Result<std::sync::Arc<Mesh>>>>,
    bytes: usize,
}

impl<'a> ContactMeshes<'a> {
    /// For the contact tests of `pairs`, positions in `bodies`.
    pub fn new(bodies: Vec<&'a Body>, pairs: &[(usize, usize)]) -> Self {
        let mut kept = ContactKept::default();
        for key in pairs.iter().filter_map(|&(i, j)| contact_keys(&bodies, i, j)).flatten() {
            kept.slots.entry(key).or_default().left += 1;
        }
        ContactMeshes { bodies, kept: std::sync::Mutex::new(kept) }
    }

    /// Whether bodies `i` and `j` meet, as [`Body::meets`] answers it. Each listed pair is
    /// tested, or [`ContactMeshes::skip`]ped, once.
    ///
    /// # Errors
    /// A position past the bodies; [`Body::meets`]'s errors.
    pub fn meets(&self, i: usize, j: usize) -> Result<bool> {
        let (Some(&a), Some(&b)) = (self.bodies.get(i), self.bodies.get(j)) else {
            return Err(KernelError::Invalid(format!("contact test: no bodies {i} and {j}")));
        };
        let r = (|| {
            a.require_brep("contact test")?;
            b.require_brep("contact test")?;
            let tol = contact_tolerance(a, b);
            let gap = 2.0 * tol;
            if exact_boxes_separate(a, b, gap, tol) {
                return Ok(false);
            }
            let t = MeshTolerance::chord(tol);
            let ma = self.mesh(i, &t, || a.mesh(&t))?;
            let mb = self.mesh(j, &t, || b.mesh(&t))?;
            shell_groups::meshes_meet(&ma, &mb, gap)
        })();
        self.skip(i, j);
        r
    }

    /// A listed pair done with, or not tested after all: its meshes are no longer kept for it.
    pub fn skip(&self, i: usize, j: usize) {
        let Some(keys) = contact_keys(&self.bodies, i, j) else { return };
        let mut kept = self.kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for key in keys {
            let Some(slot) = kept.slots.get_mut(&key) else { continue };
            slot.left = slot.left.saturating_sub(1);
            if slot.left == 0
                && let Some(gone) = kept.slots.remove(&key)
            {
                kept.bytes = kept.bytes.saturating_sub(gone.bytes);
            }
        }
    }

    /// Body `k`'s mesh at `t`: the one kept, else the one `make` makes, kept while within the
    /// budget.
    fn mesh(&self, k: usize, t: &MeshTolerance, make: impl FnOnce() -> Result<Mesh>) -> Result<std::sync::Arc<Mesh>> {
        let key = (k, t.chord.to_bits());
        let cell = self.kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner).slots.get(&key).map(|s| s.mesh.clone());
        let Some(cell) = cell else {
            return make().map(std::sync::Arc::new);
        };
        cell.get_or_init(|| {
            let made = make().map(std::sync::Arc::new);
            if let Ok(m) = &made {
                let bytes = crate::mesh_cache::bytes(m);
                let mut kept = self.kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if kept.bytes.saturating_add(bytes) > CONTACT_MESH_BYTES {
                    // Over the budget: the pairs testing with it now share it, later ones mesh afresh.
                    kept.slots.remove(&key);
                } else if let Some(slot) = kept.slots.get_mut(&key) {
                    slot.bytes = bytes;
                    kept.bytes = kept.bytes.saturating_add(bytes);
                }
            }
            made
        })
        .clone()
    }

    /// The meshes kept now.
    #[cfg(test)]
    pub(crate) fn kept(&self) -> usize {
        self.kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner).slots.values().filter(|s| s.mesh.get().is_some()).count()
    }
}

/// The keys ([`ContactMeshes`]) of the two meshes the pair `i`, `j` of `bodies` is tested with.
fn contact_keys(bodies: &[&Body], i: usize, j: usize) -> Option<[(usize, u64); 2]> {
    let (a, b) = (bodies.get(i)?, bodies.get(j)?);
    let chord = contact_tolerance(a, b).to_bits();
    Some([(i, chord), (j, chord)])
}

fn exact_boxes_separate(a: &Body, b: &Body, gap: f64, tol: f64) -> bool {
    let margin = gap + 2.0 * tol + a.tolerance() + b.tolerance();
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

/// Every edge of a body as a polyline, for the edge nearest a point ([`Body::edge_lines`]).
#[derive(Clone, Debug, Default)]
pub struct EdgeLines(Vec<(usize, Vec<Vec3>)>);

impl EdgeLines {
    /// The bytes these polylines hold on the heap, by capacity: for a cache with a byte budget,
    /// as [`Mesh::heap_bytes`] is.
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        let list = |bytes: usize, item: usize| bytes.saturating_mul(item);
        self.0
            .iter()
            .fold(list(self.0.capacity(), size_of::<(usize, Vec<Vec3>)>()), |n, (_, pts)| n.saturating_add(list(pts.capacity(), size_of::<Vec3>())))
    }

    /// The edge nearest `p`.
    pub fn nearest(&self, p: Vec3) -> Option<usize> {
        if !p.is_finite() {
            return None;
        }
        self.0
            .iter()
            .map(|(i, pts)| (pts.windows(2).map(|w| p.dist_to_segment(w[0], w[1])).fold(f64::MAX, f64::min), *i))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, i)| i)
    }
}

/// The curve an edge runs on, over the edge ([`Body::edge_curve`]).
#[derive(Clone, Debug)]
pub struct EdgeCurve {
    body: std::sync::Arc<scx_brep::Brep>,
    edge: EdgeId,
    closed: bool,
}

impl EdgeCurve {
    /// The edge's curve and the interval of it the edge runs over.
    pub fn curve(&self) -> Option<(&scx_curve::Curve, scx_num::extent1d::Extent1d)> {
        match self.body.edge(self.edge)?.shape() {
            EdgeShape::Curve { curve, interval } => Some((curve, *interval)),
            EdgeShape::Collapsed => None,
        }
    }

    /// The interval of the curve the edge runs over, start to end.
    pub fn interval(&self) -> [f64; 2] {
        self.curve().map_or([0.0, 0.0], |(_, i)| [i.min(), i.max()])
    }

    /// The point at `t`.
    pub fn point(&self, t: f64) -> Option<Vec3> {
        let (c, _) = self.curve()?;
        Some(sp(c.point(t))).filter(|p| p.is_finite())
    }

    /// The curve's derivative at `t`.
    pub fn tangent(&self, t: f64) -> Option<Vec3> {
        let (c, _) = self.curve()?;
        let jet = c.jet::<1>(t, scx_nurbs::Approach::Above);
        Some(sv(jet.d[0])).filter(|v| v.is_finite())
    }

    /// What kind of curve it is.
    pub fn kind(&self) -> EdgeCurveKind {
        let Some((c, interval)) = self.curve() else { return EdgeCurveKind::Other };
        match c {
            scx_curve::Curve::Line(_) => EdgeCurveKind::Line,
            scx_curve::Curve::Circle(circle) => {
                let f = circle.frame();
                let z = f.z().as_vec()
                    * match circle.sense() {
                        scx_num::frame::Sense::Forward => 1.0,
                        scx_num::frame::Sense::Reversed => -1.0,
                    };
                let Some(axis) = solidcraft_geom::UnitVec3::from_unit(sv(z)) else { return EdgeCurveKind::Other };
                let span = if self.closed { std::f64::consts::TAU } else { (interval.max() - interval.min()).min(std::f64::consts::TAU) };
                EdgeCurveKind::Circle { center: sp(f.origin()), axis, radius: circle.radius().mm(), span }.checked()
            }
            scx_curve::Curve::Ellipse(_) => EdgeCurveKind::Ellipse,
            scx_curve::Curve::Nurbs(_) => EdgeCurveKind::Spline,
            _ => EdgeCurveKind::Other,
        }
    }
}

/// What kind of curve an edge runs on ([`EdgeCurve::kind`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EdgeCurveKind {
    Line,
    Polyline,
    Circle { center: Vec3, axis: solidcraft_geom::UnitVec3, radius: f64, span: f64 },
    Ellipse,
    Spline,
    Other,
}

impl EdgeCurveKind {
    fn checked(self) -> EdgeCurveKind {
        match self {
            EdgeCurveKind::Circle { center, radius, span, .. }
                if !(center.is_finite() && radius.is_finite() && radius > 0.0 && span > 0.0 && span <= std::f64::consts::TAU) =>
            {
                EdgeCurveKind::Other
            }
            k => k,
        }
    }
}

/// An edge's midpoint and exact length (`scx_mass::edge_length`); the polyline's when it cannot
/// be measured.
fn edge_mid_length(edge: scx_brep::Edge<'_>, points: &[Vec3]) -> (Vec3, f64) {
    let (mid, approx) = polyline_mid(points);
    let measured = scx_mass::RelAccuracy::new(1e-9).ok().and_then(|acc| {
        let (mut budget, stop) = work();
        scx_mass::edge_length(edge, acc, &mut budget, &stop).ok()
    });
    match measured.map(|e| e.value).filter(|l| l.is_finite()) {
        Some(length) => (mid, length),
        None => (mid, approx),
    }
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

/// The direction every face of `faces` runs straight along, when they share one
/// (`scx_bodyq::straight_direction`).
pub fn straight_direction(faces: &[(&Body, usize)]) -> Result<crate::Straight> {
    let reads = faces.iter().map(|(b, f)| Ok((b.scx()?, b.face_id(*f)?))).collect::<Result<Vec<_>>>()?;
    crate::scx::with_cx(|cx| scx_bodyq::straight_direction(&reads, cx)).map_err(|e| bodyq_error("straight direction", e))
}

/// A face read on its surface and trims ([`Body::with_trimmed_face`]), with the work allowance
/// and stop its line cuts spend.
struct TrimmedFace<'a> {
    face: scx_bodyq::TrimmedFace<'a>,
    budget: scx_num::budget::Budget,
    stop: crate::scx::CallStop,
}

impl solidcraft_kernel_api::TrimmedFace for TrimmedFace<'_> {
    fn uv_bounds(&self) -> [[f64; 2]; 2] {
        let b = self.face.uv_bounds();
        let (lo, hi) = (b.min(), b.max());
        [[lo.x, hi.x], [lo.y, hi.y]]
    }

    fn v_spans(&mut self, u: f64) -> Option<Vec<[f64; 2]>> {
        let spans = self.face.v_spans(u, &mut self.budget, &self.stop).ok()?;
        Some(spans.into_iter().map(|s| [s.min(), s.max()]).collect())
    }

    fn sample(&self, uv: [f64; 2]) -> Option<solidcraft_kernel_api::FaceSurfaceSample> {
        let s = self.face.sample(scx_num::vector2d::Point2::new(uv[0], uv[1])).ok()?;
        let n = s.normal?.as_vec();
        Some(solidcraft_kernel_api::FaceSurfaceSample { point: [s.point.x, s.point.y, s.point.z], normal: [n.x, n.y, n.z], jacobian: s.jacobian })
    }

    fn boundary_samples(&mut self, samples_per_curve: u16) -> Option<Vec<[f64; 2]>> {
        let points = self.face.boundary_samples(samples_per_curve, &self.stop).ok()?;
        Some(points.into_iter().map(|p| [p.x, p.y]).collect())
    }
}

/// Whether `p` may lie within `reach` of a point of box `b`, up to the rounding of working it out:
/// `false` only when it lies farther than that by a margin for rounding. Conservative (`true`) on
/// an empty box, numbers that are not finite and a negative `reach`.
fn point_may_reach_box(b: &Aabb3, p: Vec3, reach: f64) -> bool {
    let (lo, hi, q) = ([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z], [p.x, p.y, p.z]);
    if !(lo.iter().chain(&hi).chain(&q).all(|x| x.is_finite()) && reach.is_finite() && reach >= 0.0) || (0..3).any(|i| lo[i] > hi[i]) {
        return true;
    }
    let scale = lo.iter().chain(&hi).chain(&q).fold(reach, |m, x| m.max(x.abs()));
    let margin = 16.0 * f64::EPSILON * scale;
    let gap2: f64 = (0..3)
        .map(|i| {
            let gap = (lo[i] - q[i]).max(q[i] - hi[i]).max(0.0);
            gap * gap
        })
        .sum();
    let r = reach + margin;
    gap2 <= r * r
}

#[cfg(test)]
mod edge_lines_tests {
    use super::*;

    /// The heap edge polylines hold: the list of edges by its capacity, and each polyline's points.
    #[test]
    fn edge_lines_heap_bytes_counts_the_list_and_every_polyline() {
        let lines = EdgeLines(vec![(0, vec![Vec3::ZERO, Vec3::X]), (3, vec![Vec3::Y])]);
        assert_eq!(lines.heap_bytes(), 2 * size_of::<(usize, Vec<Vec3>)>() + 3 * size_of::<Vec3>());
        assert_eq!(EdgeLines::default().heap_bytes(), 0);
    }
}
