//! The stub build's bodies (`docs/design/kernel-layer.md` §3, "The acceptance test";
//! §12 step 10c): [`Body`] is a body another kernel holds, the only kind a build with no
//! kernel of its own can have, and each operation that makes or reads a body's geometry refuses,
//! with the words "this build has no geometry kernel". The solidcore build re-exports the
//! adapter's `Body` and these operations instead, under the same names, so a caller compiles in
//! both builds.

use std::sync::{Arc, OnceLock};

use cad_geom::det::DetMath;
use solidcraft_kernel_api::body_values::UseCurveInfo;
use solidcraft_kernel_api::curves::Curve;
use solidcraft_kernel_api::exchange::Surface;
use solidcraft_kernel_api::points::{ClassifiedPoint, UnitNormal};
use solidcraft_kernel_api::record::{Plane, Region2, Vec2, Vec3};
use solidcraft_kernel_api::topology::{BodyTopology, Numbering, Topology, canonical};
use solidcraft_kernel_api::{
    FaceHit, HeldBody, HeldCurve, MembersClosest, OffsetWall, PlanarFaceOn, PlaneDirection, SquareFaceLevel, TouchingFace, WallLimits,
};

pub use solidcraft_kernel_api::BoolOp;
pub use solidcraft_kernel_api::body_values::{
    BodyDistance, BoundaryEdge, EdgeCurveKind, EdgeInfo, FaceInfo, FaceLabel, MaterialSides, Members, PhysicalMaterial, PointClass, RayPick,
    UsePcurve,
};
/// One body's ray hit, a straight edge, a comb tooth and its limits, a rim circle: kernel-api's
/// values, as the solidcore build names them.
pub use solidcraft_kernel_api::body_values::{BodyRayHit, CombTooth, EdgeLine, MAX_COMB_TEETH, MIN_COMB_TEETH, RimCircle};
/// Why the kernel refuses a body, and whether a face lies in a plane for a sketch: kernel-api's
/// values, as the solidcore build names them.
pub use solidcraft_kernel_api::body_values::{Refusal, SketchPlane};
pub use solidcraft_kernel_api::face_debug::{BlendKind, CurveKind, FaceDebug, FaceKind, SplineNet};
pub use solidcraft_kernel_api::face_surface::FaceSurface;
/// The kind of surface a face lies on: kernel-api's value.
pub use solidcraft_kernel_api::face_surface::FaceSurfaceKind;
use solidcraft_kernel_api::history::History;
pub use solidcraft_kernel_api::look::{COLOUR_NAME_MAX, FacePaint, Paint, colour_name};
/// How [`Body::export_mesh`] meshes and what it reports: kernel-api's values, as the solidcore
/// build names them.
pub use solidcraft_kernel_api::mesh_export::{CurvedFaces, FaceModes, MESH_MIN_ANGLE, MeshSpec, PlanStats, PlanarFaces, ShapeLimit, Unshaped};
/// The most edges one fillet or chamfer blends: kernel-api's value.
pub use solidcraft_kernel_api::op_values::MAX_BLEND_EDGES;
/// A corner's default setback, a short setback's words and the helix's turns: kernel-api's values.
pub use solidcraft_kernel_api::op_values::{DEFAULT_SETBACK_FACTOR, MAX_HELIX_TURNS, SETBACK_AT_LEAST};
/// The iso grid's and the boundary surface's limits: kernel-api's values.
pub use solidcraft_kernel_api::op_values::{MAX_CHAIN_CURVES, MAX_EDGE_PICKS, MAX_ISO_COUNT, MAX_TANGENT_STRENGTH, MIN_TANGENT_STRENGTH};
pub use solidcraft_kernel_api::{DisplayGuide, DisplayGuidePoint, GuidedMesh, Mesh, MeshTolerance};

use super::form_services::form_clearance::{Clearance, FormCage, Raises, Want};
use super::{NO_KERNEL, unanswered};
use crate::{KernelError, Result};
use solidcraft_kernel_api::continuity::{ContinuityReport, ContinuityTolerances, EdgePick};

/// Each edge's faces and polyline.
type EdgeSamples = Vec<(Vec<u32>, Vec<Vec3>)>;

/// The stub's refusal of `what`: the operation's failure, in the stub's words.
pub(crate) fn refused<T>(what: &str) -> Result<T> {
    Err(KernelError::Failed(format!("{what}: {NO_KERNEL}")))
}

/// What splits a body (a plane, a face, a sheet, curves swept), over the stub's body: kernel-api's
/// split tool, as the solidcore build names it over solidcore's.
pub type SplitTool<'a> = solidcraft_kernel_api::SplitTool<'a, Body>;

/// A body another kernel holds. The stub makes none itself. Its faces, edges and vertices are
/// numbered once, in the record's canonical order, from the topology its kernel gives
/// ([`solidcraft_kernel_api::topology::canonical`], the solidcore build's walk), so an index means
/// the same item in both builds.
#[derive(Clone, Debug)]
pub struct Body {
    held: Arc<dyn HeldBody>,
    numbered: Arc<OnceLock<Option<(Topology, Numbering)>>>,
    /// The display colour an imported file gave it.
    color: Option<[f32; 3]>,
    /// Its opacity, face colours, colour names and layer for export, kept as the solidcore build
    /// keeps them ([`Paint::cleaned`]).
    paint: Option<Arc<Paint>>,
    /// The lines its faces were split along on purpose (Split Face).
    splits: Option<Arc<Vec<Vec<Vec3>>>>,
    /// The physical material a STEP export is to state for it, as the solidcore build keeps it.
    material: Option<Arc<PhysicalMaterial>>,
}

/// The body behind [`Body::queries`]: the body's own calls, the stub keeping nothing between them.
#[derive(Debug)]
struct QueriesOf<'a> {
    body: &'a Body,
}

impl solidcraft_kernel_api::BodyQueries for QueriesOf<'_> {
    fn face_hits_by_ray(&mut self, origin: [f64; 3], direction: [f64; 3]) -> Result<Vec<FaceHit>> {
        self.body.face_hits_by_ray(origin, direction)
    }

    fn classify_point(&mut self, p: Vec3) -> Result<PointClass> {
        self.body.classify_point(p)
    }
}

/// A kernel form a body let go of, under the solidcore build's name. The stub makes none.
pub type LetGoForm = Arc<dyn std::any::Any + Send + Sync>;

/// The topology of a body whose kernel gives none: no faces, edges or vertices.
static NO_TOPOLOGY: Topology = Topology {
    faces: Vec::new(),
    edges: Vec::new(),
    vertices: 0,
    material_regions: 0,
    shells: 0,
    face_shells: 0,
    shell_members: Vec::new(),
    regions: Vec::new(),
};

/// Which kernel forms a body held at a point in time ([`Body::kernel_forms_snapshot`]): the stub
/// keeps none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KernelFormMask;

/// A body's kernel forms without the body ([`Body::kernel_forms`]). The stub keeps no form of its
/// own, so there is nothing to let go; it tells whether the body is gone and whose forms these are.
#[derive(Clone, Debug)]
pub struct KernelForms(std::sync::Weak<dyn HeldBody>);

impl KernelForms {
    /// Lets the forms go: the stub keeps none.
    pub fn release(&self) {}

    /// Whether a form is kept now: never in the stub.
    #[must_use]
    pub fn held(&self) -> bool {
        false
    }

    /// Whether the body, with every clone of it, is gone.
    #[must_use]
    pub fn gone(&self) -> bool {
        self.0.strong_count() == 0
    }

    /// Has `count` go up whenever a form is kept again after it was let go: the stub keeps none,
    /// so it never does.
    pub fn tell(&self, _count: &Arc<std::sync::atomic::AtomicU64>) {}

    /// Whether these are `body`'s forms.
    #[must_use]
    pub fn of(&self, body: &Body) -> bool {
        std::ptr::addr_eq(self.0.as_ptr(), Arc::as_ptr(&body.held))
    }
}

/// An edge's curve, as the kernel holding its body gives it.
#[derive(Debug)]
pub struct EdgeCurve(Box<dyn HeldCurve>);

impl EdgeCurve {
    /// The edge's parameter interval on its curve.
    #[must_use]
    pub fn interval(&self) -> [f64; 2] {
        self.0.interval()
    }

    /// The point at parameter `t`.
    #[must_use]
    pub fn point(&self, t: f64) -> Option<Vec3> {
        self.0.point(t).map(Vec3::from)
    }

    /// The unit tangent at parameter `t`.
    #[must_use]
    pub fn tangent(&self, t: f64) -> Option<Vec3> {
        self.0.tangent(t).map(Vec3::from)
    }

    /// What kind of curve it is, as its kernel gives it ([`EdgeCurveKind`]).
    #[must_use]
    pub fn kind(&self) -> EdgeCurveKind {
        EdgeCurveKind::from_held(self.0.kind())
    }

    /// The point of a curved edge that lies farthest along a direction, where the curve turns back
    /// along it: this build has no kernel to find it.
    #[must_use]
    pub fn farthest_turn(&self, _way: Vec3) -> Option<Vec3> {
        unanswered("farthest_turn", None)
    }

    /// Which of the curve's two turns along a direction is the one picked along another: this
    /// build has no kernel to tell.
    #[must_use]
    pub fn turn_side(&self, _way: Vec3, _picked: Vec3) -> Option<std::cmp::Ordering> {
        unanswered("turn_side", None)
    }
}

impl Body {
    /// The body `held`, which its own kernel holds.
    #[must_use]
    pub fn held(held: Arc<dyn HeldBody>) -> Body {
        Body { held, numbered: Arc::new(OnceLock::new()), color: None, paint: None, splits: None, material: None }
    }

    /// The body's topology in canonical order and the kernel's id of each index, walked once from
    /// what its kernel gives; `None` when it gives none or one that does not number (logged).
    fn numbered(&self) -> Option<&(Topology, Numbering)> {
        self.numbered
            .get_or_init(|| match self.held.topology()? {
                Ok(t) => {
                    canonical(&t).map_err(|e| log::warn!("the body {} holds gives a topology the stub cannot number ({e})", self.held.backend())).ok()
                }
                Err(e) => {
                    log::warn!("the body {} holds gives no topology ({e})", self.held.backend());
                    None
                }
            })
            .as_ref()
    }

    /// The body's topology in canonical order; none (counted) where its kernel gives none.
    #[must_use]
    pub fn topology(&self) -> BodyTopology<'_> {
        BodyTopology::Held(self.numbered().map_or_else(|| unanswered("Body::topology", &NO_TOPOLOGY), |(t, _)| t))
    }

    /// Edge `edge`'s curve (canonical index), as its kernel gives it; `None` past the edges or
    /// where its kernel gives none.
    #[must_use]
    pub fn edge_curve(&self, edge: usize) -> Option<EdgeCurve> {
        let id = self.numbered()?.1.edge_id(edge)?;
        match self.held.edge_curve(id)? {
            Ok(curve) => Some(EdgeCurve(curve)),
            Err(e) => {
                log::warn!("the body {} holds gives no curve for edge {edge} ({e})", self.held.backend());
                None
            }
        }
    }

    /// The kernel's own body.
    #[must_use]
    pub fn held_body(&self) -> Option<&dyn HeldBody> {
        Some(&*self.held)
    }

    /// For tests: whether another kernel holds this body and its record was made, and how many
    /// times the record was read. The stub's body is always another kernel's, and the stub makes
    /// no record of it ([`Body::try_record`] refuses), so: held, not made, never read.
    #[doc(hidden)]
    #[must_use]
    pub fn held_record_reads(&self) -> Option<(bool, u64)> {
        Some((false, 0))
    }

    /// For tests: whether the body keeps a kernel form now. The stub makes none.
    #[doc(hidden)]
    #[must_use]
    pub fn holds_kernel_form(&self) -> bool {
        false
    }

    /// Whether this body's lazily placed record has been moved. The stub places no record lazily.
    #[must_use]
    pub fn lazy_move_made(&self) -> bool {
        false
    }

    /// For tests: this body with a ready record. The stub's body holds no record of its own, so
    /// a clone, as the solidcore build's would be of a body another kernel holds.
    #[doc(hidden)]
    #[must_use]
    pub fn into_ready_for_tests(&self) -> Body {
        self.clone()
    }

    /// A copy of this body that keeps its display plan for reuse: the stub makes no plan, and the
    /// solidcore build gives a body another kernel holds back as it is, so a clone.
    #[must_use]
    pub fn keeping_plans(&self) -> Body {
        self.clone()
    }

    /// Its faces, as its kernel counts them.
    #[must_use]
    pub fn face_count(&self) -> usize {
        self.held.counts().map_or_else(|| unanswered("Body::face_count", 0), |(faces, _)| faces)
    }

    /// Whether face `index`'s normal is its surface's own; the stub holds no surface to turn.
    #[must_use]
    pub fn face_forward(&self, _index: usize) -> bool {
        true
    }

    /// Its edges, as its kernel counts them.
    #[must_use]
    pub fn edge_count(&self) -> usize {
        self.held.counts().map_or_else(|| unanswered("Body::edge_count", 0), |(_, edges)| edges)
    }

    /// The record prepared for hidden lines: only a kernel prepares one.
    #[must_use]
    pub fn outline_prepared(&self) -> Option<&crate::hlr::Prepared> {
        unanswered("Body::outline_prepared", None)
    }

    /// The record prepared for the silhouettes of one face: only a kernel prepares one.
    #[must_use]
    pub fn outline_prepared_for(&self, _face: usize) -> Option<std::sync::Arc<crate::hlr::Prepared>> {
        unanswered("Body::outline_prepared_for", None)
    }

    /// Whether the body's kernel reads it as it will for measuring and every step after: a body
    /// another kernel holds is that kernel's to read, so there is nothing to read here.
    ///
    /// # Errors
    /// None: the stub holds only other kernels' bodies.
    pub fn reads_back(&self) -> Result<()> {
        Ok(())
    }

    /// Whether it is a mesh body: a body another kernel holds is that kernel's B-rep, never one.
    #[must_use]
    pub fn is_mesh(&self) -> bool {
        false
    }

    /// Whether it is a sheet (open surfaces) rather than a solid, as its kernel says.
    #[must_use]
    pub fn is_surface(&self) -> bool {
        self.held.is_sheet().unwrap_or_else(|| unanswered("Body::is_surface", false))
    }

    /// A copy of a closed body whose non-infinite regions are marked void: refused in the stub
    /// build, or a shallow clone when already a surface.
    pub fn as_closed_surface(&self) -> Result<Body> {
        if self.is_surface() {
            return Ok(self.clone());
        }
        Err(KernelError::Failed(format!("closed surface copy: {NO_KERNEL}")))
    }

    /// How far a piece of a planar edge read as a line or an arc may lie from the edge's curve
    /// (mm), as its kernel gives it; 0 where it gives none (no piece is taken as on the edge past
    /// rounding).
    #[must_use]
    pub fn planar_edges_tolerance(&self) -> f64 {
        match self.held.planar_edges_tolerance() {
            Some(Ok(t)) if t.is_finite() && t >= 0.0 => t,
            _ => unanswered("Body::planar_edges_tolerance", 0.0),
        }
    }

    /// Characteristic size for tolerances: the diagonal of its kernel's box, or 1 where the
    /// kernel gives none (the adapter's own fallback).
    #[must_use]
    pub fn size(&self) -> f64 {
        let d = self
            .held
            .bounds()
            .map_or(0.0, |[lo, hi]| ((hi[0] - lo[0]).det_powi(2) + (hi[1] - lo[1]).det_powi(2) + (hi[2] - lo[2]).det_powi(2)).sqrt());
        if d.is_finite() && d > 0.0 { d } else { 1.0 }
    }

    /// The exact box of the body's faces, edges and vertices, as its kernel measures it.
    ///
    /// # Errors
    /// A kernel that gives no box: the stub measures no record.
    pub fn exact_bounds(&self) -> Result<cad_geom::Aabb3> {
        match self.held.bounds() {
            Some([lo, hi]) => Ok(cad_geom::Aabb3 { min: Vec3::from(lo), max: Vec3::from(hi) }),
            None => refused("the exact box of the body"),
        }
    }

    /// The box of what a file of triangles holds of the body: its exact box, as the stub build makes no mesh body.
    ///
    /// # Errors
    /// As [`Body::exact_bounds`].
    pub fn written_bounds(&self) -> Result<cad_geom::Aabb3> {
        self.exact_bounds()
    }

    /// Bounds guaranteed to contain every point of `self`, paired with whether they are exact.
    ///
    /// # Errors
    /// As [`Body::exact_bounds`].
    pub fn conservative_bounds(&self) -> Result<(cad_geom::Aabb3, bool)> {
        self.exact_bounds().map(|bb| (bb, true))
    }

    /// Identity of the bounds cell that would be measured if [`Body::conservative_bounds`] ran
    /// now, or `None` when bounds are already available without calling the kernel.
    #[must_use]
    pub fn cold_bounds_key(&self) -> Option<usize> {
        None
    }

    /// The box its kernel gives, to frame a view; empty (counted) where it gives none.
    #[must_use]
    pub fn outline_bounds(&self) -> cad_geom::Aabb3 {
        self.exact_bounds().unwrap_or_else(|_| unanswered("Body::outline_bounds", cad_geom::Aabb3::EMPTY))
    }

    /// How many bounded material regions (lumps) the body has, from the topology its kernel gives.
    #[must_use]
    pub fn material_region_count(&self) -> usize {
        self.topology().material_region_count()
    }

    /// Its vertices, from the topology its kernel gives.
    #[must_use]
    pub fn vertex_count(&self) -> usize {
        self.topology().vertex_count()
    }

    /// Lines faces were split along on purpose (Split Face), as [`Body::with_split_lines`] set them.
    #[must_use]
    pub fn split_lines(&self) -> Option<&Arc<Vec<Vec<Vec3>>>> {
        self.splits.as_ref()
    }

    /// Drops the kernel forms kept for the body. The stub keeps none.
    pub fn release_kernel_form(&self) {}

    /// Hands the kernel forms kept for the body to `out`. The stub keeps none.
    pub fn take_kernel_form(&self, _out: &mut Vec<LetGoForm>) {}

    /// Which kernel forms the body holds now: none in the stub.
    #[must_use]
    pub fn kernel_forms_snapshot(&self) -> KernelFormMask {
        KernelFormMask
    }

    /// Releases the kernel forms made since `before`: the stub made none.
    pub fn release_kernel_forms_since(&self, _before: KernelFormMask) {}

    /// The body's kernel forms, to let go later without keeping the body ([`KernelForms`]).
    #[must_use]
    pub fn kernel_forms(&self) -> KernelForms {
        KernelForms(Arc::downgrade(&self.held))
    }

    /// Edges with polylines.
    ///
    /// # Errors
    /// The stub's refusal: no kernel meshes its edges.
    pub fn edges(&self, _tol: f64) -> Result<Vec<EdgeInfo>> {
        refused("the edges of the body")
    }

    /// Faces with area and centroid.
    ///
    /// # Errors
    /// The stub's refusal: no kernel measures its faces.
    pub fn faces(&self, _tol: f64) -> Result<Vec<FaceInfo>> {
        refused("the faces of the body")
    }

    /// Each face's centre on the mesh at chord `tol`, which numbers the pieces of one face.
    ///
    /// # Errors
    /// The stub's refusal: no kernel meshes its faces.
    pub fn mesh_face_centres(&self, _tol: f64) -> Result<Vec<Vec3>> {
        refused("the centres of the faces' meshes")
    }

    /// Where the centres of [`Body::mesh_face_centres`] can lie; none (counted) in the stub build.
    #[must_use]
    pub fn mesh_face_centre_balls(&self, _faces: &[usize], _tol: f64) -> Option<Vec<(Vec3, f64)>> {
        unanswered("Body::mesh_face_centre_balls", None)
    }

    /// Each face's centre on the export mesh at chord `tol`, where older builds had joint origins.
    ///
    /// # Errors
    /// The stub's refusal: no kernel meshes its faces.
    pub fn saved_joint_face_centres(&self, _tol: f64) -> Result<Vec<Option<Vec3>>> {
        refused("the centres of the faces' meshes")
    }

    /// The face nearest `p` and how far it is; none (counted) in the stub build.
    #[must_use]
    pub fn nearest_face(&self, _p: Vec3) -> Option<(f64, usize)> {
        unanswered("Body::nearest_face", None)
    }

    /// [`Body::nearest_face`]'s distance for each of `points`: infinite (counted) in the stub
    /// build, as the solidcore build's where none is answered.
    #[must_use]
    pub fn nearest_distances(&self, points: &[Vec3]) -> Vec<f64> {
        unanswered("Body::nearest_distances", vec![f64::INFINITY; points.len()])
    }

    /// The distances of many points to the nearest face: refused, the stub has no kernel to
    /// measure them.
    ///
    /// # Errors
    /// Always: the stub's refusal.
    pub fn surface_distances(&self, _points: &[Vec3], _slack: f64) -> Result<Vec<Option<(f64, Option<bool>)>>> {
        refused("Body::surface_distances")
    }

    /// Whether many points lie in the material: refused, the stub has no kernel to tell.
    ///
    /// # Errors
    /// Always: the stub's refusal.
    pub fn material_at_points(&self, _points: &[Vec3], _clear: &[f64]) -> Result<Vec<Option<bool>>> {
        refused("Body::material_at_points")
    }

    /// The face's plane, when it is planar; none (counted) in the stub build.
    #[must_use]
    pub fn face_plane(&self, _index: usize) -> Option<Plane> {
        unanswered("Body::face_plane", None)
    }

    /// The body's volume at a tolerance; none (counted) in the stub build.
    #[must_use]
    pub fn volume_at(&self, _tol: f64) -> Option<f64> {
        unanswered("Body::volume_at", None)
    }

    /// The memory the body keeps. The stub keeps no geometry of its own: none (counted).
    #[must_use]
    pub fn retained_bytes(&self) -> usize {
        unanswered("Body::retained_bytes", 0)
    }

    /// Each edge's faces and polyline; none (counted) in the stub build.
    #[must_use]
    pub fn edge_faces_and_points(&self) -> Vec<(Vec<u32>, Vec<Vec3>)> {
        unanswered("Body::edge_faces_and_points", Vec::new())
    }

    /// As [`Body::edge_faces_and_points`], within a limit of points; none (counted) in the stub build.
    #[must_use]
    pub fn bounded_edge_faces_and_points(&self, _left: usize, _cancelled: impl Fn() -> bool) -> Option<Arc<EdgeSamples>> {
        unanswered("Body::bounded_edge_faces_and_points", None)
    }

    /// The edge nearest `p` and how far it is.
    ///
    /// # Errors
    /// The stub's refusal: no kernel meshes its edges.
    pub fn nearest_edge(&self, _p: Vec3, _tol: f64) -> Result<Option<(usize, f64)>> {
        refused("the edge nearest a point")
    }

    /// The edge of `lines` nearest `p`: none in the stub build, which measures no edge.
    #[must_use]
    pub fn nearest_edge_on_lines(_lines: &[Vec<Vec3>], _p: Vec3) -> Option<(usize, f64)> {
        unanswered("Body::nearest_edge_on_lines", None)
    }

    /// The face `p` lies on.
    ///
    /// # Errors
    /// The stub's refusal: no kernel places a point on a face.
    pub fn face_at_point(&self, _p: Vec3) -> Result<Option<usize>> {
        refused("the face at a point")
    }

    /// The face each of `pts` lies on.
    ///
    /// # Errors
    /// The stub's refusal: no kernel places a point on a face.
    pub fn faces_at_points(&self, _pts: &[Vec3]) -> Result<Vec<Option<usize>>> {
        refused("the faces at points")
    }

    /// The face within `tol` of each of `pts`, with its distance.
    ///
    /// # Errors
    /// The stub's refusal: no kernel places a point on a face.
    pub fn faces_and_dists_at(&self, _pts: &[Vec3], _tol: f64) -> Result<Vec<Option<(f64, usize)>>> {
        refused("the faces within reach of points")
    }

    /// Each edge as a polyline.
    ///
    /// # Errors
    /// The stub's refusal: no kernel meshes its edges.
    pub fn edge_polylines(&self, _tol: f64) -> Result<Vec<Vec<Vec3>>> {
        refused("the edges of the body as polylines")
    }

    /// One edge as a polyline.
    ///
    /// # Errors
    /// The stub's refusal: no kernel meshes its edges.
    pub fn edge_polyline(&self, _edge: usize, _t: &MeshTolerance) -> Result<Vec<Vec3>> {
        refused("an edge of the body as a polyline")
    }

    /// Where the line through `through` along `direction` meets face `face_index`.
    ///
    /// # Errors
    /// The stub's refusal: no kernel meets a line with a face.
    pub fn face_line_hit(&self, _face_index: usize, _through: Vec3, _direction: Vec3) -> Result<Option<Vec3>> {
        refused("where a line meets a face")
    }

    /// How many shells of faces the body has, from the topology its kernel gives (none, counted,
    /// where it gives none).
    #[must_use]
    pub fn shell_count(&self) -> usize {
        self.topology().face_shell_count()
    }

    /// Whether the body is one manifold solid.
    ///
    /// # Errors
    /// Always, in the stub build: it checks no body.
    pub fn is_manifold_solid(&self) -> Result<bool> {
        refused("whether the body is a manifold solid")
    }

    /// Every face within `reach` of `p`, by its exact distance to the trimmed face.
    ///
    /// # Errors
    /// Always, in the stub build: it measures no face.
    pub fn faces_within(&self, _p: Vec3, _reach: f64) -> Result<Vec<(usize, f64)>> {
        refused("the faces within reach of a point")
    }

    /// For each point, the faces of `among` within `reach` of it.
    ///
    /// # Errors
    /// Always, in the stub build: it measures no face.
    pub fn faces_within_each(&self, _points: &[Vec3], _among: &[usize], _reach: f64) -> Result<Vec<Vec<usize>>> {
        refused("the faces within reach of points")
    }

    /// Every edge within `reach` of `p`, by its exact distance to the edge's own curve.
    ///
    /// # Errors
    /// Always, in the stub build: it measures no edge.
    pub fn edges_within(&self, _p: Vec3, _reach: f64) -> Result<Vec<(usize, f64)>> {
        refused("the edges within reach of a point")
    }

    /// The faces among `among` flush with face `face`: one plane, their outward sides the same way
    /// round.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no face.
    pub fn faces_flush_with(&self, _face: usize, _among: &[usize]) -> Result<Vec<usize>> {
        refused("the faces flush with a face")
    }

    /// Each face against the faces of the body's other solids.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no face.
    pub fn touching_faces(&self) -> Result<Option<Vec<TouchingFace>>> {
        refused("the faces of touching solids")
    }

    /// The surface and trims of face `face`, read once for `measure`.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no face.
    pub fn with_trimmed_face<R>(&self, _face: usize, _measure: impl FnOnce(&mut dyn solidcraft_kernel_api::TrimmedFace) -> R) -> Result<Option<R>> {
        refused("a face's surface and trims")
    }

    /// The area of face `face_index`.
    ///
    /// # Errors
    /// Always, in the stub build: it measures no face.
    pub fn face_area(&self, _face_index: usize) -> Result<Option<f64>> {
        refused("the area of a face")
    }

    /// The area of face `face_index`, for work that may be told to stop.
    ///
    /// # Errors
    /// Always, in the stub build: it measures no face.
    pub fn face_area_until_stopped(&self, _face_index: usize) -> Result<Option<f64>> {
        refused("the area of a face")
    }

    /// The area of face `face_index` and its centroid.
    ///
    /// # Errors
    /// Always, in the stub build: it measures no face.
    pub fn face_centroid(&self, _face_index: usize) -> Result<Option<(f64, Vec3)>> {
        refused("the centroid of a face")
    }

    /// A mesh of the body within `tolerance`.
    ///
    /// # Errors
    /// Always, in the stub build: it meshes no body.
    pub fn mesh(&self, _tolerance: &MeshTolerance) -> Result<Mesh> {
        refused("a mesh of the body")
    }

    /// An authored vertex on a mesh facet group.
    ///
    /// # Errors
    /// Always, in the stub build: it holds no mesh body.
    pub fn mesh_facet_point(&self, _face: usize, _tol: f64) -> Result<Option<Vec3>> {
        refused("a mesh facet point")
    }

    /// Distance to a mesh facet group.
    ///
    /// # Errors
    /// Always, in the stub build: it holds no mesh body.
    pub fn mesh_facet_distance(&self, _face: usize, _at: Vec3, _tol: f64) -> Result<f64> {
        refused("a mesh facet distance")
    }

    /// [`Body::mesh`] at `t`, given a plan made of this body at `t`.
    ///
    /// # Errors
    /// Always, in the stub build: it meshes no body.
    pub fn mesh_with_plan(&self, _t: &MeshTolerance, _plan: &solidcraft_kernel_api::TessPlan) -> Result<Mesh> {
        refused("a mesh of the body from its plan")
    }

    /// The body meshed for export to `spec`, with what the mesher reported.
    ///
    /// # Errors
    /// Always, in the stub build: it meshes no body.
    pub fn export_mesh(&self, _spec: &MeshSpec) -> Result<(Mesh, PlanStats)> {
        refused("an export mesh of the body")
    }

    /// [`Body::export_mesh`], with the faces on a plane meshed as `planar` says.
    ///
    /// # Errors
    /// Always, in the stub build: it meshes no body.
    pub fn export_mesh_with(&self, _spec: &MeshSpec, _faces: impl Into<FaceModes>) -> Result<(Mesh, PlanStats)> {
        refused("an export mesh of the body")
    }

    /// Whether an edge of the body may lie within `reach` of `p`: `false` only where a bound
    /// proves none does. The stub proves no bound, so always `true`, as the solidcore build
    /// answers for a body another kernel holds.
    #[must_use]
    pub fn edges_may_reach(&self, _p: Vec3, _reach: f64) -> bool {
        true
    }

    /// Whether a circular edge of the body, or the centre of one, may lie within `reach` of `p`:
    /// always `true`, as [`Body::edges_may_reach`].
    #[must_use]
    pub fn circle_edges_may_reach(&self, _p: Vec3, _reach: f64) -> bool {
        true
    }

    /// Whether a cylindrical wall of the body may lie within `reach` of `p`: always `true`, as
    /// [`Body::edges_may_reach`].
    #[must_use]
    pub fn cylinder_walls_may_reach(&self, _p: Vec3, _reach: f64) -> bool {
        true
    }

    /// Whether this body is `source` where the rigid motion `m` puts it. The stub reads no record
    /// to compare, so `false` (counted), the answer for a shape that was changed.
    #[must_use]
    pub fn is_moved_from(&self, _source: &Body, _m: &[[f64; 4]; 4]) -> bool {
        unanswered("Body::is_moved_from", false)
    }

    /// A mesh of the body with display paths `guides` laid along its triangles' sides.
    ///
    /// # Errors
    /// Always, in the stub build: it meshes no body.
    pub fn mesh_with_guides(&self, _tolerance: &MeshTolerance, _guides: &[DisplayGuide]) -> Result<GuidedMesh> {
        refused("a guided display mesh")
    }

    /// The body's modelling tolerance, as its kernel gives it; counted, and NaN, where it gives
    /// none (the stub reads no record).
    #[must_use]
    pub fn tolerance(&self) -> f64 {
        self.held.tolerance().unwrap_or_else(|| unanswered("Body::tolerance", f64::NAN))
    }

    /// A body made from the record `record`.
    ///
    /// # Errors
    /// Always, in the stub build: it makes no body of its own.
    pub fn from_record(_record: solidcraft_kernel_api::record::brep::Brep) -> Result<Body> {
        refused("a body from its record")
    }

    /// The body's record.
    ///
    /// # Errors
    /// Always, in the stub build: it numbers no body's record.
    pub fn try_record(&self) -> Result<&solidcraft_kernel_api::record::brep::Brep> {
        refused("the body's record")
    }

    /// The body's record, shared with a query that outlives the body handle.
    ///
    /// # Errors
    /// Always, in the stub build: it numbers no body's record.
    pub fn try_shared_record(&self) -> Result<std::sync::Arc<solidcraft_kernel_api::record::brep::Brep>> {
        refused("the body's record")
    }

    /// Whether solidcore's operation `what` can run on this body: never, in the stub build.
    ///
    /// # Errors
    /// Always, in the stub build, in `what`'s words.
    pub fn require_brep(&self, what: &str) -> Result<()> {
        refused(what)
    }

    /// `query`'s answer: a body here is always one another kernel holds, never a mesh body.
    ///
    /// # Errors
    /// In `what`'s words where its kernel gives no topology, which would answer as an empty body
    /// does; `query`'s own.
    pub fn brep_query<T>(&self, what: &str, query: impl FnOnce() -> Result<T>) -> Result<T> {
        if self.numbered().is_none() {
            return refused(what);
        }
        query()
    }

    /// What is wrong with the body as a solid: counted, and the stub's words, since the stub
    /// checks no body (never empty, so no caller takes the body for a sound one).
    #[must_use]
    pub fn validity(&self) -> Vec<String> {
        unanswered("Body::validity", vec![NO_KERNEL.to_owned()])
    }

    /// Where `p` lies against the body, as its kernel classifies it.
    ///
    /// # Errors
    /// A point that is not finite; the kernel's failure; a kernel that does not classify points.
    pub fn classify_point(&self, p: Vec3) -> Result<PointClass> {
        if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            return Err(KernelError::Invalid("the point to classify is not finite".into()));
        }
        match self.held.classify([p.x, p.y, p.z]) {
            Some(Ok(ClassifiedPoint::Inside)) => Ok(PointClass::Inside),
            Some(Ok(ClassifiedPoint::Outside)) => Ok(PointClass::Outside),
            Some(Ok(ClassifiedPoint::On { .. })) => Ok(PointClass::OnBoundary),
            Some(Err(e)) => Err(e.into()),
            None => refused("classify point"),
        }
    }

    /// The point of vertex `vertex` (canonical index), as its kernel gives it; `None` past the
    /// vertices or where its kernel gives none.
    #[must_use]
    pub fn vertex_point(&self, vertex: usize) -> Option<Vec3> {
        let id = self.numbered()?.1.vertex_id(vertex)?;
        self.held.vertex_point(id)?.ok().map(Vec3::from)
    }

    /// How many corners face `face` has where face `other_face` of `other` has the same ones within
    /// `tol`. `None` always, in the stub build: it numbers no body's record ([`Body::try_record`]),
    /// so it knows no face's own edges.
    #[must_use]
    pub fn face_corners_match(&self, _face: usize, _other: &Body, _other_face: usize, _tol: f64) -> Option<usize> {
        None
    }

    /// Its pieces.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn lumps(&self) -> Result<Vec<Body>> {
        refused("lumps")
    }

    /// The edges round faces `faces`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn rim_edges(&self, _faces: &[usize]) -> Result<Vec<usize>> {
        refused("rim edges")
    }

    /// Where the ray from `origin` along `dir` first meets the body.
    ///
    /// # Errors
    /// Always, in the stub build, which numbers no faces.
    pub fn fire_ray(&self, _origin: Vec3, _dir: Vec3) -> Result<Option<RayPick>> {
        refused("a ray's first hit")
    }

    /// Each ray's first hit, as [`Body::fire_ray`] gives it: each refused in the stub build.
    pub fn fire_rays(&self, rays: &[(Vec3, Vec3)]) -> Vec<Result<Option<RayPick>>> {
        rays.iter().map(|_| refused("a ray's first hit")).collect()
    }

    /// How far a ray's hit may stand off the body's exact box: unanswered (NaN), as the stub reads
    /// no edge tolerance.
    #[must_use]
    pub fn ray_tolerance(&self) -> f64 {
        unanswered("Body::ray_tolerance", f64::NAN)
    }

    /// Whether `p` lies inside or on the boundary of the body, as its kernel classifies it; `false`
    /// where it gives no class.
    #[must_use]
    pub fn contains(&self, p: Vec3) -> bool {
        self.classify_point(p).is_ok_and(|c| c != PointClass::Outside)
    }

    /// Exact material classes, boundary faces and outward normals of `points`.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no face's normal.
    pub fn classify_points_with_normals(
        &self,
        _points: &[Vec3],
        _face: Option<solidcraft_kernel_api::points::PointNormalFace>,
    ) -> Result<Vec<ClassifiedPoint>> {
        refused("classifying points with their normals")
    }

    /// Where each of `points` lies against the body, with no face and no normal.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn locate_points(&self, _points: &[Vec3]) -> Result<Vec<solidcraft_kernel_api::points::PointLocation>> {
        refused("locating points")
    }

    /// The boxes of the body's edges' points, proved: none in the stub build, as for a body
    /// another kernel holds.
    #[must_use]
    pub fn edge_point_bounds(&self) -> Option<[cad_geom::Aabb3; 2]> {
        None
    }

    /// Why the kernel refuses the body, if it does: the stub sends the body to no kernel, so none.
    #[must_use]
    pub fn smlib_refusal(&self) -> Option<&Refusal> {
        None
    }

    /// Why the kernel refused the body, if it did: the stub sends the body to no kernel, so none.
    #[must_use]
    pub fn smlib_refused(&self) -> Option<&Refusal> {
        None
    }

    /// Per edge of `mesh`, whether its faces meet tangentially all along it: empty, as where the
    /// geometry can't be measured.
    #[must_use]
    pub fn tangent_joins(&self, _mesh: &Mesh) -> Vec<bool> {
        Vec::new()
    }

    /// Classify `mesh`'s display edges (seams, smooth and sharp) from the body's faces: the stub
    /// reads no face, so the mesh keeps the flags it has.
    pub fn flag_mesh_edges(&self, _mesh: &mut Mesh) {}

    /// The plane a sketch on face `index` lies in: undecided, not an answer to keep, as the stub
    /// reads no face.
    #[must_use]
    pub fn sketch_plane_of_face(&self, _index: usize) -> SketchPlane {
        unanswered("Body::sketch_plane_of_face", SketchPlane::Undecided)
    }

    /// Prove the body's unchecked faces (`faces`, or all).
    ///
    /// # Errors
    /// Always, in the stub build: it proves no face.
    pub fn prove(&self, _faces: Option<&[usize]>) -> Result<solidcraft_kernel_api::rigor::Proved> {
        refused("proving the body's faces")
    }

    /// Edges `indices` read exactly in a plane parallel to `plane`: none, in the stub build,
    /// which reads no edge's curve.
    #[must_use]
    pub fn planar_edges(&self, _plane: &Plane, indices: &[usize]) -> Vec<Option<Vec<crate::PlanarPiece>>> {
        vec![None; indices.len()]
    }

    /// [`Body::planar_edges`] with a budget for big nets: none, in the stub build.
    #[must_use]
    pub fn planar_edges_within(&self, plane: &Plane, indices: &[usize], _nets: &mut usize) -> Vec<Option<Vec<crate::PlanarPiece>>> {
        self.planar_edges(plane, indices)
    }

    /// A mesh body's shared-vertex triangles: none, in the stub build, which makes no mesh body.
    #[must_use]
    pub fn triangle_mesh(&self) -> Option<(&[Vec3], &[[u32; 3]])> {
        None
    }

    /// The constant-radius rounds that made this body: none known, in the stub build.
    #[must_use]
    pub fn rounds(&self) -> Option<(&Body, &[(usize, f64)], crate::FilletTurn)> {
        None
    }

    /// How the body's lumps meet.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn region_contacts(&self) -> Result<Vec<solidcraft_kernel_api::record::brep::part::RegionContact>> {
        refused("how a body's lumps meet")
    }

    /// The body cut into parts, one per group of its lumps.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn parts(&self, _groups: &[Vec<usize>]) -> Result<Vec<Body>> {
        refused("a body's parts")
    }

    /// The same body: the stub keeps no meshes to reuse.
    #[must_use]
    pub fn keeping_meshes(&self) -> Body {
        self.clone()
    }

    /// The same body: the stub certifies no planar construction supports to keep.
    ///
    /// # Errors
    /// None in the stub build.
    pub fn with_preserved_planar_sources(self, _input: &Body) -> Result<Self> {
        Ok(self)
    }

    /// Keys any two bodies of the same shape ([`Body::same_shape`]) share: the held body's
    /// identity.
    #[must_use]
    pub fn shape_keys(&self) -> (Option<usize>, Option<u64>) {
        (Some(self.solid_id()), None)
    }

    /// Edge `edge` read in `plane` as a cylinder's rim seen along its axis: none, in the stub
    /// build, which reads no edge's curve.
    #[must_use]
    pub fn cylinder_edge_projection(&self, _plane: &Plane, _edge: usize) -> Option<Vec<crate::PlanarPiece>> {
        None
    }

    /// Edge `edge` read in `plane` as the circle its ends and end directions give: none, in the
    /// stub build.
    #[must_use]
    pub fn end_tangent_circle_projection(&self, _plane: &Plane, _edge: usize) -> Option<Vec<crate::PlanarPiece>> {
        None
    }

    /// Face `face_index`'s principal curvatures at `point`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn face_principal_curvatures_at(&self, _face_index: usize, _point: Vec3) -> Result<Option<[f64; 2]>> {
        refused("face curvature")
    }

    /// How far face `face` strays along `direction`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn face_straying(&self, _face: usize, _direction: [f64; 3]) -> Result<Option<f64>> {
        refused("face straying")
    }

    /// Whether every face keeps clear of the column above `plane_limit`: not shown, in the stub
    /// build (`false` is the answer for any doubt).
    #[must_use]
    pub fn faces_clear_above_plane_in_box(
        &self,
        _origin: Vec3,
        _normal: Vec3,
        _radius: f64,
        _top: f64,
        _column_box: cad_geom::Aabb3,
        _plane_limit: f64,
        _margin: f64,
    ) -> bool {
        false
    }

    /// Where the outline `outline` over `interval` crosses faces `faces`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn outline_cuts(
        &self,
        _faces: &[usize],
        _outline: &solidcraft_kernel_api::record::brep::Curve,
        _interval: [f64; 2],
        _point: Vec3,
        _normal: Vec3,
    ) -> Result<Vec<f64>> {
        refused("outline cuts")
    }

    /// Two extreme points of the exact trim curves of the selected faces.
    pub fn face_boundary_ends(&self, _faces: &[usize], _axis: Vec3) -> Result<Option<[Vec3; 2]>> {
        refused("face boundary ends")
    }

    /// Whether a cylinder generator reaches the selected trims.
    pub fn cylinder_generator_meets_faces(
        &self,
        _faces: &[usize],
        _through: Vec3,
        _axis: Vec3,
        _plane_normal: Vec3,
        _tolerance: f64,
    ) -> Result<bool> {
        refused("line on faces")
    }

    /// The same body: the stub keeps no extrude cap certificates.
    ///
    /// # Errors
    /// None in the stub build.
    pub fn with_extrude_cap_certificates(self, _producer: u64, _sketch: u64, _signatures: &[Option<crate::CapSignature>]) -> Result<Self> {
        Ok(self)
    }

    /// Many rays and points asked of this body in a row, under the solidcore build's name.
    pub fn queries(&self) -> Box<dyn solidcraft_kernel_api::BodyQueries + '_> {
        Box::new(QueriesOf { body: self })
    }

    /// The faces the ray from `origin` along `direction` meets, nearest first.
    ///
    /// # Errors
    /// Always, in the stub build, which numbers no faces.
    pub fn face_hits_by_ray(&self, _origin: [f64; 3], _direction: [f64; 3]) -> Result<Vec<FaceHit>> {
        refused("faces along a ray")
    }

    /// Face `face_index`'s outward normal at `point`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn face_normal_at(&self, _face_index: usize, _point: Vec3) -> Result<Option<Vec3>> {
        refused("face normal")
    }

    /// Outward normals of faces at points, in `queries`'s order.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn face_normals_at(&self, _queries: &[(usize, Vec3)]) -> Result<Vec<Option<Vec3>>> {
        refused("face normals")
    }

    /// The angles face `face_index`'s normals make with `direction`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn face_normal_angle_interval(&self, _face_index: usize, _direction: Vec3) -> Result<Option<[f64; 2]>> {
        refused("face normal angles")
    }

    /// The angles face `face_index`'s normals make with `direction`, rounds that run a whole
    /// turn included.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn face_normal_angle_interval_on_rounds(&self, _face_index: usize, _direction: Vec3) -> Result<Option<[f64; 2]>> {
        refused("face normal angles")
    }

    /// Flat face `face`'s outward unit normal.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn face_plane_normal(&self, _face: usize) -> Result<Option<UnitNormal>> {
        refused("flat face normal")
    }

    /// Side edge midpoints and radius for a full round.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn full_round_section(&self, _walls: [(usize, usize); 2], _caps: [usize; 2]) -> Result<Option<([Vec3; 2], f64)>> {
        refused("full round")
    }

    /// The points of faces `faces` and edges `edges` nearest `p`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn closest_to_point(&self, _faces: &[usize], _edges: &[usize], _p: [f64; 3]) -> Result<Option<MembersClosest>> {
        refused("closest to a point")
    }

    /// The points of faces `faces` nearest each of `points`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn closest_to_points(&self, _faces: &[usize], _points: &[[f64; 3]]) -> Result<Vec<Option<MembersClosest>>> {
        refused("closest to points")
    }

    /// The point of each pair's face nearest the pair's point.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn closest_on_faces(&self, _pairs: &[(usize, [f64; 3])]) -> Result<Vec<Option<MembersClosest>>> {
        refused("closest on faces")
    }

    /// The point of each pair's face nearest the pair's point, with the face's normal there.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn closest_on_faces_with_normals(&self, _pairs: &[(usize, Vec3)]) -> Result<Vec<Option<(Vec3, Option<Vec3>)>>> {
        refused("closest on faces")
    }

    /// Whether the evaluated Form over `faces` of `cage` keeps an offset from this body.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn form_clearance(&self, _cage: &FormCage, _faces: &[usize], _want: Want, _looks: &mut usize) -> Result<Clearance> {
        refused("Form clearance")
    }

    /// The smallest raises that bring the evaluated Form to an offset from this body.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn form_raises(
        &self,
        _cage: &FormCage,
        _faces: &[usize],
        _want: Want,
        _raises: &[Vec<(usize, Vec3)>],
        _cap: f64,
        _looks: &mut usize,
    ) -> Result<Raises> {
        refused("Form raises")
    }

    /// The points of faces `faces` and edges `edges` nearest edge `edge` of `other`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn closest_to_edge_of(&self, _faces: &[usize], _edges: &[usize], _other: &Body, _edge: usize) -> Result<Option<MembersClosest>> {
        refused("closest to an edge")
    }

    /// Whether the stub answers exact queries of the body: never, it holds no exact form (its
    /// kernel answers through the probe interface it gives, or not at all).
    #[must_use]
    pub fn takes_exact_queries(&self) -> bool {
        false
    }

    /// Which sides of the plane through `p` with normal `normal` enter the body's material.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn material_sides_at(&self, _p: Vec3, _normal: Vec3) -> Result<MaterialSides> {
        refused("material sides")
    }

    /// The plane flat face `index` lies on: none, since the stub numbers no faces.
    #[must_use]
    pub fn planar_face(&self, _index: usize) -> Option<Plane> {
        None
    }

    /// The point of face `face_index` within `tolerance` of `point`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn point_lies_on_face(&self, _face_index: usize, _point: Vec3, _tolerance: f64) -> Result<Option<Vec3>> {
        refused("point on face")
    }

    /// The point of face `face_index` nearest `near` clear of the face's edges by `reach`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn face_point_clear_of_edges(&self, _face_index: usize, _near: Vec3, _reach: f64) -> Result<Option<Vec3>> {
        refused("a face's point clear of its edges")
    }

    /// How square face `face_index` stands to `direction` through `origin`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn face_square_level(&self, _face_index: usize, _direction: Vec3, _origin: Vec3) -> Result<Option<SquareFaceLevel>> {
        refused("square face level")
    }
}

/// Equal shared values, as the solidcore build compares them: the same allocation (a clone of
/// the body), else equal contents.
fn same_shared<T: PartialEq>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a == b,
        (None, None) => true,
        _ => false,
    }
}

/// The stub build's answers to the body queries the application asks by identity, topology and
/// display, and its refusals of the ones that read geometry, under the solidcore build's names.
impl Body {
    /// Whether `other` is this very body, as the solidcore build's `same`: the same held body
    /// with the same colour, paint and split lines.
    #[must_use]
    pub fn same(&self, other: &Body) -> bool {
        self.same_shape(other) && self.color == other.color && same_shared(&self.paint, &other.paint) && same_shared(&self.splits, &other.splits)
    }

    /// Whether `other` is the very same shape, whatever its colour, paint or split lines: the
    /// same held body.
    #[must_use]
    pub fn same_shape(&self, other: &Body) -> bool {
        Arc::ptr_eq(&self.held, &other.held)
    }

    /// Whether `other` has the same content: in the stub build, the same held body (its kernel
    /// compares no geometry here).
    #[must_use]
    pub fn same_content(&self, other: &Body) -> bool {
        self.same_shape(other)
    }

    /// The walls among record faces `faces`, read by the kernel.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no surface.
    pub fn offset_walls(&self, _faces: &[usize], _any_of: &[usize], _limits: &WallLimits) -> Result<Vec<OffsetWall>> {
        refused("walls between faces")
    }

    /// How far a sheet made as a face's offset lies from that offset.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no surface.
    pub fn offset_sheet_bound(&self, _face: usize, _sheet: &Body, _sheet_face: usize, _depth: f64, _budget: f64) -> Result<Option<f64>> {
        refused("a sheet's distance from its offset")
    }

    /// The whole surface halfway through an analytic wall.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no surface.
    pub fn offset_mid_surface(&self, _face: usize, _span: &[usize], _inside: [f64; 3], _thickness: f64) -> Result<Option<(Body, [f64; 3])>> {
        refused("the surface halfway through a wall")
    }

    /// Whether points lie in the wall between two record faces.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no surface.
    pub fn offset_wall_holds(&self, _faces: [usize; 2], _thickness: f64, _points: &[[f64; 3]], _slack: f64) -> Result<bool> {
        refused("points in a wall")
    }

    /// Whether an open edge of the body is a circle lying whole within `tol` of a plane.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no curve.
    pub fn rim_on_plane(&self, _point: Vec3, _outward: Vec3, _tol: f64) -> Result<bool> {
        refused("whether a rim lies on a plane")
    }

    /// Identity of the solid: clones of a body share it, as they share the body its kernel holds.
    #[must_use]
    pub fn solid_id(&self) -> usize {
        Arc::as_ptr(&self.held).cast::<()>().addr()
    }

    /// Display colour from an imported file.
    #[must_use]
    pub fn color(&self) -> Option<[f32; 3]> {
        self.color
    }

    /// The same body with a display colour (finite channels only, each clamped to 0..=1), as the
    /// solidcore build keeps it.
    #[must_use]
    pub fn with_color(mut self, c: Option<[f32; 3]>) -> Body {
        self.color = c.filter(|c| c.iter().all(|x| x.is_finite())).map(|c| c.map(|x| x.clamp(0.0, 1.0)));
        self
    }

    /// The physical material a STEP export states for the body, if it is to state one.
    #[must_use]
    pub fn material(&self) -> Option<&PhysicalMaterial> {
        self.material.as_deref()
    }

    /// The same body with the physical material a STEP export is to state for it (`None`: none),
    /// as the solidcore build keeps it.
    #[must_use]
    pub fn with_material(mut self, m: Option<PhysicalMaterial>) -> Body {
        self.material = m.map(Arc::new);
        self
    }

    /// Its opacity, face colours, colour names and layer for export, if it has any.
    #[must_use]
    pub fn paint(&self) -> Option<&Paint> {
        self.paint.as_deref()
    }

    /// The same body with opacity, face colours, colour names and layer for export (`None`, or
    /// opaque with no face colours, no name and no layer, clears them), as the solidcore build
    /// keeps them.
    #[must_use]
    pub fn with_paint(mut self, p: Option<Paint>) -> Body {
        self.paint = p.and_then(Paint::cleaned).map(Arc::new);
        self
    }

    /// The history of the operation that made it, in the record's indices. The stub numbers no
    /// record of its own, so none (counted): its names are not exact, as for any body without one.
    #[must_use]
    pub fn history(&self) -> Option<&History> {
        unanswered("Body::history", None)
    }

    /// Where each face came from, for its name. No operation runs in the stub build, so no body
    /// has them.
    #[must_use]
    pub fn face_sources(&self) -> Option<&[Option<solidcraft_kernel_api::face_sources::FaceSource>]> {
        None
    }

    /// Whether it is a closed mesh body: a body another kernel holds is never a mesh.
    #[must_use]
    pub fn is_closed_mesh(&self) -> bool {
        false
    }

    /// The faces the kernel built fast and has not proved: the stub built none.
    #[must_use]
    pub fn unchecked_faces(&self) -> Vec<usize> {
        Vec::new()
    }

    /// Whether the forward ray from `origin` along `dir` meets its box: true where no box is
    /// known, as in the solidcore build, so a cull never skips it.
    #[must_use]
    pub fn ray_meets_exact_bounds(&self, _origin: Vec3, _dir: Vec3) -> bool {
        unanswered("Body::ray_meets_exact_bounds", true)
    }

    /// Whether every face is clear of the cylinder from `top` to `bottom`: not known without a
    /// kernel, so not clear.
    #[must_use]
    pub fn faces_clear_of_cylinder(&self, _top: Vec3, _bottom: Vec3, _radius: f64, _margin: f64) -> bool {
        unanswered("Body::faces_clear_of_cylinder", false)
    }

    /// Where each of `points` is (inside, outside or on it), as [`Body::classify_point`] says.
    ///
    /// # Errors
    /// The first point [`Body::classify_point`] refuses.
    pub fn classify_points(&self, points: &[Vec3]) -> Result<Vec<PointClass>> {
        points.iter().map(|p| self.classify_point(*p)).collect()
    }

    /// Points strictly inside its material, one under each of up to `max` faces: refused, the
    /// stub has no kernel to step under a face.
    ///
    /// # Errors
    /// Always: the stub's refusal.
    pub fn material_points(&self, _max: usize) -> Result<Vec<Vec3>> {
        refused("Body::material_points")
    }

    /// Points on its faces with the area each stands for: refused, the stub has no kernel to
    /// evaluate a face.
    ///
    /// # Errors
    /// Always: the stub's refusal.
    pub fn area_samples(&self, _spacing: f64, _max: usize, _part: solidcraft_kernel_api::AreaPart) -> Result<solidcraft_kernel_api::AreaSamples> {
        refused("Body::area_samples")
    }

    /// Face `face`'s surface exactly (canonical index), as its kernel gives it; `None` past the
    /// faces, or (counted) where its kernel gives none.
    #[must_use]
    pub fn face_exact(&self, face: usize) -> Option<solidcraft_kernel_api::FaceExact> {
        let id = self.numbered()?.1.face_id(face)?;
        match self.held.face_exact(id) {
            Some(Ok(exact)) => Some(exact),
            Some(Err(e)) => {
                log::warn!("the body {} holds gives no surface for face {face} ({e})", self.held.backend());
                None
            }
            None => unanswered("Body::face_exact", None),
        }
    }

    /// Edge `edge`'s curve exactly (canonical index), as its kernel gives it; `None` past the
    /// edges, or (counted) where its kernel gives none.
    #[must_use]
    pub fn edge_exact(&self, edge: usize) -> Option<solidcraft_kernel_api::EdgeExact> {
        let id = self.numbered()?.1.edge_id(edge)?;
        match self.held.edge_curve(id) {
            Some(Ok(curve)) => curve.exact().or_else(|| unanswered("Body::edge_exact", None)),
            Some(Err(e)) => {
                log::warn!("the body {} holds gives no curve for edge {edge} ({e})", self.held.backend());
                None
            }
            None => unanswered("Body::edge_exact", None),
        }
    }

    /// Edge `edge` when its curve is one straight line: the stub build reads no line from a
    /// curve, so none (counted).
    #[must_use]
    pub fn edge_line(&self, _edge: usize) -> Option<solidcraft_kernel_api::body_values::EdgeLine> {
        unanswered("Body::edge_line", None)
    }

    /// What kind of curve edge `edge` (canonical index) runs on, as its kernel gives it;
    /// [`EdgeCurveKind::Other`] past the edges, or (counted) where its kernel gives no curve.
    #[must_use]
    pub fn edge_curve_kind(&self, edge: usize) -> EdgeCurveKind {
        self.edge_curve(edge).map_or_else(|| unanswered("Body::edge_curve_kind", EdgeCurveKind::Other), |c| c.kind())
    }

    /// Inspect the curve, optional parameter form and interval given by the kernel.
    pub fn with_edge_exact<T>(&self, edge: usize, read: impl FnOnce(&Curve, Option<&Curve>, [f64; 2]) -> T) -> Option<T> {
        let exact = self.edge_exact(edge)?;
        Some(read(&exact.curve, exact.form.as_ref(), exact.interval))
    }

    /// Inspect the surface and optional parameter form given by the kernel.
    pub fn with_face_exact<T>(&self, face: usize, read: impl FnOnce(&Surface, Option<&Surface>) -> T) -> Option<T> {
        let exact = self.face_exact(face)?;
        Some(read(&exact.surface, exact.form.as_ref()))
    }

    /// The kernel's description of one UV curve in face topology order, if available.
    #[must_use]
    pub fn use_curve_info(&self, face: usize, loop_index: usize, use_index: usize) -> Option<UseCurveInfo> {
        let id = self.numbered()?.1.face_id(face)?;
        guard("edge use curve", || Ok(self.held.use_curve_info(id, loop_index, use_index))).ok()?
    }

    /// The kernel's UV point for this use at the supplied edge parameter, if available.
    #[must_use]
    pub fn use_curve_uv(&self, face: usize, loop_index: usize, use_index: usize, parameter: f64) -> Option<[f64; 2]> {
        if !parameter.is_finite() {
            return None;
        }
        let id = self.numbered()?.1.face_id(face)?;
        guard("edge use UV", || Ok(self.held.use_curve_uv(id, loop_index, use_index, parameter))).ok()?
    }

    /// Face `face`'s loops with each use's pcurve: no kernel gives pcurves, so the stub build
    /// refuses.
    ///
    /// # Errors
    /// Always, in the stub's words.
    pub fn face_pcurves(&self, _face: usize) -> Result<Vec<Vec<UsePcurve>>> {
        refused("a face's pcurves")
    }

    /// Edge `edge`'s tolerance: none in the stub build.
    #[must_use]
    pub fn edge_tolerance(&self, _edge: usize) -> Option<f64> {
        unanswered("Body::edge_tolerance", None)
    }

    /// Vertex `vertex`'s tolerance: none in the stub build.
    #[must_use]
    pub fn vertex_tolerance(&self, _vertex: usize) -> Option<f64> {
        unanswered("Body::vertex_tolerance", None)
    }

    /// A box on the parameters of face `face`'s surface (canonical index) that holds the whole face,
    /// as its kernel gives it; `None` past the faces, or (counted) where its kernel gives none.
    #[must_use]
    pub fn face_domain(&self, face: usize) -> Option<[[f64; 2]; 2]> {
        let id = self.numbered()?.1.face_id(face)?;
        match self.held.face_domain(id) {
            Some(Ok(domain)) => Some(domain),
            Some(Err(e)) => {
                log::warn!("the body {} holds gives no parameter box for face {face} ({e})", self.held.backend());
                None
            }
            None => unanswered("Body::face_domain", None),
        }
    }

    /// Whether face `face`'s (canonical index) normal out of the material is its surface's own
    /// ([`Body::face_exact`]), as its kernel gives it; `None` past the faces, or (counted) where
    /// its kernel gives none.
    #[must_use]
    pub fn face_sense(&self, face: usize) -> Option<bool> {
        let id = self.numbered()?.1.face_id(face)?;
        match self.held.face_sense(id) {
            Some(Ok(sense)) => Some(sense),
            Some(Err(e)) => {
                log::warn!("the body {} holds gives no side for face {face} ({e})", self.held.backend());
                None
            }
            None => unanswered("Body::face_sense", None),
        }
    }

    /// The face within `tol` of `p`, with its distance: none in the stub build.
    #[must_use]
    pub fn face_and_dist_at(&self, _p: Vec3, _tol: f64) -> Option<(f64, usize)> {
        unanswered("Body::face_and_dist_at", None)
    }

    /// Batched face picks are unavailable in the stub build.
    #[must_use]
    pub fn try_faces_at(&self, _points: &[Vec3], _tol: f64) -> Option<Vec<Option<usize>>> {
        unanswered("Body::try_faces_at", None)
    }

    /// Each face's box: none in the stub build.
    #[must_use]
    pub fn face_boxes(&self) -> Option<Vec<cad_geom::Aabb3>> {
        unanswered("Body::face_boxes", None)
    }

    /// No exact face boxes are available without a kernel.
    pub fn touches_within(&self, _other: &Body, _tol: f64) -> Result<Option<bool>> {
        unanswered("Body::touches_within", Ok(None))
    }

    /// Which faces' boxes lie within `tol` of `p`: none in the stub build.
    #[must_use]
    pub fn faces_near(&self, _p: Vec3, _tol: f64) -> Option<Vec<bool>> {
        unanswered("Body::faces_near", None)
    }

    /// Whether blends made in one call on `before` kept to their copies: never in the stub
    /// build, so the copies are blended one by one.
    #[must_use]
    pub fn blends_kept_apart_from(&self, _before: &Body, _copies: &[Vec<Vec3>], _reach: Option<f64>) -> bool {
        unanswered("Body::blends_kept_apart_from", false)
    }

    /// The face within `tol` of `p`: none in the stub build.
    #[must_use]
    pub fn face_at(&self, _p: Vec3, _tol: f64) -> Option<usize> {
        unanswered("Body::face_at", None)
    }

    /// The first face the ray from `origin` along `dir` hits: none in the stub build.
    #[must_use]
    pub fn raycast_face(&self, _origin: Vec3, _dir: Vec3) -> Option<(f64, usize)> {
        unanswered("Body::raycast_face", None)
    }

    /// A point inside face `face`.
    ///
    /// # Errors
    /// Always: the stub build numbers no faces.
    pub fn point_inside_face(&self, _face: usize) -> Result<Vec3> {
        refused("Body::point_inside_face")
    }

    /// A point inside each of `faces`, with the outward normal there.
    ///
    /// # Errors
    /// Always: the stub build numbers no faces.
    pub fn points_inside_faces(&self, _faces: &[usize]) -> Result<Vec<Option<(Vec3, Vec3)>>> {
        refused("Body::points_inside_faces")
    }

    /// The polylines of face `face`'s edges: none in the stub build.
    #[must_use]
    pub fn face_edge_polylines(&self, _face: usize) -> Vec<Vec<Vec3>> {
        unanswered("Body::face_edge_polylines", Vec::new())
    }

    /// Exact boundary queries require the geometry backend.
    pub fn planar_boundary_openings(&self, _face: usize, _plane: &cad_values::Plane, _eps: f64) -> Result<Vec<(f64, bool)>> {
        Err(KernelError::Invalid("pick the planar rim face".into()))
    }

    /// The face within `reach` of `p`.
    ///
    /// # Errors
    /// Always, in the stub build: it measures no face.
    pub fn face_within(&self, _p: Vec3, _reach: f64) -> Result<Option<usize>> {
        refused("the face within reach of a point")
    }

    /// Whether each of `points` has a face within `reach`.
    ///
    /// # Errors
    /// Always, in the stub build: it measures no face.
    pub fn points_within_faces(&self, _points: &[Vec3], _reach: f64) -> Result<Vec<bool>> {
        refused("the faces within reach of points")
    }

    /// The direction from edge `edge` into face `face`.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no face.
    pub fn edge_inward(&self, _edge: usize, _face: usize) -> Result<[f64; 3]> {
        refused("the direction from an edge into a face")
    }

    /// Whether it meets `other`.
    ///
    /// # Errors
    /// Always, in the stub build: it intersects no bodies.
    pub fn meets(&self, _other: &Body) -> Result<bool> {
        refused("whether two bodies meet")
    }

    pub fn apart_by(&self, _other: &Body, _reach: f64) -> Result<bool> {
        refused("whether two bodies meet")
    }

    /// Whether it meets each of `others`.
    ///
    /// # Errors
    /// Always, in the stub build: it intersects no bodies.
    pub fn meets_each(&self, _others: &[Body]) -> Result<Vec<bool>> {
        refused("whether bodies meet")
    }

    /// Where the ray from `origin` along `dir` first meets it, and how far.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no face.
    pub fn ray_meeting(&self, _origin: Vec3, _dir: Vec3) -> Result<Option<(Vec3, f64)>> {
        refused("where a ray meets the body")
    }

    /// Where `point` lies within face `face_index`'s outline.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no face.
    pub fn point_within_face_outline(&self, _face_index: usize, _point: Vec3, _tolerance: f64) -> Result<Option<Vec3>> {
        refused("whether a point lies within a face's outline")
    }

    /// How far face `face` strays from its plane within `zone`.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no face.
    pub fn face_plane_band(&self, _face: usize, _zone: f64) -> Result<Option<f64>> {
        refused("a face's band about its plane")
    }

    /// The body's edges as polylines, for finding the edge nearest a point: none in the stub
    /// build, which reads no edge's curve.
    #[must_use]
    pub fn edge_lines(&self) -> crate::EdgeLines {
        unanswered("edge_lines", crate::EdgeLines::default())
    }

    /// Every seam between two faces, each with its largest normal angle and curvature jump over
    /// `stations` stations.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no face.
    pub fn seam_extremes(&self, _stations: usize) -> Result<crate::SeamExtremes> {
        refused("seam extremes")
    }

    /// The same body: the stub keeps no shell certificates.
    ///
    /// # Errors
    /// None in the stub build.
    pub fn with_shell_certificate(self, _producer: u64) -> Result<Self> {
        Ok(self)
    }

    /// The number of open boundary edges.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no topology of its own.
    pub fn open_edge_count(&self) -> Result<usize> {
        refused("open boundary edges")
    }

    /// The edges that lie whole along an edge two other faces share.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no topology of its own.
    pub fn edges_on_shared_edges(&self, _tol: f64) -> Result<Vec<usize>> {
        refused("edges on shared edges")
    }

    /// Whether the body reads back in the kernel's own form.
    ///
    /// # Errors
    /// Always, in the stub build: it has no kernel form.
    pub fn native_form_check(&self) -> Result<()> {
        refused("reading the body back in the kernel's own form")
    }

    /// Why the kernel's own form refused the body when it was last sent there: never, in the
    /// stub build, which sends no body anywhere.
    #[must_use]
    pub fn native_refusal_why(&self) -> Option<&str> {
        None
    }

    /// Every contact between this body and `other` within `reach`.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no topology of its own.
    pub fn contacts_with(&self, _other: &Body, _reach: f64, _tol: f64) -> Result<Vec<solidcraft_kernel_api::op_values::Contact>> {
        refused("contacts")
    }

    /// The stretches of a run (its two ends `run`, the gap at them, the direction `air` into the
    /// open space over it) this body leaves open.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no topology of its own.
    pub fn open_stretches(
        &self,
        _run: [[f64; 3]; 2],
        _gap: [f64; 2],
        _air: [f64; 3],
        _tol: f64,
    ) -> Result<Vec<solidcraft_kernel_api::op_values::OpenStretch>> {
        refused("open stretches")
    }

    /// Exact plane sections labelled by record face.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no faces of its own.
    pub fn plane_sections(&self, _plane: &Plane) -> Result<Vec<(usize, solidcraft_kernel_api::record::brep::Curve, [f64; 2])>> {
        refused("plane sections")
    }

    /// Exact plane sections of the listed record faces only.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no faces of its own.
    pub fn selected_plane_sections(
        &self,
        _plane: &Plane,
        _faces: &[usize],
    ) -> Result<Vec<(usize, solidcraft_kernel_api::record::brep::Curve, [f64; 2])>> {
        refused("plane sections")
    }

    /// The nearest points of face `face` of this body and face `other_face` of `other` held to
    /// the plane through `origin` square to `along`, and their distance.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no faces of its own.
    pub fn nearest_in_section(
        &self,
        _face: usize,
        _other: &Body,
        _other_face: usize,
        _origin: [f64; 3],
        _along: [f64; 3],
        _tol: f64,
    ) -> Result<solidcraft_kernel_api::op_values::SectionNearest> {
        refused("nearest points in a section")
    }

    /// The display this body shows placed by a matrix, when it is a placed copy of another body:
    /// none in the stub build, which places no display.
    #[must_use]
    pub fn display_share(&self) -> Option<(DisplayShare, [[f64; 4]; 4])> {
        None
    }

    /// The same body showing `share`'s display placed by `t`: the stub build places no display,
    /// so the body as it is ([`Body::display_share`] stays `None`).
    #[must_use]
    pub fn with_display_share(self, _share: &DisplayShare, _t: [[f64; 4]; 4]) -> Body {
        self
    }

    /// Whether the body's tight bounding box is cached: the stub measures none, so never.
    #[doc(hidden)]
    #[must_use]
    pub fn has_cached_exact_bounds(&self) -> bool {
        false
    }

    /// Whether the body's mass properties are cached: the stub measures none, so never.
    #[doc(hidden)]
    #[must_use]
    pub fn has_cached_mass(&self) -> bool {
        false
    }

    /// Seed the cached mass properties and tight bounds from their bit patterns: the stub keeps
    /// no measure to seed, so it takes none (`false`, as for bits it refuses), and the cache misses.
    #[doc(hidden)]
    #[must_use]
    pub fn seed_cached_measure_bits(&self, _mass_bits: Option<[u64; 5]>, _bounds_bits: Option<[u64; 6]>) -> bool {
        false
    }

    /// Edge `edge` projected onto `plane`, reading a big net only within `nets`.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no edge's curve.
    pub fn projected_edge_within(
        &self,
        _plane: &Plane,
        _edge: usize,
        _limit: usize,
        _max_coord: f64,
        _nets: &mut usize,
    ) -> std::result::Result<Option<Vec<solidcraft_kernel_api::record::projection::Projection>>, solidcraft_kernel_api::projection::ProjectionRefused>
    {
        Err(solidcraft_kernel_api::projection::ProjectionRefused(format!("projecting an edge: {NO_KERNEL}")))
    }

    /// A weak identity for this body: it matches the same body as [`Body::same`] without
    /// keeping it alive.
    #[must_use]
    pub fn weak_identity(&self) -> WeakBodyIdentity {
        WeakBodyIdentity(Arc::downgrade(&self.held))
    }

    /// The mesh of `plan`, a plan [`Body::mesh_plan_shared`] made of this body.
    ///
    /// # Errors
    /// Always, in the stub build: it makes no plan.
    pub fn mesh_of(&self, _plan: &solidcraft_kernel_api::TessPlan) -> Result<Mesh> {
        refused("a mesh of a plan")
    }

    /// The body's tessellation plan at `t`, shared.
    ///
    /// # Errors
    /// Always, in the stub build: it plans no face.
    pub fn mesh_plan_shared(&self, _t: &MeshTolerance) -> Result<Arc<solidcraft_kernel_api::TessPlan>> {
        refused("a tessellation plan")
    }

    /// The body's tessellation plan at `t`.
    ///
    /// # Errors
    /// Always, in the stub build: it plans no face.
    pub fn mesh_plan(&self, _t: &MeshTolerance) -> Result<solidcraft_kernel_api::TessPlan> {
        refused("a tessellation plan")
    }

    /// [`Body::mesh_plan_shared`] and its mesh.
    ///
    /// # Errors
    /// Always, in the stub build: it plans no face.
    pub fn mesh_plan_and_mesh(&self, _t: &MeshTolerance) -> Result<(Arc<solidcraft_kernel_api::TessPlan>, Mesh)> {
        refused("a tessellation plan")
    }

    /// [`Body::mesh_plan_and_mesh`], finer within a box.
    ///
    /// # Errors
    /// Always, in the stub build: it plans no face.
    pub fn mesh_plan_and_mesh_finer_in(
        &self,
        _t: &MeshTolerance,
        _finer: &MeshTolerance,
        _within: &cad_geom::Aabb3,
    ) -> Result<(Arc<solidcraft_kernel_api::TessPlan>, Mesh)> {
        refused("a tessellation plan")
    }

    /// The display plan a GPU viewport evaluates at `t`: none in the stub build, whose faces are
    /// numbered canonically rather than as the holding kernel's plan numbers them, so the viewport
    /// draws the body's mesh, as the solidcore build does for such a body.
    #[must_use]
    pub fn display_plan(&self, _t: &MeshTolerance) -> Option<Arc<dyn solidcraft_kernel_api::DisplayPlan>> {
        None
    }

    /// The fan diagonals of a mesh body: none, as the stub build has no mesh bodies.
    #[must_use]
    pub fn fan_diagonals(&self) -> Option<&[[u32; 2]]> {
        None
    }

    /// Each edge's two ends, in record order.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no edge's curve.
    pub fn edge_ends(&self, _tol: f64) -> Result<Vec<[Vec3; 2]>> {
        refused("edge ends")
    }

    /// How far `q` lies from `p` measured across a surface whose nearest point to `p` is `foot`:
    /// unanswered (NaN) in the stub build.
    #[must_use]
    pub fn distance_across_surface(_p: Vec3, _foot: Vec3, _q: Vec3) -> f64 {
        unanswered("distance_across_surface", f64::NAN)
    }

    /// A flat mesh body from packed coordinates, with its shared-vertex source.
    ///
    /// # Errors
    /// Always, in the stub build: it makes no body.
    pub fn from_packed_flat_mesh_indexed(_positions: Arc<[f64]>, _triangles: Arc<[u32]>) -> Result<(Body, Vec<f64>, Vec<u32>)> {
        refused("a mesh body")
    }

    /// A mesh body from the packed coordinates, corner normals and fan diagonals a design stores.
    ///
    /// # Errors
    /// Always, in the stub build: it makes no body.
    pub fn from_packed_mesh_with_fan_diagonals(
        _positions: &[[f64; 3]],
        _triangles: &[[u32; 3]],
        _normals: &[[f64; 9]],
        _fan_diagonals: &[u32],
    ) -> Result<Body> {
        refused("a mesh body")
    }
}

/// A weak identity for a [`Body`] ([`Body::weak_identity`]): matches the same body as
/// [`Body::same`] without keeping the body its kernel holds alive, while preventing pointer reuse
/// as long as this key lives.
#[derive(Clone, Debug)]
pub struct WeakBodyIdentity(std::sync::Weak<dyn HeldBody>);

impl WeakBodyIdentity {
    /// Whether the body its kernel holds is still alive anywhere.
    #[must_use]
    pub fn is_alive(&self) -> bool {
        self.0.strong_count() > 0
    }

    /// Whether `body` is the same body as the one this identity came from ([`Body::same`]).
    #[must_use]
    pub fn matches(&self, body: &Body) -> bool {
        self.0.upgrade().is_some_and(|held| Arc::ptr_eq(&held, &body.held))
    }
}

/// A placed body's shared display: the body whose display its copies would show. The stub build
/// places no display, so no body shows one ([`Body::with_display_share`] keeps the body as it is).
#[derive(Clone)]
pub struct DisplayShare(Arc<Body>);

impl std::fmt::Debug for DisplayShare {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("DisplayShare").field(&self.id()).finish()
    }
}

impl DisplayShare {
    /// The display `original` shows, for its placed copies to share.
    #[must_use]
    pub fn new(original: Body) -> Self {
        DisplayShare(Arc::new(original))
    }

    /// The body whose display the copies show.
    #[must_use]
    pub fn original(&self) -> &Body {
        &self.0
    }

    /// Identity: copies that show the same display have the same id.
    #[must_use]
    pub fn id(&self) -> usize {
        Arc::as_ptr(&self.0) as usize
    }
}

/// `plan` moved by the rotation and translation `m`. The stub build makes no plan
/// ([`Body::mesh_plan_shared`] refuses), so none reaches this; it gives `plan` back unmoved.
#[must_use]
pub fn transformed_plan(plan: &solidcraft_kernel_api::TessPlan, _m: &[[f64; 4]; 4]) -> solidcraft_kernel_api::TessPlan {
    unanswered("transformed_plan", plan.clone())
}

impl Body {
    /// The points of face `face`'s surface nearest each of `points`, in order, as the kernel
    /// holding the body answers ([`solidcraft_kernel_api::HeldBody::face_surface_points`]).
    ///
    /// # Errors
    /// A face past the body's, and where its kernel gives no topology or no answer (an error, or
    /// an answer of the wrong length): the stub reads no record.
    pub fn face_surface_points(&self, face: usize, points: &[[f64; 3]]) -> Result<Vec<Option<[f64; 3]>>> {
        const WHAT: &str = "a face's surface points";
        let Some(id) = self.numbered().and_then(|(_, n)| n.face_id(face)) else { return refused(WHAT) };
        match self.held.face_surface_points(id, points) {
            Some(Ok(given)) if given.len() == points.len() => Ok(given),
            Some(Ok(given)) => Err(KernelError::Failed(format!("{WHAT}: {} gives {} for {} points", self.held.backend(), given.len(), points.len()))),
            Some(Err(e)) => Err(KernelError::Failed(format!("{WHAT}: {e}"))),
            None => refused(WHAT),
        }
    }
}

/// The surface of face `face` (in face order), if it is one of the analytic kinds, as the
/// kernel that holds the body gives it; `None` past the faces or where its kernel gives none.
#[must_use]
pub fn face_surface(b: &Body, face: usize) -> Option<FaceSurface> {
    let id = b.numbered()?.1.face_id(face)?;
    match b.held.face_surface(id)? {
        Ok(s) => FaceSurface::from_held(s),
        Err(e) => {
            log::warn!("the body {} holds gives no surface for face {face} ({e})", b.held.backend());
            None
        }
    }
}

/// The closest points between faces `faces` of `a` and faces `to` of `b`.
///
/// # Errors
/// Always, in the stub build: it measures no face.
pub fn faces_closest(_a: &Body, _faces: &[usize], _b: &Body, _to: &[usize]) -> Result<Option<BodyDistance>> {
    refused("the closest points between faces")
}

/// What a hole leaves standing, where it is less than was asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HoleWall {
    /// The thinnest wall beside the hole, in mm; 0 where the hole breaks out through its side.
    pub side: Option<f64>,
    /// The thinnest floor past the end of a blind hole, in mm.
    pub floor: Option<f64>,
}

/// The least material `body` has beside and under a hole of this `outline`.
///
/// # Errors
/// Always, in the stub build: it measures no face.
pub fn hole_wall(_body: &Body, _start: Vec3, _dir: Vec3, _outline: &[[f64; 2]], _through: bool, _least: f64) -> Result<HoleWall> {
    refused("the wall beside a hole")
}

/// Where the straight line from `from` to `to` runs in the material of `body`.
///
/// # Errors
/// Always, in the stub build: it measures no face.
pub fn solid_along(_body: &Body, _from: Vec3, _to: Vec3) -> Result<Vec<[f64; 2]>> {
    refused("the material along a line")
}

/// Whether faces `faces` of `a` and faces `to` of `b` come within `reach` of each other.
///
/// # Errors
/// Always, in the stub build: it measures no face.
pub fn faces_within(_a: &Body, _faces: &[usize], _b: &Body, _to: &[usize], _reach: f64) -> Result<Option<bool>> {
    refused("whether faces come within a distance of each other")
}

/// A body made ready for distance queries. The stub build keeps the body's mesh, where it is
/// placed and its chord tolerance, which give the box around the body, and answers no exact query
/// ([`body_distance`], [`overlap_witness`]).
pub struct DistanceShape<'a> {
    body: std::marker::PhantomData<&'a Body>,
    mesh: &'a solidcraft_kernel_api::Mesh,
    mesh_transform: Option<[[f64; 4]; 4]>,
    chord: f64,
}

impl<'a> DistanceShape<'a> {
    /// `mesh` is `body`'s mesh, within `chord` (mm) of its faces.
    pub fn new(_body: &'a Body, mesh: &'a solidcraft_kernel_api::Mesh, chord: f64) -> DistanceShape<'a> {
        let chord = if chord.is_finite() && chord > 0.0 { chord } else { 0.0 };
        DistanceShape { body: std::marker::PhantomData, mesh, mesh_transform: None, chord }
    }

    /// [`DistanceShape::new`] from a prebuilt triangle hierarchy of the mesh placed by
    /// `mesh_transform`: the stub keeps no hierarchy (it answers no mesh query), but keeps the
    /// placement, so its box is the placed mesh's, as solidcore's is.
    pub fn with_triangle_set<S>(
        body: &'a Body,
        mesh: &'a solidcraft_kernel_api::Mesh,
        mesh_transform: Option<[[f64; 4]; 4]>,
        set: S,
        chord: f64,
    ) -> DistanceShape<'a> {
        let _ = set;
        DistanceShape { mesh_transform, ..Self::new(body, mesh, chord) }
    }

    /// [`DistanceShape::with_triangle_set`] with a hierarchy another shape may hold too: the stub
    /// keeps neither.
    pub fn with_shared_triangle_set<S>(
        body: &'a Body,
        mesh: &'a solidcraft_kernel_api::Mesh,
        mesh_transform: Option<[[f64; 4]; 4]>,
        set: std::sync::Arc<S>,
        chord: f64,
    ) -> DistanceShape<'a> {
        Self::with_triangle_set(body, mesh, mesh_transform, set, chord)
    }

    /// Rough heap footprint of what this shape holds: nothing past the borrowed mesh in the stub.
    #[must_use]
    pub fn estimated_bytes(&self) -> usize {
        0
    }

    /// The nearest points of the two meshes, if they come within `limit`: unanswered, as the stub
    /// keeps no triangle hierarchy to search.
    #[must_use]
    pub fn mesh_closest(&self, other: &DistanceShape, limit: f64) -> Option<solidcraft_kernel_api::body_values::MeshClosest> {
        let _ = (other, limit);
        unanswered("DistanceShape::mesh_closest", None)
    }

    /// The box around the body: its mesh's, grown by the chord tolerance.
    pub fn bounds(&self) -> cad_geom::Aabb3 {
        self.mesh_bounds().inflated(self.chord)
    }

    /// The box around the mesh's finite positions, where the mesh is placed.
    pub fn mesh_bounds(&self) -> cad_geom::Aabb3 {
        let placed = |p: solidcraft_kernel_api::record::Vec3| match &self.mesh_transform {
            Some(m) => {
                let [x, y, z] = cad_geom::affine::apply_point(m, [p.x, p.y, p.z]);
                solidcraft_kernel_api::record::Vec3::new(x, y, z)
            }
            None => p,
        };
        self.mesh.positions.iter().copied().map(placed).filter(|p| p.is_finite()).collect()
    }

    /// How far the mesh may lie from the faces (mm).
    pub fn chord(&self) -> f64 {
        self.chord
    }
}

/// The surface face `face` of `b` lies on, as its kernel labels it.
fn held_surface(b: &Body, face: usize) -> Option<solidcraft_kernel_api::HeldSurface> {
    let id = b.numbered()?.1.face_id(face)?;
    b.held.face_surface(id)?.ok()
}

/// What kind of surface face `face` of `b` lies on, as its kernel gives it: an analytic surface
/// whose numbers are well formed, a spline, or another face (past the faces, or where its kernel
/// gives none).
#[must_use]
pub fn face_surface_kind(b: &Body, face: usize) -> FaceSurfaceKind {
    match held_surface(b, face) {
        Some(held) => match (FaceSurface::from_held(held), held) {
            (Some(surface), _) if surface.well_formed() => FaceSurfaceKind::Analytic(surface),
            (None, solidcraft_kernel_api::HeldSurface::Spline) => FaceSurfaceKind::Spline,
            _ => FaceSurfaceKind::Other,
        },
        None => FaceSurfaceKind::Other,
    }
}

/// [`face_surface_kind`], given what [`face_surface`] found for the face.
#[must_use]
pub fn face_surface_kind_of_found(b: &Body, face: usize, found: Option<FaceSurface>) -> FaceSurfaceKind {
    match found {
        Some(surface) if surface.well_formed() => FaceSurfaceKind::Analytic(surface),
        Some(_) => FaceSurfaceKind::Other,
        None => match held_surface(b, face) {
            Some(solidcraft_kernel_api::HeldSurface::Spline) => FaceSurfaceKind::Spline,
            _ => FaceSurfaceKind::Other,
        },
    }
}

/// For each ray, each body's first hit: every one refused, as the stub fires no ray.
#[must_use]
pub fn fire_rays_at(bodies: &[&Body], rays: &[(Vec3, Vec3)], _nearest: bool) -> Vec<Vec<BodyRayHit>> {
    rays.iter().map(|_| (0..bodies.len()).map(|body| BodyRayHit { body, hit: refused("a ray's first hit") }).collect()).collect()
}

/// The closest points between edges `edges` of `a` and the members `to` of `b`.
///
/// # Errors
/// Always, in the stub build: it measures no edge.
pub fn edges_closest(_a: &Body, _edges: &[usize], _b: &Body, _to: Members) -> Result<Option<BodyDistance>> {
    refused("the closest points between edges")
}

/// Edge `edge` of `record` when its curve is one straight line: unanswered, as the stub reads no
/// curve.
#[must_use]
pub fn edge_line(_record: &solidcraft_kernel_api::record::brep::Brep, _edge: usize) -> Option<EdgeLine> {
    unanswered("edge_line", None)
}

/// The curvature comb of edge `edge`, `density` teeth along it.
///
/// # Errors
/// Always, in the stub build: it reads no curvature.
pub fn edge_comb(_body: &Body, _edge: usize, _density: usize) -> Result<Vec<CombTooth>> {
    refused("a curvature comb")
}

/// The smallest radius of curvature of face `face` and where it is, or `None` for a face that
/// does not bend.
///
/// # Errors
/// Always, in the stub build: it reads no curvature.
pub fn face_min_radius(_body: &Body, _face: usize) -> Result<Option<(f64, Vec3)>> {
    refused("a face's smallest radius")
}

/// The curvature comb of face `face` along the iso line `line`, `density` teeth along it.
///
/// # Errors
/// Always, in the stub build: it reads no curvature.
pub fn iso_comb(_body: &Body, _face: usize, _line: &solidcraft_kernel_api::op_values::IsoLine, _density: usize) -> Result<Vec<CombTooth>> {
    refused("a curvature comb")
}

/// The faces that run on tangentially from `faces` within `angle`.
///
/// # Errors
/// Always, in the stub build: it reads no face.
pub fn tangent_face_chain_of_faces(_body: &Body, _faces: &[usize], _angle: f64) -> Result<Vec<usize>> {
    refused("a face chain")
}

/// The faces that run on tangentially from `faces` within `angle`, and the edges left undecided.
///
/// # Errors
/// Always, in the stub build: it reads no face.
pub fn tangent_face_chain_and_undecided(_body: &Body, _faces: &[usize], _angle: f64) -> Result<(Vec<usize>, Vec<usize>)> {
    refused("a face chain")
}

/// Whether two prisms are proved the same shape: undecided (`None`), as for a body the comparison
/// can't take.
///
/// # Errors
/// None in the stub build.
pub fn certified_prism_equivalent(_a: &Body, _b: &Body) -> Result<Option<bool>> {
    Ok(unanswered("certified_prism_equivalent", None))
}

/// The four points a symmetric offset is probed at: unanswered, points no caller takes for an
/// answer (NaN).
#[must_use]
pub fn symmetric_offset_probe_points(_base: Vec3, _n: Vec3, _start: f64, _d: f64, _near_limit: f64) -> [Vec3; 4] {
    let nan = Vec3::new(f64::NAN, f64::NAN, f64::NAN);
    unanswered("symmetric_offset_probe_points", [nan; 4])
}

/// The circular edge of `b` point `p` picks, of the edges in `among`, with its distance.
///
/// # Errors
/// Always, in the stub build: it reads no edge.
pub fn circle_edge_at(_b: &Body, _p: Vec3, _reach: f64, _among: &[usize]) -> Result<Option<(usize, f64)>> {
    refused("a circle edge at a point")
}

/// Edge `edge`'s circle with its axis out of the body, if it is one.
///
/// # Errors
/// Always, in the stub build: it reads no edge.
pub fn rim_circle(_b: &Body, _edge: usize) -> Result<Option<RimCircle>> {
    refused("a rim's circle")
}

/// The least setback that builds a fillet's corner at `at` of radius `radius`.
///
/// # Errors
/// Always, in the stub build: it builds no corner.
pub fn fillet_least_setback(_body: &Body, _at: Vec3, _radius: f64) -> Result<Option<f64>> {
    refused("the least setback of a fillet corner")
}

/// Whether the line through `o` along `d` meets the box `b`: unanswered (`false`), as the stub
/// has no maths for it.
#[must_use]
pub fn line_meets_box(_b: &cad_geom::Aabb3, _o: Vec3, _d: Vec3) -> bool {
    unanswered("line_meets_box", false)
}

/// The angle a loft's arrow handle turns to under the pointer's ray: unanswered.
#[must_use]
pub fn loft_arrow_angle(_origin: Vec3, _ray: Vec3, _foot: Vec3, _direction: Vec3, _side: Vec3) -> Option<f64> {
    unanswered("loft_arrow_angle", None)
}

/// A joint offset's in-plane axes and the map of its offsets, as `solidcraft_kernel::joint_offset`:
/// the stub has no maths for them, so both refuse.
pub mod joint_offset {
    use super::refused;
    use crate::Result;

    /// The two in-plane axes of a joint offset on a face with normal `normal`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn joint_offset_axes(_normal: [f64; 3]) -> Result<[[f64; 3]; 2]> {
        refused("a joint offset's axes")
    }

    /// The map of a joint offset's in-plane values under `a_frame`, `sign` the side.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn joint_offset_map(_a_frame: &[[f64; 4]; 4], _sign: f64) -> Result<[[f64; 2]; 2]> {
        refused("a joint offset's map")
    }
}

/// Whether two solid bodies share no interior volume: undecided (`None`), as for a body the
/// kernel can't take, since the stub reads none.
#[must_use]
pub fn interiors_disjoint(_a: &Body, _b: &Body) -> Option<bool> {
    unanswered("interiors_disjoint", None)
}

/// The minimum distance between the bodies of `a` and `b`, when it is within `limit`.
///
/// # Errors
/// Always, in the stub build: it measures no body.
pub fn body_distance(_a: &DistanceShape, _b: &DistanceShape, _limit: f64) -> Result<Option<BodyDistance>> {
    refused("the distance between bodies")
}

/// Stub of a solid whose gaps are measured at many placements.
pub struct GapSolid;

impl GapSolid {
    pub fn new(_body: &Body) -> Self {
        Self
    }
}

/// Stub of the bounded gap query between placed B-rep bodies.
pub fn solid_gap_at(
    _a: (&GapSolid, &[[f64; 4]; 4]),
    _b: (&GapSolid, &[[f64; 4]; 4]),
    _precision: f64,
    _cutoff: f64,
    _settle: (f64, usize),
    _remaining: &mut usize,
) -> Result<solidcraft_kernel_api::body_values::BodyGap> {
    refused("the gap between solids")
}

/// [`body_distance`] once its mesh query has found `m` (`DistanceShape::mesh_closest`).
///
/// # Errors
/// Always, in the stub build: it measures no body.
pub fn body_distance_from_mesh(_a: &DistanceShape, _b: &DistanceShape, _m: solidcraft_kernel_api::body_values::MeshClosest) -> Result<BodyDistance> {
    refused("the distance between bodies")
}

/// Contact tests ([`Body::meets`]) of many pairs among the same bodies, sharing their meshes. The
/// stub build meshes nothing, so it keeps nothing and refuses every test.
pub struct ContactMeshes<'a> {
    bodies: Vec<&'a Body>,
}

impl<'a> ContactMeshes<'a> {
    /// For the contact tests of `pairs`, positions in `bodies`.
    #[must_use]
    pub fn new(bodies: Vec<&'a Body>, _pairs: &[(usize, usize)]) -> Self {
        ContactMeshes { bodies }
    }

    /// Whether bodies `i` and `j` meet, as [`Body::meets`] answers it.
    ///
    /// # Errors
    /// Always, in the stub build: it intersects no bodies.
    pub fn meets(&self, i: usize, j: usize) -> Result<bool> {
        match (self.bodies.get(i), self.bodies.get(j)) {
            (Some(a), Some(b)) => a.meets(b),
            _ => Err(KernelError::Invalid(format!("contact test: no bodies {i} and {j}"))),
        }
    }

    /// A listed pair done with, or not tested after all. The stub keeps no meshes for it.
    pub fn skip(&self, _i: usize, _j: usize) {}
}

/// A point inside both bodies of `a` and `b`, when their interiors overlap.
///
/// # Errors
/// Always, in the stub build: it measures no body.
pub fn overlap_witness(_a: &DistanceShape, _b: &DistanceShape) -> Result<Option<Vec3>> {
    refused("an overlap between bodies")
}

/// The first two of `bodies` that are solids sharing material.
///
/// # Errors
/// Always, in the stub build: it measures no body.
pub fn first_overlap(_bodies: &[&Body], _tol: f64) -> Result<Option<[usize; 2]>> {
    refused("an overlap between bodies")
}

/// Whether two pieces of `body` share material.
///
/// # Errors
/// Always, in the stub build: it measures no body.
pub fn pieces_overlap(_body: &Body, _tol: f64) -> Result<bool> {
    refused("an overlap between a body's pieces")
}

/// Why a shared part of this volume and box can't be that of two bodies of these volumes and
/// boxes: always given in the stub build, which measures no body.
pub fn overlap_out_of_bounds(_volume: f64, _bbox: &cad_geom::Aabb3, _a: (f64, &cad_geom::Aabb3), _b: (f64, &cad_geom::Aabb3)) -> Option<String> {
    Some(NO_KERNEL.into())
}

/// How many of the smaller body's faces [`whole_body_overlap_contradicted`] probes under at most.
pub const WHOLE_BODY_PROBE_FACES: usize = 64;

/// Why a shared part as big as the smaller of two bodies can't be theirs: always given in the
/// stub build, which classifies no point.
pub fn whole_body_overlap_contradicted(_volume: f64, _centroid: Vec3, _volumes: (f64, f64), _a: &Body, _b: &Body) -> Option<String> {
    Some(NO_KERNEL.into())
}

/// Every planar face of `body` lying in `plane` within `tolerance`.
///
/// # Errors
/// Always, in the stub build: it reads no face.
pub fn planar_faces_on(_body: &Body, _plane: &Plane, _tolerance: f64) -> Result<Vec<PlanarFaceOn>> {
    refused("planar faces on a plane")
}

/// The seam edges `picks` mean.
///
/// # Errors
/// Always, in the stub build: it reads no edge.
pub fn pick_edges(_body: &Body, _picks: &[EdgePick]) -> Result<Vec<usize>> {
    refused("continuity picks")
}

/// The continuity of the seams `edges` of `body`.
///
/// # Errors
/// Always, in the stub build: it measures no seam.
pub fn seam_diagnostics(_body: &Body, _edges: &[usize], _samples: usize, _tolerances: ContinuityTolerances) -> Result<ContinuityReport> {
    refused("continuity")
}

/// The points of the edges that continue the edges `picks` take tangentially.
///
/// # Errors
/// Always, in the stub build: it reads no edge.
pub fn tangent_chain(_body: &Body, _picks: &[Vec3]) -> Result<Vec<Vec3>> {
    refused("a tangent chain")
}

/// [`tangent_chain`] as edge indices.
///
/// # Errors
/// Always, in the stub build: it reads no edge.
pub fn tangent_chain_edges(_body: &Body, _picks: &[Vec3]) -> Result<Vec<usize>> {
    refused("a tangent chain")
}

/// Resolve measured stations for a variable fillet.
///
/// # Errors
/// The stub kernel cannot measure edges.
pub fn fillet_stations(
    _body: &Body,
    _edges: &[usize],
    _start: Vec3,
    _stations: &[solidcraft_kernel_api::op_values::FilletStation],
    _smooth: bool,
) -> Result<(f64, Vec<Option<f64>>)> {
    refused("a variable fillet")
}

/// Ordered edge directions and radius spline intervals for an open tangent chain.
///
/// # Errors
/// Always, in the stub build: it reads no edge.
pub fn fillet_chain_spans(_body: &Body, _edges: &[usize], _start: Vec3) -> Result<Vec<solidcraft_kernel_api::op_values::FilletChainSpan>> {
    refused("a tangent chain")
}

/// [`tangent_chain`] of each of `groups`, each point with its edge's index.
///
/// # Errors
/// Always, in the stub build: it reads no edge.
pub fn tangent_chains(_body: &Body, _groups: &[Vec<Vec3>]) -> Result<Vec<Vec<(usize, Vec3)>>> {
    refused("a tangent chain")
}

/// Whether the tangent chain of the edge at `pick` closes on itself.
///
/// # Errors
/// Always, in the stub build: it reads no edge.
pub fn tangent_chain_closes(_body: &Body, _pick: Vec3) -> Result<bool> {
    refused("a tangent chain")
}

/// Points along each edge of the tangent chain past the picked edges.
///
/// # Errors
/// Always, in the stub build: it reads no edge.
pub fn tangent_chain_beyond_points(_body: &Body, _picks: &[Vec3], _per_edge: usize) -> Result<Vec<Vec<Vec3>>> {
    refused("a tangent chain")
}

/// Whether `a` and `b` share area: counted, and not decided, in the stub build.
#[must_use]
pub fn regions_overlap(_a: &Region2, _b: &Region2, _eps: f64) -> Option<bool> {
    unanswered("regions_overlap", None)
}

/// `a` combined with `b` by `op`.
///
/// # Errors
/// Always, in the stub build.
pub fn boolean(_a: &Body, _b: &Body, _op: BoolOp) -> Result<Option<Body>> {
    refused("boolean")
}

/// `body` cut by `tools` one after the other.
///
/// # Errors
/// Always, in the stub build.
pub fn cut_in_turn(_body: &Body, _tools: &[&Body]) -> Result<Vec<Option<Body>>> {
    refused("cuts")
}

/// The union of `bodies`.
///
/// # Errors
/// Always, in the stub build.
pub fn union_all(_bodies: &[&Body]) -> Result<Body> {
    refused("union")
}

/// A mesh body from triangles (`positions` in mm).
///
/// # Errors
/// Always, in the stub build.
pub fn mesh_body(_positions: &[Vec3], _triangles: &[[u32; 3]]) -> Result<Body> {
    refused("mesh body")
}

/// A mesh body from triangles with independent shading normals per triangle corner.
///
/// # Errors
/// Always, in the stub build.
pub fn mesh_body_with_normals(_positions: &[Vec3], _triangles: &[[u32; 3]], _normals: &[[Vec3; 3]]) -> Result<Body> {
    refused("mesh body")
}

/// The tolerance a body of size `size` is displayed at: a chord of a thousandth of it, at least a
/// micron, and [`solidcraft_kernel_api::DISPLAY_ANGLE`] ([`MeshTolerance::display_of`], as the
/// solidcore build's).
#[must_use]
pub fn display_tolerance(size: f64) -> MeshTolerance {
    MeshTolerance::display_of(size)
}

/// A mesh body from triangles with their corner normals and the fan diagonals a reader marked.
///
/// # Errors
/// Always, in the stub build.
pub fn mesh_body_with_fan_diagonals(
    _positions: &[Vec3],
    _triangles: &[[u32; 3]],
    _normals: &[[Vec3; 3]],
    _fan_diagonals: &[[u32; 2]],
) -> Result<Body> {
    refused("mesh body")
}

/// `body` in the native encoding the model cache keeps.
///
/// # Errors
/// Always, in the stub build: it holds no body to encode.
pub fn encode_native_body(_body: &Body) -> Result<Vec<u8>> {
    refused("encoding a body")
}

/// What a body's encoding is written from, as the solidcore build's `EncodedIdentity`: in the
/// stub build, which encodes no body, the body held.
#[derive(Clone, Debug)]
pub struct EncodedIdentity(WeakBodyIdentity, usize);

impl EncodedIdentity {
    /// Whether `body` is the body this identity came from.
    #[must_use]
    pub fn matches(&self, body: &Body) -> bool {
        self.0.matches(body)
    }

    /// Whether the body this identity came from is still alive anywhere.
    #[must_use]
    pub fn is_alive(&self) -> bool {
        self.0.is_alive()
    }

    /// The body's [`Body::solid_id`] when the identity was taken.
    #[must_use]
    pub fn bucket(&self) -> usize {
        self.1
    }
}

/// The [`EncodedIdentity`] of `body`.
#[must_use]
pub fn encoded_identity(body: &Body) -> EncodedIdentity {
    EncodedIdentity(body.weak_identity(), body.solid_id())
}

/// A coarse mesh of `body` (finer with `detail`, 1-8) charged to `remaining` triangles.
///
/// # Errors
/// Always, in the stub build: it meshes no body, and charges nothing to `remaining`.
pub fn native_preview_mesh(_body: &Body, _detail: usize, _remaining: &mut usize) -> Result<Mesh> {
    refused("a preview mesh of the body")
}

/// `m` placed by the rigid matrix `t`: in the stub build, nothing, as for a matrix that is not a
/// rotation and translation (the stub reads no placement).
#[must_use]
pub fn placed_mesh(_m: &Mesh, _t: &[[f64; 4]; 4]) -> Option<Mesh> {
    unanswered("placed_mesh", None)
}

/// The box with corners `a` and `b`.
///
/// # Errors
/// Always, in the stub build.
pub fn box_solid(_a: Vec3, _b: Vec3) -> Result<Body> {
    refused("box")
}

/// A cylinder.
///
/// # Errors
/// Always, in the stub build.
pub fn cylinder(_base: Vec3, _axis: Vec3, _radius: f64, _height: f64) -> Result<Body> {
    refused("cylinder")
}

/// `body` moved by the affine map `m`.
///
/// # Errors
/// Always, in the stub build.
pub fn transform_matrix(_body: &Body, _m: [[f64; 4]; 4]) -> Result<Body> {
    refused("transform")
}

/// Faces `faces` of `body` offset by `distance`.
///
/// # Errors
/// Always, in the stub build.
pub fn offset_surface(_body: &Body, _faces: &[usize], _distance: f64, _tolerance: f64) -> Result<Body> {
    refused("offset")
}

/// Faces `faces` of `body` offset by `distance`, their sharp edges as `corners` says, with the
/// faces moved apart that could not be joined.
///
/// # Errors
/// Always, in the stub build.
pub fn offset_surface_with(
    _body: &Body,
    _faces: &[usize],
    _distance: f64,
    _tolerance: f64,
    _corners: solidcraft_kernel_api::OffsetCorners,
) -> Result<(Body, Vec<solidcraft_kernel_api::OffsetKeptApart>)> {
    refused("offset")
}

/// Two faces of `body` whose offsets in `moved` cross each other.
///
/// # Errors
/// Always, in the stub build.
pub fn offsets_that_cross(_body: &Body, _moved: &Body) -> Result<Option<solidcraft_kernel_api::OffsetsCross>> {
    refused("offset")
}

/// The sheet `body` thickened.
///
/// # Errors
/// Always, in the stub build.
pub fn thicken(_body: &Body, _thickness: f64, _symmetric: bool) -> Result<Body> {
    refused("thicken")
}

/// `body` split by face `face` of `sheet` where it cuts.
///
/// # Errors
/// Always, in the stub build.
pub fn split_body_by_sheet_where_it_cuts(_body: &Body, _sheet: &Body, _face: usize) -> Result<Option<Vec<Body>>> {
    refused("split")
}

/// The point of `b`'s members `to` closest to `p`.
///
/// # Errors
/// Always, in the stub build.
pub fn point_closest(_p: Vec3, _b: &Body, _to: Members) -> Result<Option<BodyDistance>> {
    refused("closest point")
}

/// The point of `b` farthest from `p`.
///
/// # Errors
/// Always, in the stub build.
pub fn point_farthest(_p: Vec3, _b: &Body) -> Result<Option<BodyDistance>> {
    refused("farthest point")
}

/// The points of `body`'s members `to` and of the segment closest to each other.
///
/// # Errors
/// Always, in the stub build.
pub fn segment_closest(_start: Vec3, _end: Vec3, _body: &Body, _to: Members) -> Result<Option<BodyDistance>> {
    refused("closest point")
}

/// The points of `path` and of `body`'s members `to` closest to each other.
///
/// # Errors
/// Always, in the stub build.
pub fn path_closest(_path: &[crate::PathSeg], _body: &Body, _to: Members) -> Result<Option<BodyDistance>> {
    refused("closest point")
}

/// The points of two paths closest to each other.
///
/// # Errors
/// Always, in the stub build.
pub fn paths_closest(_a: &[crate::PathSeg], _b: &[crate::PathSeg]) -> Result<BodyDistance> {
    refused("closest point")
}

/// The point of `path` closest to `p`.
///
/// # Errors
/// Always, in the stub build.
pub fn path_point_closest(_path: &[crate::PathSeg], _p: Vec3) -> Result<BodyDistance> {
    refused("closest point")
}

/// `body`'s faces seen along `plane`'s normal.
///
/// # Errors
/// Always, in the stub build: it reads no face.
pub fn parallel_faces(_body: &Body, _plane: &Plane) -> Result<solidcraft_kernel_api::ParallelFaces> {
    refused("parallel faces")
}

/// The regions where `plane` cuts `body`.
///
/// # Errors
/// Always, in the stub build.
pub fn plane_section_regions(_body: &Body, _plane: &Plane, _tolerance: f64) -> Result<Vec<Region2>> {
    refused("plane section")
}

/// The regions where `plane` cuts `body`, kept to what every one of `half_spaces` keeps.
///
/// # Errors
/// Always, in the stub build.
pub fn plane_section_regions_within(_body: &Body, _plane: &Plane, _half_spaces: &[(Vec3, Vec3)], _tolerance: f64) -> Result<Vec<Region2>> {
    refused("plane section")
}

/// The regions where `plane` cuts `body`, measured.
///
/// # Errors
/// Always, in the stub build.
pub fn section_measure(_body: &Body, _plane: &Plane, _tolerance: f64) -> Result<Vec<solidcraft_kernel_api::SectionRegion>> {
    refused("section measure")
}

/// Planar regions `a` combined with `b` by `op`.
///
/// # Errors
/// Always, in the stub build.
pub fn planar_regions_boolean(_a: &[Region2], _b: &[Region2], _op: BoolOp, _tolerance: f64) -> Result<Vec<Region2>> {
    refused("planar region boolean")
}

/// Planar `regions` of `plane` extruded from `start` to `end` along its normal.
///
/// # Errors
/// Always, in the stub build.
pub fn extrude_planar_regions(_plane: &Plane, _regions: &[Region2], _start: f64, _end: f64) -> Result<Body> {
    refused("planar material extrusion")
}

/// How far `region` reaches from `from` along `along`: none in the stub build.
#[must_use]
pub fn region_reach_lower(_region: &Region2, _from: Vec2, _along: PlaneDirection) -> Option<f64> {
    None
}

/// `regions` on `plane` extruded from `start` to `end` along its normal.
///
/// # Errors
/// Always, in the stub build.
pub fn extrude(_plane: &Plane, _regions: &[Region2], _start: f64, _end: f64) -> Result<Vec<Body>> {
    refused("extrude")
}

/// `body` turned by `angle` about `axis` through `origin`, then moved by `translate`.
///
/// # Errors
/// Always, in the stub build.
pub fn transform(_body: &Body, _translate: Vec3, _origin: Vec3, _axis: Vec3, _angle: f64) -> Result<Body> {
    refused("transform")
}

/// `f` run with a panic in it caught, as the solidcore build guards a feature's kernel work: its
/// answer or refusal as it is, a panic as the internal error naming `what`.
///
/// # Errors
/// `f`'s, or [`KernelError::Internal`] when it panics.
pub fn guard<T>(what: &str, f: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|p| {
        let words = p.downcast_ref::<&str>().map(|s| (*s).to_owned()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default();
        Err(KernelError::Internal(format!("{what}: {words}")))
    })
}

/// The stub build's face offsets, as `solidcraft_kernel::surfaces` in the solidcore build.
pub mod surfaces {
    use super::{Body, Plane, Region2, Result, Vec3, refused};
    use solidcraft_kernel_api::refusals::NoCroppedSlab;

    /// Faces `picked` of `body` offset by `distance`, stitched within `tolerance`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn offset_faces(_body: &Body, _picked: &[usize], _distance: f64, _tolerance: f64) -> Result<Body> {
        refused("offset")
    }

    /// The slab between offsets `lo` and `hi` of the part of face `face` under the profiles.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn emboss_slab_under(
        _body: &Body,
        _face: usize,
        _at: Vec3,
        _plane: &Plane,
        _regions: &[Region2],
        _lo: f64,
        _hi: f64,
    ) -> Result<std::result::Result<Body, NoCroppedSlab>> {
        refused("emboss")
    }
}

/// The stub build's joining of pieces, as `solidcraft_kernel::ops` in the solidcore build.
pub mod ops {
    use super::{Body, Result, refused};

    /// The boolean operations and the plain body edits, as the solidcore build's `ops` names them.
    pub use super::{BoolOp, transform_matrix, union_all};

    /// Bodies apart from each other as one body of several pieces: none for no pieces, the one
    /// piece as it is, and otherwise refused, since joining needs a kernel.
    ///
    /// # Errors
    /// Two or more pieces, in the stub build.
    pub fn join_pieces(pieces: Vec<Body>) -> Result<Option<Body>> {
        match pieces.len() {
            0 => Ok(None),
            1 => Ok(pieces.into_iter().next()),
            _ => refused("join"),
        }
    }
}

/// The stub build's cap test, as `solidcraft_kernel::splitface` in the solidcore build.
pub mod splitface {
    use super::{Body, Plane, unanswered};

    /// Whether `body` has a planar face square to `plane`'s normal at `height`: counted, and
    /// false, since the stub reads no face's surface.
    #[must_use]
    pub fn has_cap_at(_body: &Body, _plane: &Plane, _height: f64, _span: f64) -> bool {
        unanswered("splitface::has_cap_at", false)
    }
}

/// The record of `body`.
///
/// # Errors
/// Always, in the stub build: it numbers no body's faces and edges.
pub fn brep_record(_body: &Body) -> Result<solidcraft_kernel_api::record::brep::Brep> {
    refused("the body's record")
}

/// The record of `body`, shared with it.
///
/// # Errors
/// As [`brep_record`].
pub fn shared_brep_record(_body: &Body) -> Result<Arc<solidcraft_kernel_api::record::brep::Brep>> {
    refused("the body's record")
}

/// The kind of every face of `b` (the Surface Types view): counted, since the stub reads no
/// face's surface; each face is [`FaceKind::Other`].
#[must_use]
pub fn face_kinds(b: &Body) -> Vec<FaceKind> {
    unanswered("face_kinds", vec![FaceKind::Other; b.face_count()])
}

/// The cones faces of `b` lie on: counted, since the stub reads no face's surface.
#[must_use]
pub fn face_cones(_b: &Body) -> Vec<(usize, cad_geom::UnitVec3, f64)> {
    unanswered("face_cones", Vec::new())
}

/// What the kernel keeps about face `face` of `b`: counted, since the stub reads no face.
#[must_use]
pub fn face_debug(_b: &Body, _face: usize) -> Option<FaceDebug> {
    unanswered("face_debug", None)
}

/// The label of face `face` of `b`: counted, since the stub reads no face's surface.
#[must_use]
pub fn face_label(_b: &Body, _face: usize) -> FaceLabel {
    unanswered("face_label", FaceLabel::Other)
}

/// The stub build's body bookkeeping the solidcore build keeps on its bodies: none of it is
/// read by a kernel, so the stub keeps what it can and answers the rest with nothing.
impl Body {
    /// A mesh body's corner normals: none, in the stub build, which makes no mesh body.
    #[must_use]
    pub fn triangle_corner_normals(&self) -> Option<&[[Vec3; 3]]> {
        None
    }

    /// The same body: the stub checks no faces, so it keeps no list of faces to skip.
    #[must_use]
    pub fn with_unchecked_faces(self, _faces: Vec<usize>) -> Body {
        self
    }

    /// The same body: the stub knows no rounds to blend again later.
    ///
    /// # Errors
    /// None in the stub build.
    pub fn with_rounds_of(self, _before: &Body, _edges: Vec<(usize, f64)>, _turn: crate::FilletTurn) -> Result<Body> {
        Ok(self)
    }

    /// The body a move carried this one's rounds from: none known, in the stub build.
    #[must_use]
    pub fn rounds_moved_from(&self) -> Option<(&Body, [[f64; 4]; 4])> {
        None
    }

    /// The same body: the stub knows no rounds to carry with a move.
    ///
    /// # Errors
    /// None in the stub build.
    pub fn with_rounds_moved_from(self, _from: &Body, _matrix: [[f64; 4]; 4]) -> Result<Body> {
        Ok(self)
    }

    /// The same body: the stub keeps no import certificate.
    ///
    /// # Errors
    /// None in the stub build.
    pub fn with_import_certificate(self, _digest: &str, _producer: u64) -> Result<Self> {
        Ok(self)
    }

    /// The same body: the stub keeps no extrude certificates.
    ///
    /// # Errors
    /// None in the stub build.
    pub fn with_extrude_certificates(self, _producer: u64, _sketch: u64, _curves: &[Option<String>]) -> Result<Self> {
        Ok(self)
    }

    /// The same body: the stub keeps no cylinder certificate.
    ///
    /// # Errors
    /// None in the stub build.
    pub fn with_cylinder_certificate(self, _producer: u64) -> Result<Self> {
        Ok(self)
    }

    /// The same body: the stub keeps no box certificate.
    ///
    /// # Errors
    /// None in the stub build.
    pub fn with_box_certificate(self, _producer: u64) -> Result<Self> {
        Ok(self)
    }

    /// The measurements kept with the body: none, in the stub build.
    #[must_use]
    pub fn cached_measure_bits(&self) -> (Option<[u64; 5]>, Option<[u64; 6]>) {
        (None, None)
    }

    /// The same body with split lines `s` (none when empty).
    #[must_use]
    pub fn with_split_lines(mut self, s: Option<Arc<Vec<Vec<Vec3>>>>) -> Body {
        self.splits = s.filter(|l| !l.is_empty());
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_kernel_api::record::brep::{Curve, Surface};
    use solidcraft_kernel_api::{BackendError, BackendId, Exported, HeldEdge, HeldFace, HeldLoop, HeldRegion, HeldShell, HeldTopology};

    /// A body another kernel holds that gives its counts, box and kind and classifies points.
    #[derive(Debug)]
    struct Held;

    impl HeldBody for Held {
        fn backend(&self) -> BackendId {
            BackendId("test")
        }
        fn export(&self) -> std::result::Result<Exported, BackendError> {
            Err(BackendError::Unsupported("export".into()))
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn bounds(&self) -> Option<[[f64; 3]; 2]> {
            Some([[0.0; 3], [3.0, 4.0, 0.0]])
        }
        fn counts(&self) -> Option<(usize, usize)> {
            Some((6, 12))
        }
        fn is_sheet(&self) -> Option<bool> {
            Some(false)
        }
        fn classify(&self, point: [f64; 3]) -> Option<std::result::Result<ClassifiedPoint, BackendError>> {
            Some(Ok(if point[0] < 1.0 { ClassifiedPoint::Inside } else { ClassifiedPoint::Outside }))
        }
    }

    /// A held body answers what its kernel gives; every operation on its geometry is refused in
    /// the stub's words.
    #[test]
    fn a_held_body_answers_through_its_kernel_and_the_rest_refuses() {
        let body = Body::held(std::sync::Arc::new(Held));
        assert_eq!((body.face_count(), body.edge_count(), body.is_surface(), body.is_mesh()), (6, 12, false, false));
        assert_eq!(body.size(), 5.0);
        // Its kernel gives no planar-edge tolerance: no piece is on an edge past rounding.
        assert_eq!(body.planar_edges_tolerance(), 0.0);
        assert_eq!(body.classify_point(Vec3::new(0.5, 0.0, 0.0)), Ok(PointClass::Inside));
        assert_eq!(body.classify_point(Vec3::new(2.0, 0.0, 0.0)), Ok(PointClass::Outside));
        assert_eq!(body.queries().classify_point(Vec3::new(2.0, 0.0, 0.0)), Ok(PointClass::Outside));
        assert!(matches!(body.classify_point(Vec3::new(f64::NAN, 0.0, 0.0)), Err(KernelError::Invalid(_))));
        let words = |r: Result<Body>| r.map(|_| ()).unwrap_err().to_string();
        assert_eq!(words(union_all(&[&body])), "the operation failed: union: this build has no geometry kernel");
        assert_eq!(
            words(box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0))),
            "the operation failed: box: this build has no geometry kernel"
        );
        assert!(boolean(&body, &body, BoolOp::Union).is_err());
        assert_eq!(body.vertex_point(0), None);
    }

    /// A body whose kernel gives this planar-edge tolerance answer.
    #[derive(Debug)]
    struct Tolerance(fn() -> Option<std::result::Result<f64, BackendError>>);

    impl HeldBody for Tolerance {
        fn backend(&self) -> BackendId {
            BackendId("test")
        }
        fn export(&self) -> std::result::Result<Exported, BackendError> {
            Err(BackendError::Unsupported("export".into()))
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn planar_edges_tolerance(&self) -> Option<std::result::Result<f64, BackendError>> {
            (self.0)()
        }
    }

    /// The planar-edge tolerance is the kernel's own where it gives a finite, non-negative one,
    /// and 0 (no piece on an edge past rounding) where it gives none, fails, or gives one that is
    /// not finite or is negative.
    #[test]
    fn the_planar_edge_tolerance_is_the_kernels_or_zero() {
        let of = |answer: fn() -> Option<std::result::Result<f64, BackendError>>| {
            Body::held(std::sync::Arc::new(Tolerance(answer))).planar_edges_tolerance()
        };
        assert_eq!(of(|| Some(Ok(0.25))), 0.25);
        assert_eq!(of(|| Some(Ok(0.0))), 0.0);
        assert_eq!(of(|| None), 0.0);
        assert_eq!(of(|| Some(Err(BackendError::Failed("no tolerance".into())))), 0.0);
        assert_eq!(of(|| Some(Ok(f64::NAN))), 0.0);
        assert_eq!(of(|| Some(Ok(f64::INFINITY))), 0.0);
        assert_eq!(of(|| Some(Ok(-1.0))), 0.0);
    }

    /// The plastic features' calls: refused in the stub's words, a lone piece passed through, and
    /// a feature's panic caught as the internal error.
    #[test]
    fn plastic_calls_refuse_or_pass_through() {
        let body = Body::held(std::sync::Arc::new(Held));
        let words = |r: Result<Body>| r.map(|_| ()).unwrap_err().to_string();
        let (o, z) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        assert_eq!(words(transform(&body, o, o, z, 1.0)), "the operation failed: transform: this build has no geometry kernel");
        assert_eq!(words(surfaces::offset_faces(&body, &[0], 1.0, 1e-6)), "the operation failed: offset: this build has no geometry kernel");
        assert!(extrude(&Plane::XY, &[], 0.0, 1.0).is_err());
        assert!(matches!(ops::join_pieces(Vec::new()), Ok(None)));
        assert_eq!(ops::join_pieces(vec![body.clone()]).ok().flatten().map(|b| b.face_count()), Some(6));
        assert!(ops::join_pieces(vec![body.clone(), body.clone()]).is_err());
        assert!(!splitface::has_cap_at(&body, &Plane::XY, 0.0, 1.0));
        assert!(body.tolerance().is_nan());
        assert_eq!(body.validity(), vec![NO_KERNEL.to_owned()]);
        assert!(body.try_record().is_err());
        assert!(body.mesh(&MeshTolerance::chord(0.1)).is_err());
        assert_eq!(body.require_brep("a lip"), Err(KernelError::Failed(format!("a lip: {NO_KERNEL}"))));
        assert!(brep_record(&body).is_err() && shared_brep_record(&body).is_err());
        assert_eq!(guard("lip", || Ok(3)), Ok(3));
        #[allow(clippy::panic)]
        let caught = guard::<()>("lip", || panic!("boom"));
        assert_eq!(caught, Err(KernelError::Internal("lip: boom".into())));
    }

    /// The queries the app makes of a body in this build: those that need geometry refuse in the
    /// stub's words (never a made-up answer), Split Face lines are kept as given (none when
    /// empty), and two bodies share a shape key only when they share the held body. Face ids are
    /// offset past 1000 so no answer can lean on a first face.
    #[test]
    fn body_queries_refuse_keep_split_lines_and_key_the_held_body() {
        let body = Body::held(Arc::new(Held));
        let (o, z) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let words = |e: KernelError| e.to_string();
        let failed = |what: &str| format!("the operation failed: {what}: this build has no geometry kernel");
        assert_eq!(body.fire_ray(o, z).map(|_| ()).map_err(words), Err(failed("a ray's first hit")));
        assert_eq!(body.region_contacts().map(|_| ()).map_err(words), Err(failed("how a body's lumps meet")));
        assert_eq!(body.parts(&[]).map(|_| ()).map_err(words), Err(failed("a body's parts")));
        assert_eq!(body.face_principal_curvatures_at(1001, o).map_err(words), Err(failed("face curvature")));
        assert_eq!(body.face_straying(1002, [0.0, 0.0, 1.0]).map_err(words), Err(failed("face straying")));
        let line = Curve::Line { start: [0.0; 3], end: [1.0, 0.0, 0.0] };
        assert_eq!(body.outline_cuts(&[1003, 1004], &line, [0.0, 1.0], o, z).map_err(words), Err(failed("outline cuts")));

        assert!(body.clone().with_split_lines(Some(Arc::new(vec![]))).split_lines().is_none());
        let one = vec![vec![o, Vec3::new(1.0, 0.0, 0.0)]];
        let split = body.clone().with_split_lines(Some(Arc::new(one.clone())));
        assert_eq!(split.split_lines().map(|l| l.as_ref().clone()), Some(one));
        assert!(!body.same(&split) && !split.same(&body), "a split copy is another body");
        assert!(body.same_shape(&split) && body.same_content(&split), "a split copy keeps the shape");
        assert!(split.same(&split.clone()), "a clone of a split body is the same body");

        assert_eq!(body.shape_keys(), body.clone().shape_keys());
        let other = Body::held(Arc::new(Held));
        assert_ne!(body.shape_keys().0, other.shape_keys().0);
    }

    /// A triangle another kernel holds, in its own ids listed out of order.
    #[derive(Debug)]
    struct Triangle;

    /// A straight edge from `a` to `b` on `[0, 1]`.
    #[derive(Debug)]
    struct Line([f64; 3], [f64; 3]);

    impl HeldCurve for Line {
        fn interval(&self) -> [f64; 2] {
            [0.0, 1.0]
        }
        fn point(&self, t: f64) -> Option<[f64; 3]> {
            Some([0, 1, 2].map(|i| self.0[i] + t * (self.1[i] - self.0[i])))
        }
        fn tangent(&self, _t: f64) -> Option<[f64; 3]> {
            None
        }
        fn exact(&self) -> Option<solidcraft_kernel_api::EdgeExact> {
            Some(solidcraft_kernel_api::EdgeExact { curve: Curve::Line { start: self.0, end: self.1 }, form: None, interval: [0.0, 1.0] })
        }
    }

    /// The plane z = `z`.
    fn flat(z: f64) -> solidcraft_kernel_api::FaceExact {
        let surface = Surface::Plane { origin: [0.0, 0.0, z], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] };
        solidcraft_kernel_api::FaceExact { surface, form: None }
    }

    impl HeldBody for Triangle {
        fn backend(&self) -> BackendId {
            BackendId("test")
        }
        fn export(&self) -> std::result::Result<Exported, BackendError> {
            Err(BackendError::Unsupported("export".into()))
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn topology(&self) -> Option<std::result::Result<HeldTopology, BackendError>> {
            Some(Ok(HeldTopology {
                regions: vec![HeldRegion { shells: vec![HeldShell::Faces { faces: vec![(70, true)], wires: Vec::new() }], void: false }],
                faces: vec![HeldFace { id: 70, loops: vec![HeldLoop::Edges(vec![(13, true), (11, false), (12, true)])] }],
                edges: vec![HeldEdge { id: 11, vertices: [7, 6] }, HeldEdge { id: 12, vertices: [7, 5] }, HeldEdge { id: 13, vertices: [5, 6] }],
            }))
        }
        fn vertex_point(&self, vertex: u64) -> Option<std::result::Result<[f64; 3], BackendError>> {
            Some(Ok([vertex as f64, 0.0, 0.0]))
        }
        fn edge_curve(&self, edge: u64) -> Option<std::result::Result<Box<dyn HeldCurve>, BackendError>> {
            Some(Ok(Box::new(Line([0.0; 3], [edge as f64, 0.0, 0.0]))))
        }
        fn face_exact(&self, face: u64) -> Option<std::result::Result<solidcraft_kernel_api::FaceExact, BackendError>> {
            Some(Ok(flat(face as f64)))
        }
        fn face_domain(&self, face: u64) -> Option<std::result::Result<[[f64; 2]; 2], BackendError>> {
            Some(Ok([[0.0, face as f64], [0.0, 1.0]]))
        }
        fn face_sense(&self, _face: u64) -> Option<std::result::Result<bool, BackendError>> {
            Some(Ok(false))
        }
    }

    /// The stub numbers a held body as the solidcore build does: canonical index to the kernel's
    /// id through the same walk, so a vertex or edge index means the same item in both builds.
    #[test]
    fn a_held_body_is_numbered_in_canonical_order() {
        let body = Body::held(std::sync::Arc::new(Triangle));
        let t = body.topology();
        assert_eq!((t.face_count(), t.edge_count(), t.vertex_count()), (1, 3, 3));
        assert_eq!(t.edge_vertices(1), Some([2, 1]));
        // Vertices 0, 1, 2 are the kernel's 5, 6, 7; edges 0, 1, 2 its 13, 11, 12.
        assert_eq!(body.vertex_point(2), Some(Vec3::new(7.0, 0.0, 0.0)));
        assert_eq!(body.vertex_point(3), None);
        let curve = body.edge_curve(1).unwrap();
        assert_eq!((curve.interval(), curve.point(1.0)), ([0.0, 1.0], Some(Vec3::new(11.0, 0.0, 0.0))));
        assert!(body.edge_curve(3).is_none());
        // Face 0 is the kernel's 70; edge 1 its 11.
        assert_eq!((body.face_exact(0), body.face_sense(0)), (Some(flat(70.0)), Some(false)));
        assert_eq!((body.face_exact(1), body.face_sense(1)), (None, None));
        assert_eq!((body.face_domain(0), body.face_domain(1)), (Some([[0.0, 70.0], [0.0, 1.0]]), None));
        let edge = body.edge_exact(1).unwrap();
        assert_eq!((edge.curve, edge.interval), (Curve::Line { start: [0.0; 3], end: [11.0, 0.0, 0.0] }, [0.0, 1.0]));
        assert!(body.edge_exact(3).is_none());
        let unnumbered = Body::held(std::sync::Arc::new(Held));
        assert_eq!(unnumbered.topology().edge_count(), 0);
        assert!(unnumbered.edge_curve(0).is_none());
        assert!(unnumbered.face_exact(0).is_none() && unnumbered.edge_exact(0).is_none() && unnumbered.face_sense(0).is_none());
    }

    /// The stub places no display and keeps no measure: a share names its body, a body given one
    /// shows none, and the measure cache neither holds nor takes anything.
    #[test]
    fn the_stub_places_no_display_and_caches_no_measure() {
        let body = Body::held(std::sync::Arc::new(Held));
        let share = DisplayShare::new(body.clone());
        assert_eq!(share.id(), share.clone().id());
        assert_ne!(share.id(), DisplayShare::new(body.clone()).id());
        assert_eq!(share.original().size().to_bits(), body.size().to_bits());
        let placed =
            body.clone().with_display_share(&share, [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]);
        assert!(placed.display_share().is_none());
        assert!(!body.has_cached_mass() && !body.has_cached_exact_bounds());
        assert!(!body.seed_cached_measure_bits(None, None));
        assert!(body.try_record().is_err());
        let nets = crate::nets::MAX_NET_POINTS;
        assert_eq!(crate::nets::face_net(&body, 0, nets), Err(crate::nets::NetRefused::NoRecord));
        assert_eq!(crate::nets::check_net(&body, 0, nets, 1e-3).map(|_| ()), Err(crate::nets::NetRefused::NoRecord));
        assert_eq!(face_surface_kind(&body, 99), FaceSurfaceKind::Other);
        assert!(fire_rays_at(&[&body], &[(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0))], true)[0][0].hit.is_err());
        assert!(export_mesh_refuses(&body));
        assert!(placed_mesh(&solidcraft_kernel_api::Mesh::default(), &[[0.0; 4]; 4]).is_none());
    }

    /// A distance shape's box is where its mesh is placed: the clearance prefilter skips pairs
    /// whose boxes are apart, so a box at the definition mesh's place would skip a pair that meets.
    #[test]
    fn a_placed_distance_shape_boxes_the_placed_mesh() {
        let body = Body::held(std::sync::Arc::new(Held));
        let mesh = solidcraft_kernel_api::Mesh { positions: vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 2.0, 3.0)], ..Default::default() };
        let mut moved = [[0.0; 4]; 4];
        for (k, row) in moved.iter_mut().enumerate() {
            row[k] = 1.0;
        }
        moved[3] = [10.0, 20.0, 30.0, 1.0];
        let shape = DistanceShape::with_triangle_set(&body, &mesh, Some(moved), (), 0.0);
        let b = shape.mesh_bounds();
        assert_eq!((b.min, b.max), (Vec3::new(10.0, 20.0, 30.0), Vec3::new(11.0, 22.0, 33.0)));
        let at_home = DistanceShape::new(&body, &mesh, 0.5).bounds();
        assert_eq!((at_home.min, at_home.max), (Vec3::new(-0.5, -0.5, -0.5), Vec3::new(1.5, 2.5, 3.5)));
    }

    /// Contact tests sharing their meshes refuse as one pair's test does (a pair past the bodies is
    /// invalid), a pair done with keeps nothing, and a distance from a nearest mesh pair is
    /// refused; so is an extension that grows its target.
    #[test]
    fn shared_contact_tests_and_a_distance_from_a_mesh_pair_refuse() {
        let body = Body::held(std::sync::Arc::new(Held));
        let contact = ContactMeshes::new(vec![&body, &body], &[(0, 1)]);
        assert_eq!(contact.meets(0, 1).map_err(|e| e.to_string()), body.meets(&body).map_err(|e| e.to_string()));
        assert!(contact.meets(0, 1).is_err());
        assert!(matches!(contact.meets(0, 2), Err(KernelError::Invalid(_))));
        contact.skip(0, 1);
        let mesh = solidcraft_kernel_api::Mesh::default();
        let shape = DistanceShape::new(&body, &mesh, 0.01);
        let near = solidcraft_kernel_api::body_values::MeshClosest {
            distance: 1.0,
            a: Vec3::new(0.0, 0.0, 0.0),
            b: Vec3::new(1.0, 0.0, 0.0),
            tri_a: 0,
            tri_b: 0,
        };
        assert!(body_distance_from_mesh(&shape, &shape, near).is_err());
        let opts = crate::ExtendOptions {
            mode: solidcraft_kernel_api::op_values::ExtendMode::Natural,
            limit: crate::ExtendLimit::UpToBody(&body),
            neighbours: false,
            angle: 0.0,
            face: None,
        };
        assert!(crate::extend_surface_growing_target(&body, &[], &opts).is_err());
        assert!(crate::query::FaceSurface::of_body(&body, 0).is_err());
    }

    /// An offset on a face to the flipped side, a loft blend's section positions and the faces
    /// flush with a face are refused as their unflipped, framed and single reads are, and so is a
    /// face's smallest radius and a bead's holes under its toes; a bead's legs read from a plain
    /// sagitta are unanswered as from a bead face, and the stretches of joints already read are
    /// counted.
    #[test]
    fn flipped_offsets_section_positions_and_flush_faces_refuse() {
        let body = Body::held(std::sync::Arc::new(Held));
        let up = Vec3::new(0.0, 0.0, 1.0);
        let curves = solidcraft_kernel_api::op_values::OffsetFrom::Curves(&[]);
        assert!(crate::offset_on_face_to(&body, 0, curves, 1.0, up, 1e-6, true).is_err());
        let edge = solidcraft_kernel_api::op_values::OffsetFrom::Edge(up);
        assert!(crate::offset_on_face_to(&body, 0, edge, 1.0, up, 1e-6, false).is_err());
        assert!(crate::loft_blend::section_positions(&body, &[up], up, 3).is_err());
        assert!(crate::loft_blend::section_frames(&body, &[up], up, 3).is_err());
        assert!(body.faces_flush_with(0, &[1, 2]).is_err());
        assert!(face_min_radius(&body, 0).is_err());
        let size = crate::bead::Size::Legs([2.0, 2.0]);
        assert!(crate::bead::legs_and_throat(size, 1.0, 0.0).is_none());
        assert!(crate::bead::holes_under(&[&body], &[], 0.0, &[]).is_err());
        // Two joints end to end are one stretch; a 2 mm gap between them makes two. The lengths
        // add up either way: plain maths on read values, answered as in the solidcore build.
        let joint = |a: f64, b: f64| crate::bead::JointRead { ends: [[a, 0.0, 0.0], [b, 0.0, 0.0]], length: b - a };
        assert_eq!(crate::bead::stretches(&[joint(0.0, 10.0), joint(10.0, 25.0)], 1e-3), (1, 25.0));
        assert_eq!(crate::bead::stretches(&[joint(0.0, 10.0), joint(12.0, 25.0)], 1e-3), (2, 23.0));
    }

    /// A revolve to a plane is unanswered (no axis it can use, so the caller refuses before it
    /// revolves), its body-sized half-space cut is refused like the plain one, and its end-cap
    /// test is unanswered false; the build limit is kernel-api's. A query reads its record's
    /// tolerance, face count and face loops as the solidcore build reads a record, and a body's
    /// query reads the stub's empty record.
    #[test]
    fn revolve_to_plane_refuses_and_queries_read_their_record() {
        use solidcraft_kernel_api::record::brep;
        let body = Body::held(std::sync::Arc::new(Held));
        let o = Vec3::new(0.0, 0.0, 0.0);
        let plane = Plane::XY;
        let square = Region2::default();
        let ask = crate::revolve_plane::sweep_to_plane(&plane, Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), &square, o, Vec3::new(1.0, 0.0, 0.0));
        assert_eq!(ask, crate::revolve_plane::SweepToPlane::Invalid);
        assert!(crate::half_space_body_sized(&body, &plane, true).is_err());
        assert!(crate::half_space(&body, &plane, true).is_err());
        assert!(!crate::has_sweep_end_cap_at(&body, &plane, true));
        assert_eq!(crate::BUILD_PARAMETER_LIMIT, solidcraft_kernel_api::op_values::BUILD_PARAMETER_LIMIT);
        assert_eq!(crate::SEAM_ANGLE, solidcraft_kernel_api::op_values::SEAM_ANGLE);
        // A held body has no sweep for an Offset Face to lose, and no frame a thread starts on.
        assert_eq!(crate::sweep_face_count(&body), 0);
        assert!(crate::extended_rounds(&body).is_empty());
        let axis = cad_geom::vec_geom::Vec3Geom::unit(Vec3::new(0.0, 0.0, 1.0)).unwrap();
        let bore = crate::CylinderFace { axis_point: o, axis, radius: 1.0, start: 0.0, end: 1.0, internal: true };
        assert_eq!(crate::cylinder_start_at(&body, o, &bore, |_| Some(0.0)), None);

        let face = |loops| brep::Face {
            surface: brep::Surface::Plane { origin: [0.0; 3], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] },
            nurbs: None,
            domain: [[0.0, 1.0], [0.0, 1.0]],
            loops,
        };
        let record = brep::Brep {
            version: brep::VERSION,
            tolerance: 0.25,
            regions: Vec::new(),
            shells: Vec::new(),
            faces: vec![face(Vec::new()), face(vec![brep::Loop::Vertex { vertex: 3 }])],
            edges: Vec::new(),
            vertices: Vec::new(),
        };
        let query = crate::query::Query::new(&record);
        assert_eq!(query.tolerance(), 0.25);
        assert_eq!(query.face_count(), 2);
        assert_eq!(query.face_loops(1), Some(vec![solidcraft_kernel_api::topology::TopoLoop::Vertex(3)]));
        assert_eq!(query.face_loops(2), None);
        let of_body = crate::query::Query::of(&body);
        assert_eq!((of_body.face_count(), of_body.face_loops(0)), (0, None));
    }

    fn export_mesh_refuses(body: &Body) -> bool {
        body.export_mesh(&MeshSpec::chord(0.01)).is_err() && body.export_mesh_with(&MeshSpec::chord(0.01), PlanarFaces::Compact).is_err()
    }

    /// The names the solidcore build's tests read a body by answer as the stub's body is: held by
    /// another kernel, with no record made or read, no kernel form, no lazy move and no plan;
    /// its STEP and split are refused, and the display tolerance and the shared STEP files'
    /// paths are the solidcore build's.
    #[test]
    fn test_reads_answer_for_a_held_body_with_no_record() {
        let body = Body::held(std::sync::Arc::new(Held));
        assert_eq!(body.held_record_reads(), Some((false, 0)));
        assert!(body.try_record().is_err());
        assert_eq!(body.held_record_reads(), Some((false, 0)), "a refused record is not a read");
        assert!(!body.holds_kernel_form());
        assert!(!body.lazy_move_made());
        assert_eq!(body.into_ready_for_tests().face_count(), 6);
        assert_eq!(body.keeping_plans().face_count(), 6);
        assert!(body.mesh_plan(&MeshTolerance::chord(0.1)).is_err());
        assert!(body.mesh_facet_point(0, 0.1).is_err());
        assert!(body.mesh_facet_distance(0, Vec3::ZERO, 0.1).is_err());
        assert!(crate::step_export(&[&body], "test").is_err());
        let tool = crate::SplitTool::Plane(Plane::XY);
        assert!(crate::split_faces(&body, &[0], &tool).is_err());
        assert!(crate::split_faces_with_map(&body, &[0], &tool).is_err());
        assert!(crate::mesh_body_with_normals(&[], &[], &[]).is_err());
        assert_eq!(crate::step_with_memory_to_spare(1, || 7), 7);
        crate::forget_recent_step_imports();

        let t = crate::display_tolerance(2500.0);
        assert_eq!((t.chord, t.angle), (2.5, Some(solidcraft_kernel_api::DISPLAY_ANGLE)));
        assert_eq!(crate::display_tolerance(0.1).chord, 1e-3, "a micron at least");
        for path in
            [crate::STEP_BLOCK_EDGE_OFF_ITS_FACE_PATH, crate::STEP_CYLINDER_SEAM_PATH, crate::STEP_PLATE_100_HOLES_PATH, crate::STEP_WASHER_PATH]
        {
            assert!(std::path::Path::new(path).is_file(), "{path}");
        }
    }
}
