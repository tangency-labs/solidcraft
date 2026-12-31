//! The scx kernel: SolidCraft's kernel (docs/scx-value-types.md, "the swap"). Every B-rep body
//! SolidCraft makes is an [`ScxBody`], held behind [`HeldBody`]. Operations with a held-seam
//! method run here through [`HeldKernel`]; kernel code outside the seam reaches the scx body
//! directly through `Body::scx`. A body is never re-encoded while scx works on it: an operation
//! takes the `scx_brep::Brep` it holds and its result is held as it is. Bodies are encoded only
//! for the model cache ([`HeldBody::store`], scx-record bytes), files and export.
//!
//! Faces, edges and vertices are named by scx's own ids, and history comes back in them
//! ([`history`]): no other record of the body is made.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use solidcraft_math::det::DetMath as _;
pub(crate) mod findings;
pub(crate) mod gaps;
pub mod handover;
pub(crate) mod history;
pub(crate) mod many_faces;
pub(crate) mod ops;
pub(crate) mod picks;
pub(crate) mod pipe;
pub(crate) mod queries;
mod saved_trims;
pub(crate) mod warned;

use std::sync::Arc;

use solidcraft_kernel_api::history::FaceOrigin;

use scx_brep::{Document, EdgeId, FaceId};
use scx_num::frame::Frame;
use scx_num::units::Length;
use scx_num::vector3d::{Point3, Vec3 as XVec3};
use solidcraft_kernel_api::{
    BackendError, BackendId, BoolOp, Certainty, ClassifiedPoint, FaceHit, HeldBody, HeldCurve, HeldHistory, HeldKernel, HeldMass, HeldMesh,
    HeldPlane, HeldSplitTool, HeldSurface, HeldTopology, Primitive, Rigor, StoredBody, Validity,
};

/// Where SolidCraft starts a primitive's circles, radians from its frame's x axis
/// (`crate::build::SEAM_ANGLE`, crate-private there).
const SEAM_ANGLE: f64 = 0.6131;

/// The kernel's name, as `SOLIDCRAFT_KERNEL` names it.
pub const NAME: &str = "scx";

/// The scx kernel.
#[derive(Debug, Default)]
pub struct ScxKernel;

/// A body scx holds: the scx body and the history of the operation that made it, in scx's ids.
#[derive(Debug)]
pub struct ScxBody {
    pub(crate) body: Arc<scx_brep::Brep>,
    pub(crate) history: Option<HeldHistory>,
    /// The live faces, edges and vertices in id order, made on first use: a body's face index
    /// (its edge index, its vertex index) is the position of the face's id here.
    pub(crate) ids: std::sync::OnceLock<Ids>,
    /// How the faces either side of each edge meet, in edge index order, proved once on first
    /// use and shared by every mesh of the body ([`crate::smooth_edges`], behaviour decision 24).
    pub(crate) joins: std::sync::OnceLock<Arc<[crate::smooth_edges::Join]>>,
    /// What the display plans made of this body left out, a line per face with no triangles
    /// (scx PF2907): kept with the body, and shared by its clones, so the UI can say it is drawn
    /// with holes ([`crate::Body::display_holes`]).
    pub(crate) display_holes: Arc<std::sync::Mutex<crate::mesh_cache::DisplayHoles>>,
    /// A sweep whose walls fold through themselves round a bend tighter than the profile
    /// (`scx_paths::SweepFold::Allow`): only a cut may take it, by `scx_paths::combine_folded`.
    pub(crate) folded: Option<Arc<scx_make::Made<scx_paths::PathSwept>>>,
    /// Every crease of the body has been looked at for a place where it turns over
    /// ([`split_crease_turns`]): the next Boolean looks only at those it makes or changes.
    pub(crate) creases_read: bool,
}

/// A body's live face, edge and vertex ids in id order ([`ScxBody::ids`]). SolidCraft's face,
/// edge and vertex indices are positions in these, everywhere: history, names, meshes, picks.
///
/// scx closes a face's loop at a pole (a sphere's, a cone's apex) with a collapsed edge: no curve,
/// both ends the pole's vertex. It is how scx holds the loop, not an edge of the shape, so it has
/// no index: it is not counted, named, drawn, picked or measured, and the seam that reaches the
/// pole is the one edge ending there. This is the one place it is left out ([`edges_of`]); what
/// reads scx's loops directly meets it as a use with no edge index.
#[derive(Clone, Debug, Default)]
pub struct Ids {
    /// The faces, in id order.
    pub faces: Vec<FaceId>,
    /// The edges, in id order, without the collapsed ones ([`edges_of`]).
    pub edges: Vec<EdgeId>,
    /// The vertices, in id order.
    pub vertices: Vec<scx_brep::VertexId>,
}

/// The edges of `body` SolidCraft lists, in id order: every one but those collapsed to a point
/// ([`Ids`]).
pub(crate) fn edges_of(body: &scx_brep::Brep) -> impl Iterator<Item = scx_brep::Edge<'_>> {
    body.edges().filter(|e| !matches!(e.shape(), scx_brep::EdgeShape::Collapsed))
}

impl Ids {
    /// The ids of `body`.
    pub(crate) fn of(body: &scx_brep::Brep) -> Ids {
        Ids {
            faces: body.faces().map(|f| f.id()).collect(),
            edges: edges_of(body).map(|e| e.id()).collect(),
            vertices: body.vertices().map(|v| v.id()).collect(),
        }
    }

    /// The index of face `f`, if it is live.
    pub fn face_index(&self, f: FaceId) -> Option<usize> {
        self.faces.binary_search(&f).ok()
    }

    /// The index of edge `e`, if it is live.
    pub fn edge_index(&self, e: EdgeId) -> Option<usize> {
        self.edges.binary_search(&e).ok()
    }

    /// The index of vertex `v`, if it is live.
    pub fn vertex_index(&self, v: scx_brep::VertexId) -> Option<usize> {
        self.vertices.binary_search(&v).ok()
    }
}

/// scx's error at `stage`: as a cancel where the work over this thread was stopped, whichever limit
/// of the step scx met then.
pub(crate) fn failed(stage: &str, e: impl std::fmt::Display) -> BackendError {
    if crate::watch::stopped() {
        return BackendError::Failed(format!("scx {stage}: cancelled"));
    }
    BackendError::Failed(format!("scx {stage}: {e}"))
}

/// A Boolean's scx error as the kernel's: a sphere's pole between two faces of the other operand,
/// nearer one than the resolution (scx `BooleanUnsupported::PoleBetweenFaces`, PF6219), in plain
/// words ([`crate::POLE_BETWEEN_FACES`]) located at the pole, a point of `operands` (the squeezed
/// operands the Boolean ran on, in its order); anything else as [`failed`].
pub(crate) fn boolean_failed(e: scx_boolean::BooleanError, operands: [&scx_brep::Brep; 2]) -> BackendError {
    if let scx_boolean::BooleanError::Unsupported(scx_boolean::BooleanUnsupported::PoleBetweenFaces { operand, vertex }) = &e {
        let point = operands.get(operand.index()).and_then(|b| b.vertex(*vertex)).map(|v| {
            let p = v.point();
            [p.x, p.y, p.z]
        });
        let at = solidcraft_kernel_api::location::FailureLocation { point, ..Default::default() };
        return BackendError::Invalid(format!("boolean: {}", crate::POLE_BETWEEN_FACES)).at(at);
    }
    failed("boolean", e)
}

impl ScxBody {
    /// The scx body as SolidCraft holds it, with no history.
    pub(crate) fn hold(body: scx_brep::Brep) -> ScxBody {
        ScxBody {
            body: Arc::new(body),
            history: None,
            ids: std::sync::OnceLock::new(),
            joins: std::sync::OnceLock::new(),
            display_holes: Arc::default(),
            folded: None,
            creases_read: false,
        }
    }

    /// The scx body as SolidCraft holds it, with the history of the operation that made it.
    pub(crate) fn hold_with(body: scx_brep::Brep, history: Option<HeldHistory>) -> ScxBody {
        ScxBody {
            body: Arc::new(body),
            history,
            ids: std::sync::OnceLock::new(),
            joins: std::sync::OnceLock::new(),
            display_holes: Arc::default(),
            folded: None,
            creases_read: false,
        }
    }

    /// The body's live ids in id order: what SolidCraft's face, edge and vertex indices index.
    pub fn ids(&self) -> &Ids {
        self.ids.get_or_init(|| Ids::of(&self.body))
    }

    /// The scx body.
    pub fn brep(&self) -> &scx_brep::Brep {
        &self.body
    }

    /// The scx body, shared.
    pub fn shared(&self) -> &Arc<scx_brep::Brep> {
        &self.body
    }

    /// The same scx body as a SolidCraft body (no history), for the queries SolidCraft resolves
    /// picks with.
    pub(crate) fn as_body(&self) -> crate::Body {
        crate::Body::of_scx(ScxBody {
            body: Arc::clone(&self.body),
            history: None,
            ids: self.ids.clone(),
            joins: self.joins.clone(),
            display_holes: Arc::clone(&self.display_holes),
            folded: self.folded.clone(),
            creases_read: self.creases_read,
        })
    }
}

/// scx's check of `after`, the result of a feature that started from `before`
/// (`scx_check::check_edit` at the per-feature scope; the full check inside `with_full_check`).
pub(crate) fn check_edit(
    after: &ScxBody,
    before: &ScxBody,
) -> Result<(solidcraft_kernel_api::Validity, Option<crate::failure::location::Site>), BackendError> {
    queries::check_edit(after, before)
}

/// `body` as scx holds it: an [`ScxBody`], or `None` for one another kernel holds.
pub(crate) fn ours(body: &dyn HeldBody) -> Result<&ScxBody, BackendError> {
    body.as_any().downcast_ref::<ScxBody>().ok_or_else(|| BackendError::Invalid("an operand scx does not hold".into()))
}

impl HeldBody for ScxBody {
    fn backend(&self) -> BackendId {
        BackendId(NAME)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn tolerance(&self) -> Option<f64> {
        Some(queries::tolerance(self))
    }

    fn counts(&self) -> Option<(usize, usize)> {
        Some((self.ids().faces.len(), self.ids().edges.len()))
    }

    fn topology(&self) -> Option<Result<HeldTopology, BackendError>> {
        Some(queries::topology(self))
    }

    fn to_neutral(&self) -> Option<Result<solidcraft_kernel_api::NeutralBody, BackendError>> {
        Some(handover::to_neutral(self))
    }

    fn to_step(&self) -> Option<Result<solidcraft_kernel_api::StepBody, BackendError>> {
        Some(handover::to_step(self))
    }

    fn history(&self) -> Option<Result<HeldHistory, BackendError>> {
        self.history.clone().map(Ok)
    }

    fn bounds(&self) -> Option<[[f64; 3]; 2]> {
        queries::bounds(self)
    }
    fn is_sheet(&self) -> Option<bool> {
        queries::is_sheet(self)
    }
    fn tessellate(&self, chord: f64, angle: Option<f64>) -> Option<Result<HeldMesh, BackendError>> {
        queries::tessellate(self, chord, angle)
    }
    fn ray(&self, origin: [f64; 3], direction: [f64; 3]) -> Option<Result<Vec<FaceHit>, BackendError>> {
        queries::ray(self, origin, direction)
    }
    fn classify(&self, point: [f64; 3]) -> Option<Result<ClassifiedPoint, BackendError>> {
        queries::classify(self, point)
    }
    fn face_surface(&self, face: u64) -> Option<Result<HeldSurface, BackendError>> {
        queries::face_surface(self, face)
    }
    fn vertex_point(&self, vertex: u64) -> Option<Result<[f64; 3], BackendError>> {
        queries::vertex_point(self, vertex)
    }
    fn face_plane(&self, face: u64) -> Option<Result<Option<HeldPlane>, BackendError>> {
        queries::face_plane(self, face)
    }
    fn edge_curve(&self, edge: u64) -> Option<Result<Box<dyn HeldCurve>, BackendError>> {
        queries::edge_curve(self, edge)
    }
    fn store(&self) -> Option<Result<StoredBody, BackendError>> {
        queries::store(self)
    }
    fn face_sense(&self, face: u64) -> Option<Result<bool, BackendError>> {
        queries::face_sense(self, face)
    }
    fn edge_tolerance(&self, edge: u64) -> Option<Result<f64, BackendError>> {
        queries::edge_tolerance(self, edge)
    }
    fn vertex_tolerance(&self, vertex: u64) -> Option<Result<f64, BackendError>> {
        queries::vertex_tolerance(self, vertex)
    }
    fn moved(&self, matrix: [[f64; 4]; 4]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        queries::moved(self, matrix)
    }
    fn mass(&self) -> Option<Result<HeldMass, BackendError>> {
        queries::mass(self)
    }
    fn check(&self, faces: Option<&[u64]>, rigor: Rigor) -> Option<Result<Validity, BackendError>> {
        queries::check(self, faces, rigor)
    }
    fn prove(&self, faces: Option<&[u64]>) -> Option<Result<Vec<(u64, Certainty)>, BackendError>> {
        queries::prove(self, faces)
    }
}

/// The work one scx call may do, in scx's deterministic units. scx's own default is unlimited, so
/// a call that does not converge would never return; past this it fails.
pub(crate) const WORK_BUDGET: u64 = 1 << 30;

/// The work one scx call may do: the limit of the stop token over this thread
/// ([`crate::stop::within_polls`]) where it sets one, else [`WORK_BUDGET`].
pub fn work_budget() -> u64 {
    crate::stop::current().and_then(|s| s.work_limit()).map_or(WORK_BUDGET, |limit| limit.min(WORK_BUDGET))
}

/// After an scx call given `limit` units of work that spent `used`: where the call ran out of
/// the work the token over this thread allows ([`crate::stop::within_polls`]), that token is spent
/// and stops, so the limit stops the work as a cancel does.
fn account(used: u64, limit: u64) {
    if used < limit {
        return;
    }
    if let Some(token) = crate::stop::current()
        && token.work_limit().is_some_and(|w| w <= limit)
    {
        token.work_spent();
    }
}

/// [`with_cx`] with at most `most` units of work: for a query that a caller can do without.
pub fn with_cx_within<T>(most: u64, f: impl FnOnce(&mut scx_brep::op::Cx<'_>) -> T) -> T {
    with_cx_limit(work_budget().min(most), f)
}

/// `f` run with a context for one scx call: a fresh document, [`work_budget`], and the stop of
/// the SolidCraft work over this thread ([`call_stop`]). Running out of the token's work limit
/// stops the token.
pub fn with_cx<T>(f: impl FnOnce(&mut scx_brep::op::Cx<'_>) -> T) -> T {
    with_cx_limit(work_budget(), f)
}

fn with_cx_limit<T>(limit: u64, f: impl FnOnce(&mut scx_brep::op::Cx<'_>) -> T) -> T {
    let doc = Document::default();
    let stop = call_stop();
    let settings = scx_brep::op::Settings::new().with_budget(limit).with_proofs(proofs());
    let mut scratch = scx_brep::op::Scratch::new();
    let out = f(&mut scx_brep::op::Cx::new(&doc, &settings, &mut scratch, &stop, &scx_brep::op::NoTrace));
    // A step that ran out of the work and failed charges nothing: the scratch counts it.
    account(if scratch.overruns() > 0 { limit } else { scratch.charged() }, limit);
    out
}

/// scx's proofs for this thread's rigor: "Certify geometry" off ([`crate::rigor::Rigor::Fast`])
/// is scx's `Proofs::Sample` (decision 35): the refinement-only proofs are deferred, as
/// `Proofs::Defer` does, and at scx's named sites a decision is taken on a sample as the pin
/// took it, recorded Decided; such faces are marked unchecked ([`crate::Body::unchecked_faces`])
/// until a check proves them. Certified is `Proofs::Prove`.
fn proofs() -> scx_brep::op::Proofs {
    match crate::rigor::rigor() {
        crate::rigor::Rigor::Fast => scx_brep::op::Proofs::Sample,
        crate::rigor::Rigor::Certified => scx_brep::op::Proofs::Prove,
    }
}

/// scx's proofs for this thread's rigor ([`proofs`]), for a query that takes them directly.
pub(crate) fn call_proofs() -> scx_brep::op::Proofs {
    proofs()
}

/// A work budget for scx routines that take one directly: [`work_budget`] units, and, when it is
/// dropped having run out of the token's work limit, that token spent as [`with_cx`] spends it.
pub struct WorkBudget {
    budget: scx_num::budget::Budget,
    limit: u64,
}

/// A [`WorkBudget`] of [`work_budget`] units.
pub fn budget() -> WorkBudget {
    let limit = work_budget();
    WorkBudget { budget: scx_num::budget::Budget::new(limit), limit }
}

impl std::ops::Deref for WorkBudget {
    type Target = scx_num::budget::Budget;
    fn deref(&self) -> &scx_num::budget::Budget {
        &self.budget
    }
}

impl std::ops::DerefMut for WorkBudget {
    fn deref_mut(&mut self) -> &mut scx_num::budget::Budget {
        &mut self.budget
    }
}

impl Drop for WorkBudget {
    fn drop(&mut self) {
        account(self.budget.used(), self.limit);
    }
}

/// scx's stop flag for one call: set when the SolidCraft work over this thread
/// ([`crate::Stop`]) stops, so a closed design or a cancelled dialog stops scx too.
pub struct CallStop {
    flag: Arc<scx_num::budget::Stop>,
    /// Keeps the token's hook alive for the call (the token holds it weakly).
    _hook: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl std::ops::Deref for CallStop {
    type Target = scx_num::budget::Stop;
    fn deref(&self) -> &scx_num::budget::Stop {
        &self.flag
    }
}

/// The stop for one scx call, tied to the token over this thread's work, if any.
pub fn call_stop() -> CallStop {
    let flag = Arc::new(scx_num::budget::Stop::new());
    let hook = crate::stop::current().map(|token| {
        let set = Arc::clone(&flag);
        let hook: Arc<dyn Fn() + Send + Sync> = Arc::new(move || set.set());
        token.on_stop(&hook);
        hook
    });
    CallStop { flag, _hook: hook }
}

pub(crate) fn point(v: [f64; 3]) -> Point3 {
    Point3::new(v[0], v[1], v[2])
}

pub(crate) fn vector(v: [f64; 3]) -> XVec3 {
    XVec3::new(v[0], v[1], v[2])
}

/// A frame at `origin` with z along `z` and any x.
pub(crate) fn frame_along(origin: [f64; 3], z: [f64; 3]) -> Result<Frame, BackendError> {
    let hint = if z[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    Frame::new(point(origin), vector(z), vector(hint)).ok_or_else(|| BackendError::Invalid("a zero or non-finite axis".into()))
}

pub(crate) fn held(body: ScxBody) -> Arc<dyn HeldBody> {
    Arc::new(body)
}

/// An scx result as SolidCraft holds it, with its history over `operands` (operand 0 the body
/// the operation edited) from scx's `changes`: what every operation returns.
pub(crate) fn made(body: scx_brep::Brep, changes: &scx_brep::Changes, operands: &[&ScxBody]) -> Result<Arc<dyn HeldBody>, BackendError> {
    let mut b = ScxBody::hold(body);
    b.history = Some(history::of(&b, changes, operands));
    Ok(held(b))
}

/// A SolidCraft vector as an array.
pub(crate) fn arr(v: solidcraft_kernel_api::Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// A primitive scx made, held with the history of a body made from nothing: each face from its
/// role, every edge new. A face no role names is refused: the body is not the primitive's.
fn primitive_held(body: scx_brep::Brep, roles: &[(FaceId, FaceOrigin)]) -> Result<Arc<dyn HeldBody>, BackendError> {
    use solidcraft_kernel_api::history::{Change, EdgeOrigin, FaceProv};
    let mut b = ScxBody::hold(body);
    let mut faces = Vec::with_capacity(b.ids().faces.len());
    for (i, f) in b.ids().faces.iter().enumerate() {
        let origins: Vec<FaceOrigin> = roles.iter().filter(|(g, _)| g == f).map(|(_, o)| *o).collect();
        if origins.is_empty() {
            return Err(BackendError::Failed(format!("scx: primitive face {i} ({f:?}) has no role")));
        }
        faces.push((i as u64, FaceProv { origins, change: Change::Generated }));
    }
    let edges = (0..b.ids().edges.len()).map(|j| (j as u64, Vec::<EdgeOrigin>::new())).collect();
    b.history = Some(solidcraft_kernel_api::HeldHistory { operands: 0, faces, edges });
    Ok(held(b))
}

impl HeldKernel for ScxKernel {
    fn backend(&self) -> BackendId {
        BackendId(NAME)
    }

    fn from_neutral(&self, body: &solidcraft_kernel_api::NeutralBody) -> Option<Result<solidcraft_kernel_api::HandedOver, BackendError>> {
        Some(handover::from_neutral(body).map(handover::handed_over))
    }

    fn from_step(&self, body: &solidcraft_kernel_api::StepBody) -> Option<Result<solidcraft_kernel_api::HandedOver, BackendError>> {
        Some(handover::from_step(body).map(handover::handed_over))
    }

    fn primitive(&self, p: &Primitive) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        // Each face with the role SolidCraft's construction gives it: a box is its base rectangle
        // (sides -y, +x, +y, -x) extruded, a cylinder its base circle extruded, a sphere a half
        // disc's arc revolved and a torus a circle revolved.
        let made = with_cx(|cx| -> Result<(scx_brep::Brep, Vec<(FaceId, FaceOrigin)>), BackendError> {
            let v = |v: solidcraft_kernel_api::Vec3| [v.x, v.y, v.z];
            match *p {
                Primitive::Box { a, b } => {
                    let (a, b) = (v(a), v(b));
                    let lo = [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2])];
                    let size = [(b[0] - a[0]).abs(), (b[1] - a[1]).abs(), (b[2] - a[2]).abs()];
                    let f = frame_along(lo, [0.0, 0.0, 1.0])?;
                    let size = size.map(Length::from_mm);
                    scx_make::block(&f, size, cx)
                        .map(|m| {
                            let s = m.faces.sides;
                            let mut roles: Vec<(FaceId, FaceOrigin)> =
                                s.iter().enumerate().map(|(segment, &f)| (f, FaceOrigin::Profile { segment })).collect();
                            roles.push((m.faces.bottom, FaceOrigin::Cap { end: false }));
                            roles.push((m.faces.top, FaceOrigin::Cap { end: true }));
                            (m.body, roles)
                        })
                        .map_err(|e| failed("block", e))
                }
                Primitive::Cylinder { base, axis, radius, height } => {
                    // SolidCraft's frame for the axis, its x turned to where SolidCraft starts its
                    // circles (`SEAM_ANGLE`): the seam lies off the axes, so a pick at a rim on an
                    // axis finds the rim, not the seam.
                    let plane = <solidcraft_kernel_api::Plane as solidcraft_geom::PlaneGeom>::from_normal(base, axis)
                        .ok_or_else(|| BackendError::Invalid("cylinder axis".into()))?;
                    let (c, s) = (SEAM_ANGLE.det_cos(), SEAM_ANGLE.det_sin());
                    let x = plane.x * c + plane.y * s;
                    let z = solidcraft_geom::Vec3Geom::cross(plane.x, plane.y);
                    // A negative height runs down the axis from the base.
                    let start = if height < 0.0 { base + z * height } else { base };
                    let f = Frame::new(point(v(start)), vector(v(z)), vector(v(x)))
                        .ok_or_else(|| BackendError::Invalid("a zero or non-finite axis".into()))?;
                    // The profile circle is at the base: the cap there is the start, at the
                    // bottom unless the height runs down the axis.
                    let down = height < 0.0;
                    scx_make::cylinder(&f, Length::from_mm(radius), Length::from_mm(height.abs()), cx)
                        .map(|m| {
                            let roles = vec![
                                (m.faces.wall, FaceOrigin::Profile { segment: 0 }),
                                (m.faces.bottom, FaceOrigin::Cap { end: down }),
                                (m.faces.top, FaceOrigin::Cap { end: !down }),
                            ];
                            (m.body, roles)
                        })
                        .map_err(|e| failed("cylinder", e))
                }
                Primitive::Sphere { center, radius } => {
                    let f = frame_along(v(center), [0.0, 0.0, 1.0])?;
                    scx_make::sphere(&f, Length::from_mm(radius), cx)
                        .map(|m| (m.body, vec![(m.faces.face, FaceOrigin::Profile { segment: 0 })]))
                        .map_err(|e| failed("sphere", e))
                }
                Primitive::Torus { center, major, minor } => {
                    let f = frame_along(v(center), [0.0, 0.0, 1.0])?;
                    scx_make::torus(&f, Length::from_mm(major), Length::from_mm(minor), cx)
                        .map(|m| (m.body, vec![(m.faces.face, FaceOrigin::Profile { segment: 0 })]))
                        .map_err(|e| failed("torus", e))
                }
            }
        });
        Some(made.and_then(|(b, roles)| primitive_held(b, &roles)))
    }

    fn boolean(&self, a: &dyn HeldBody, b: &dyn HeldBody, op: BoolOp) -> Option<Result<Option<Arc<dyn HeldBody>>, BackendError>> {
        Some((|| {
            let (a, b) = (ours(a)?, ours(b)?);
            let op = match op {
                BoolOp::Union => scx_boolean::BooleanOp::Union,
                BoolOp::Cut => scx_boolean::BooleanOp::Subtract,
                BoolOp::Intersect => scx_boolean::BooleanOp::Intersect,
            };
            let (sheet_a, sheet_b) = (pure_sheet(&a.body), pure_sheet(&b.body));
            // Two sheets meet in curves: their intersection has no faces.
            if sheet_a && sheet_b && op == scx_boolean::BooleanOp::Intersect {
                return Ok(None);
            }
            if let Some(tool) = &b.folded {
                let done = with_cx(|cx| scx_paths::combine_folded(&a.body, tool, op, cx)).map_err(|e| match e {
                    scx_paths::PathSweepCause::Folds(fold) => {
                        let (why, at) = crate::sweeps::fold_words(&fold);
                        BackendError::Invalid(why).at(at.into())
                    }
                    e => failed("boolean of a folded sweep", format!("{e:?}")),
                })?;
                // Said by `pinched_boolean`, for a result that is one solid.
                let pinched = |k: &scx_brep::op::WarningKind| matches!(k, scx_brep::op::WarningKind::Pinched { .. });
                warned::say(boolean_word(op), None, &done.report.warnings, pinched);
                pinched_boolean(&done.body, &done.report.warnings);
                if done.body.faces().len() == 0 {
                    return Ok(None);
                }
                let (body, changes, creases_read) = split_crease_turns(done.body, done.changes, a.creases_read.then_some(&a.body));
                let mut made = ScxBody { creases_read, ..ScxBody::hold(body) };
                made.history = Some(history::of(&made, &changes, &[a, b]));
                return Ok(Some(held(made)));
            }
            let (done, whole) = with_cx(|cx| {
                let (sa, sb) = squeezed_operands(&a.body, &b.body, cx).map_err(|e| failed("boolean: squeezing the operands", e))?;
                // A squeeze takes edges away: with as many as before, `a` is as it was given.
                let whole = sa.edges().len() == a.body.edges().len();
                if !sheet_a && !sheet_b {
                    return scx_boolean::boolean(&sa, &sb, op, cx).map(|d| (d, whole)).map_err(|e| boolean_failed(e, [&sa, &sb]));
                }
                let (solid, faces) = sheet_rule(op, sheet_a, sheet_b);
                let rule = scx_boolean::Rule { solid: &*solid, faces: scx_boolean::Faces::Where(&*faces) };
                scx_boolean::combine(&sa, &sb, &rule, cx).map(|d| (d, whole)).map_err(|e| boolean_failed(e, [&sa, &sb]))
            })?;
            // Said by `pinched_boolean`, for a result that is one solid.
            let pinched = |k: &scx_brep::op::WarningKind| matches!(k, scx_brep::op::WarningKind::Pinched { .. });
            warned::say(boolean_word(op), None, &done.report.warnings, pinched);
            pinched_boolean(&done.body, &done.report.warnings);
            if done.body.faces().len() == 0 {
                return Ok(None);
            }
            let (body, changes, creases_read) = split_crease_turns(done.body, done.changes, (whole && a.creases_read).then_some(&a.body));
            let mut made = ScxBody { creases_read, ..ScxBody::hold(body) };
            made.history = Some(history::of(&made, &changes, &[a, b]));
            Ok(Some(held(made)))
        })())
    }

    fn fillet(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcraft_kernel_api::Vec3],
        radius: f64,
        turn: solidcraft_kernel_api::FilletTurn,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        ops::blend::held::fillet(self, body, edges, radius, turn)
    }
    fn fillet_removing(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcraft_kernel_api::Vec3],
        radius: f64,
        turn: solidcraft_kernel_api::FilletTurn,
    ) -> Option<Result<(Arc<dyn HeldBody>, Vec<solidcraft_kernel_api::Vec3>), BackendError>> {
        ops::blend::held::fillet_removing(self, body, edges, radius, turn)
    }
    fn fillet_each(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcraft_kernel_api::Vec3],
        radii: &[f64],
        turn: solidcraft_kernel_api::FilletTurn,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        ops::blend::held::fillet_each(self, body, edges, radii, turn)
    }
    fn chamfer_sides(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcraft_kernel_api::Vec3],
        d1: f64,
        side: solidcraft_kernel_api::ChamferSide,
        flip: bool,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        ops::blend::held::chamfer_sides(self, body, edges, d1, side, flip)
    }
    fn fillet_setback(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcraft_kernel_api::Vec3],
        radius: f64,
        setbacks: &[(solidcraft_kernel_api::Vec3, f64)],
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        ops::blend::held::fillet_setback(self, body, edges, radius, setbacks)
    }
    fn chamfer_carrying_face(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcraft_kernel_api::Vec3],
        distance: f64,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        ops::blend::held::chamfer_carrying_face(self, body, edges, distance)
    }
    fn chamfer_sides_carrying_face(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcraft_kernel_api::Vec3],
        d1: f64,
        side: solidcraft_kernel_api::ChamferSide,
        first: solidcraft_kernel_api::FirstFace,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        ops::blend::held::chamfer_sides_carrying_face(self, body, edges, d1, side, first)
    }
    fn chamfer(&self, body: &dyn HeldBody, edges: &[solidcraft_kernel_api::Vec3], distance: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        ops::blend::held::chamfer(self, body, edges, distance)
    }
    fn shell(&self, body: &dyn HeldBody, open: &[solidcraft_kernel_api::Vec3], thickness: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        ops::offset::shell(self, body, open, thickness)
    }
    fn thicken(&self, body: &dyn HeldBody, thickness: f64, symmetric: bool) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        ops::offset::thicken(self, body, thickness, symmetric)
    }
    fn offset_faces(
        &self,
        body: &dyn HeldBody,
        at: &[solidcraft_kernel_api::Vec3],
        distance: f64,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        ops::offset::offset_faces(self, body, at, distance)
    }
    fn transform_face(
        &self,
        body: &dyn HeldBody,
        at: solidcraft_kernel_api::Vec3,
        translate: solidcraft_kernel_api::Vec3,
        origin: solidcraft_kernel_api::Vec3,
        axis: solidcraft_kernel_api::Vec3,
        angle: f64,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        ops::offset::transform_face(self, body, at, translate, origin, axis, angle)
    }
    fn draft(
        &self,
        body: &dyn HeldBody,
        faces: &[solidcraft_kernel_api::Vec3],
        neutral: &solidcraft_kernel_api::Plane,
        pull: solidcraft_kernel_api::Vec3,
        angle: f64,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        ops::offset::draft(self, body, faces, neutral, pull, angle)
    }
    fn sweep(
        &self,
        plane: &solidcraft_kernel_api::Plane,
        region: &solidcraft_kernel_api::Region2,
        path: &[solidcraft_kernel_api::PathSpan],
        options: &solidcraft_kernel_api::SweepOptions,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        ops::sweep::sweep(self, plane, region, path, options)
    }
    fn sweep_helix(
        &self,
        plane: &solidcraft_kernel_api::Plane,
        region: &solidcraft_kernel_api::Region2,
        helix: &solidcraft_kernel_api::Helix<'_>,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        ops::sweep::sweep_helix(self, plane, region, helix)
    }
    fn loft_regions(
        &self,
        sections: &[(solidcraft_kernel_api::Plane, solidcraft_kernel_api::Region2)],
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        ops::sweep::loft_regions(self, sections)
    }
    fn loft_to_point(
        &self,
        plane: &solidcraft_kernel_api::Plane,
        section: &solidcraft_kernel_api::Loop2,
        apex: solidcraft_kernel_api::Vec3,
        rails: &[Vec<solidcraft_kernel_api::Vec3>],
        fit: solidcraft_kernel_api::RailFit,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        ops::sweep::loft_to_point(self, plane, section, apex, rails, fit)
    }
    fn loft_to_point_tangent(
        &self,
        plane: &solidcraft_kernel_api::Plane,
        section: &solidcraft_kernel_api::Loop2,
        apex: solidcraft_kernel_api::Vec3,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        ops::sweep::loft_to_point_tangent(self, plane, section, apex)
    }
    fn loft(
        &self,
        sections: &[(solidcraft_kernel_api::Plane, solidcraft_kernel_api::Loop2)],
        rails: &[Vec<solidcraft_kernel_api::Vec3>],
        fit: solidcraft_kernel_api::RailFit,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        ops::sweep::loft(self, sections, rails, fit)
    }
    fn extrude(
        &self,
        plane: &solidcraft_kernel_api::Plane,
        regions: &[solidcraft_kernel_api::Region2],
        start: f64,
        end: f64,
        sides: solidcraft_kernel_api::ExtrudeSides<'_>,
    ) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
        ops::profile::extrude(self, plane, regions, start, end, sides)
    }
    fn extrude_material(
        &self,
        plane: &solidcraft_kernel_api::Plane,
        regions: &[solidcraft_kernel_api::Region2],
        start: f64,
        end: f64,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        ops::profile::extrude_material(self, plane, regions, start, end)
    }
    fn extrude_tapered(
        &self,
        plane: &solidcraft_kernel_api::Plane,
        region: &solidcraft_kernel_api::Region2,
        taper: &solidcraft_kernel_api::Taper,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        ops::profile::extrude_tapered(self, plane, region, taper)
    }
    fn revolve(
        &self,
        plane: &solidcraft_kernel_api::Plane,
        regions: &[solidcraft_kernel_api::Region2],
        axis: solidcraft_kernel_api::Axis2,
        angle: f64,
        whole: bool,
        sides: solidcraft_kernel_api::RevolveSides<'_>,
    ) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
        ops::profile::revolve(self, plane, regions, axis, angle, whole, sides)
    }
    fn split_faces(&self, body: &dyn HeldBody, faces: &[u64], tool: &HeldSplitTool<'_>) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        ops::split::split_faces(self, body, faces, tool)
    }
    fn split_body(&self, body: &dyn HeldBody, tool: &HeldSplitTool<'_>) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
        ops::split::split_body(self, body, tool)
    }
    fn split_body_by_faces(
        &self,
        body: &dyn HeldBody,
        sheet: &dyn HeldBody,
        face: u64,
        faces: &[u64],
    ) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
        ops::split::split_body_by_faces(self, body, sheet, face, faces)
    }
    fn split_body_by_sheet_where_it_cuts(
        &self,
        body: &dyn HeldBody,
        sheet: &dyn HeldBody,
        face: u64,
    ) -> Option<Result<Option<Vec<Arc<dyn HeldBody>>>, BackendError>> {
        ops::split::split_body_by_sheet_where_it_cuts(self, body, sheet, face)
    }
    fn trim_keep(
        &self,
        body: &dyn HeldBody,
        tool: &HeldSplitTool<'_>,
        keep: solidcraft_kernel_api::TrimKeep<'_>,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        ops::split::trim_keep(self, body, tool, keep)
    }
    fn restore(&self, stored: &StoredBody) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        queries::restore(self, stored)
    }
}

/// A body saved before scx, opened ([`read_saved`]).
pub(crate) struct OpenedSaved {
    pub(crate) body: ScxBody,
    /// Whether scx's faces are proven to be the record's, one for one and in its order.
    pub(crate) faces: bool,
    /// The same of the edges.
    pub(crate) edges: bool,
    /// Whether the record trims a face further than once round its surface ([`saved_trims`]).
    pub(crate) past_a_turn: bool,
}

/// A body saved by SolidCraft before scx (solidcore's saved form, `SCBREP05` bytes, in old
/// design files), opened by `solidcraft_solidcore_compat` and held as scx holds it. Opening may join, cut or
/// drop faces and edges of the record; whether it did is told from the ids each of them was built
/// with, never from the counts alone.
pub(crate) fn read_saved(bytes: &[u8]) -> Result<OpenedSaved, BackendError> {
    /// Each of `built`, the record's entities in its order, is still itself at its own place in `held`.
    fn same<I: scx_brep::Tracked>(built: &[I], changes: &scx_brep::EntityChanges<I>, held: &[I]) -> bool {
        built.len() == held.len() && built.iter().zip(held).all(|(b, h)| b == h && (changes.is_empty() || changes.kept(*b) == [*h]))
    }
    let read = solidcraft_solidcore_compat::read(bytes, &solidcraft_solidcore_compat::Limits::FORMAT)
        .map_err(|e| failed("solidcraft_solidcore_compat::read", e))?;
    let opened = with_cx(|cx| solidcraft_solidcore_compat::open(&read.solid, solidcraft_solidcore_compat::Trust::Heal, cx))
        .map_err(|e| failed("solidcraft_solidcore_compat::open", e))?;
    let body = ScxBody::hold(opened.body);
    // The edges the build adds for poles come after the record's own, and make the lengths differ.
    let faces = same(&opened.index.faces, &opened.changes.faces, &body.ids().faces);
    let edges = same(&opened.index.edges, &opened.changes.edges, &body.ids().edges);
    log::debug!(
        "a body saved before scx: {} faces and {} edges in its record, {} and {} as opened; the same faces: {faces}, edges: {edges}",
        read.solid.faces.len(),
        read.solid.edges.len(),
        body.ids().faces.len(),
        body.ids().edges.len()
    );
    Ok(OpenedSaved { body, faces, edges, past_a_turn: saved_trims::past_a_turn(&read.solid) })
}

/// For measurement: the scx body a held body is, if scx holds it.
#[doc(hidden)]
pub fn scx_of(body: &dyn HeldBody) -> Option<&scx_brep::Brep> {
    body.as_any().downcast_ref::<ScxBody>().map(ScxBody::brep)
}

/// For measurement: `a` minus `b` on scx alone, its operands squeezed as every Boolean's are.
#[doc(hidden)]
pub fn boolean_scx(a: &scx_brep::Brep, b: &scx_brep::Brep) -> Result<scx_brep::Brep, BackendError> {
    with_cx(|cx| {
        let (sa, sb) = squeezed_operands(a, b, cx).map_err(|e| failed("boolean: squeezing the operands", e))?;
        scx_boolean::boolean(&sa, &sb, scx_boolean::BooleanOp::Subtract, cx).map(|d| d.body).map_err(|e| boolean_failed(e, [&sa, &sb]))
    })
}

/// A Boolean's operands as scx's caller contract has them (PF1853; the pin tidied them inside
/// its Boolean, scx leaves it to the caller): `b`'s edges lying wholly within a vertex accuracy
/// of `a` squeezed into one vertex each, then `a`'s against that `b`
/// (`scx_repair::squeezed_into`). Each comes back as it came when nothing of it is squeezed.
/// The squeeze removes the squeezed edges and keeps the ids of every face and edge it keeps,
/// so the Boolean's history still names the operands as they came.
pub(crate) fn squeezed_operands(
    a: &scx_brep::Brep,
    b: &scx_brep::Brep,
    cx: &mut scx_brep::op::Cx<'_>,
) -> std::result::Result<(scx_brep::Brep, scx_brep::Brep), scx_repair::RepairError> {
    let b = scx_repair::squeezed_into(b, a, cx)?.body;
    let a = scx_repair::squeezed_into(a, &b, cx)?.body;
    Ok((a, b))
}

/// A Boolean's name in a warning's words.
fn boolean_word(op: scx_boolean::BooleanOp) -> &'static str {
    match op {
        scx_boolean::BooleanOp::Union => "join",
        scx_boolean::BooleanOp::Subtract => "cut",
        scx_boolean::BooleanOp::Intersect => "intersection",
    }
}

/// A feature notice for each kind of region an operation left out as thinner than the model's
/// resolution (scx's `FeatureRemoved` warnings, decisions 17 and 32; a rim strip beside a rod a
/// hair into a thread, PF3006): what it did, and how many times. The body is valid all the same.
pub(crate) fn removed_notices(warnings: &[scx_brep::op::Warning]) {
    use scx_brep::op::{Removal, WarningKind};
    let mut opened = 0usize;
    let mut closed = 0usize;
    let mut collapsed = 0usize;
    let mut other = 0usize;
    for w in warnings {
        match w.kind {
            WarningKind::FeatureRemoved { how: Removal::Opened } => opened += 1,
            WarningKind::FeatureRemoved { how: Removal::Closed } => closed += 1,
            WarningKind::FeatureRemoved { how: Removal::Collapsed } => collapsed += 1,
            // A narrow flat a round or chamfer asked across it took whole: as asked, and no matter of the
            // resolution.
            WarningKind::FeatureRemoved { how: Removal::Rounded } => {}
            WarningKind::FeatureRemoved { .. } => other += 1,
            _ => {}
        }
    }
    let times = |n: usize| if n == 1 { String::new() } else { format!(" ({n} places)") };
    if opened > 0 {
        crate::validation::notice(format!("a wall thinner than the model's resolution was opened{}", times(opened)));
    }
    if closed > 0 {
        crate::validation::notice(format!("a gap thinner than the model's resolution was closed{}", times(closed)));
    }
    if collapsed > 0 {
        crate::validation::notice(format!("a face narrower than the model's resolution was merged into the faces beside it{}", times(collapsed)));
    }
    if other > 0 {
        crate::validation::notice(format!("a region thinner than the model's resolution was left out{}", times(other)));
    }
}

/// A feature notice where the operation's result touches itself at a point alone (scx's `Pinched`
/// warnings, PF8581 and PF7206), said with the first point's place after `what`. The body is built as
/// it is.
pub(crate) fn pinched_notice(warnings: &[scx_brep::op::Warning], what: &str) {
    let mut places = warnings.iter().filter_map(|w| match w.kind {
        scx_brep::op::WarningKind::Pinched { at: [x, y, z] } => Some(solidcraft_values::Vec3::new(x.mm(), y.mm(), z.mm())),
        _ => None,
    });
    let Some(first) = places.next() else { return };
    crate::validation::warning_at(crate::failure::location::Site::point(first));
    let more = match places.count() {
        0 => String::new(),
        n => format!(" and at {n} more"),
    };
    let at = crate::text::point_text(first);
    crate::validation::notice(format!("{what} near {at}{more}: the parts on either side share only that point there"));
}

/// [`pinched_notice`] of a Boolean's result, where it is one solid. Solids that only touch are bodies
/// of their own once the feature is made, and it says so itself.
fn pinched_boolean(made: &scx_brep::Brep, warnings: &[scx_brep::op::Warning]) {
    if made.regions().filter(|r| r.is_solid()).count() < 2 {
        pinched_notice(warnings, "the result touches itself at a single point");
    }
}

/// A body of sheets only: some face, and no solid region.
fn pure_sheet(b: &scx_brep::Brep) -> bool {
    b.faces().len() > 0 && !b.regions().any(scx_brep::Region::is_solid)
}

type CellTest = Box<dyn Fn(scx_boolean::Membership) -> bool>;
type FaceTest = Box<dyn Fn(scx_boolean::Membership, scx_boolean::Membership) -> bool>;

/// The cells and faces a boolean with a sheet operand keeps (`sa`, `sb`: which operand is a
/// sheet), as solidcore's non-manifold boolean kept them: an operand's face stays where it
/// lies in the other's void (union), in its solid (intersection), or, for a cut, `a`'s faces
/// in `b`'s void and `b`'s in `a`'s solid. A sheet bounds no volume, so only the solid
/// operand's bit decides; a sheet's own bit (on one side of its pieces) is ignored.
fn sheet_rule(op: scx_boolean::BooleanOp, sa: bool, sb: bool) -> (CellTest, FaceTest) {
    use scx_boolean::{BooleanOp, Membership};
    let never: CellTest = Box::new(|_| false);
    if sa && sb {
        // Union keeps both sheets; a cut keeps `a`'s pieces, the faces with no operand on
        // either side (a piece of `b` has `b` on one side).
        return match op {
            BooleanOp::Union => (never, Box::new(|_, _| true)),
            _ => (never, Box::new(|m: Membership, o: Membership| m == o)),
        };
    }
    let s = usize::from(sa); // the solid operand
    let inside: FaceTest = Box::new(move |m, o| m.contains(s) && o.contains(s));
    let outside: FaceTest = Box::new(move |m, o| !m.contains(s) && !o.contains(s));
    match op {
        BooleanOp::Intersect => (never, inside),
        BooleanOp::Union => (Box::new(move |m| m.contains(s)), outside),
        // A sheet less a solid: the sheet outside it.
        BooleanOp::Subtract if sa => (never, outside),
        // A solid less a sheet: the solid, the sheet inside it kept as walls.
        BooleanOp::Subtract => (Box::new(move |m| m.contains(s)), inside),
    }
}

/// For measurement: the kind of each face's surface of the scx body a held body is.
#[doc(hidden)]
pub fn surface_kinds(body: &dyn HeldBody) -> Vec<String> {
    scx_of(body).map_or_else(Vec::new, |b| {
        b.faces().map(|f| format!("{:?}", f.surface()).split([' ', '{', '(']).next().unwrap_or_default().to_owned()).collect()
    })
}

/// A boolean's result with each edge cut where its crease turns over
/// ([`scx_bodyq::crease_turns`]): two tubes mitred meet along an ellipse that is convex on one
/// side of the bend and concave on the other, the tubes tangent where it turns over. There it is
/// two edges, each a blend takes on its own (a round cannot pass from one side of the faces to
/// the other), as a part another CAD made has them (main's `split_crease_flips`). Only edges
/// between two curved faces are looked at, and not those between two cylinders that touch
/// nowhere ([`scx_bodyq::cylinders_touch`]: their normals are never parallel). The cuts only add
/// vertices on edges, which the result is whole without, so where one fails the result stands
/// as it was. The changes are the boolean's and then the cuts', over the boolean's operands.
///
/// `read`: the first operand, where its creases were all looked at before, so only those the
/// boolean made or changed are ([`CreasesBefore`]). Joining many bodies one after another would otherwise
/// look at every earlier crease again at each step. Also given back: whether every crease of the
/// result has now been looked at.
fn split_crease_turns(body: scx_brep::Brep, changes: scx_brep::Changes, read: Option<&scx_brep::Brep>) -> (scx_brep::Brep, scx_brep::Changes, bool) {
    use scx_surface::Surface;
    let curved = |f: FaceId| body.face(f).map(|x| x.surface().clone()).filter(|s| !matches!(s, Surface::Plane(_)));
    let mut cuts: Vec<(scx_brep::EdgeId, Vec<f64>)> = Vec::new();
    let mut all_read = true;
    let before = read.map(|first| CreasesBefore::of(first, &changes));
    let (mut budget, stop) = (scx_num::budget::Budget::new(1 << 28), call_stop());
    for e in body.edges() {
        let faces: Vec<FaceId> = e.fins().map(|fin| fin.face).collect();
        let [fa, fb] = faces.as_slice() else {
            // It may yet come to lie between two faces, as it is.
            all_read &= matches!(e.shape(), scx_brep::EdgeShape::Collapsed);
            continue;
        };
        if fa == fb || before.as_ref().is_some_and(|b| b.holds(e.id(), [*fa, *fb])) {
            continue;
        }
        let (Some(sa), Some(sb)) = (curved(*fa), curved(*fb)) else { continue };
        if let (Surface::Cylinder(ca), Surface::Cylinder(cb)) = (&sa, &sb)
            && !scx_bodyq::cylinders_touch(ca, cb)
        {
            continue;
        }
        #[cfg(test)]
        CREASES.with(|n| n.set(n.get() + 1));
        match scx_bodyq::crease_turns(&body, e.id(), crate::smooth_edges::ANGLE, &mut budget, &stop) {
            Ok(t) if !t.turns.is_empty() => cuts.push((e.id(), t.turns.iter().map(|(t, _)| *t).collect())),
            Ok(_) => {}
            Err(err) => {
                all_read = false;
                log::debug!("boolean: edge {:?} left whole where its crease may turn over: {err}", e.id());
            }
        }
    }
    if cuts.is_empty() {
        return (body, changes, all_read);
    }
    let mut out = (body.clone(), changes.clone());
    for (edge, mut ts) in cuts {
        // The largest first: the edge keeps its id up to each cut, the rest a new edge.
        ts.sort_by(|a, b| b.total_cmp(a));
        for t in ts {
            let split = with_cx(|cx| scx_local::split_edge(&out.0, edge, t, cx).map_err(|e| BackendError::Failed(e.to_string())));
            match split {
                Ok(s) => {
                    let next = s.done.changes;
                    let changes = out.1.then(next, &s.done.body, |o| o);
                    out = (s.done.body, changes);
                }
                Err(e) => {
                    log::debug!("boolean: edges left whole where their crease turns over: {e}");
                    return (body, changes, false);
                }
            }
        }
    }
    (out.0, out.1, all_read)
}

#[cfg(test)]
thread_local! {
    /// How many creases [`split_crease_turns`] has looked at on this thread.
    static CREASES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Which creases an edit left as they were. Where a crease turns over follows from its curve and
/// its two surfaces, so one with none of them new or changed turns over nowhere it did not before.
struct CreasesBefore<'a> {
    first: &'a scx_brep::Brep,
    changes: &'a scx_brep::Changes,
    /// The edges and faces that kept their number and took others in, or were cut into pieces. The
    /// edit need not list them as touched, and which piece keeps the number is scx's own choice.
    edges: std::collections::BTreeSet<scx_brep::EdgeId>,
    faces: std::collections::BTreeSet<FaceId>,
}

impl<'a> CreasesBefore<'a> {
    fn of(first: &'a scx_brep::Brep, changes: &'a scx_brep::Changes) -> Self {
        fn parted<I: Copy + Ord>(c: &scx_brep::EntityChanges<I>) -> std::collections::BTreeSet<I> {
            c.merged.iter().map(|m| m.survivor).chain(c.split.iter().flat_map(|s| s.pieces.iter().copied())).collect()
        }
        Self { first, changes, edges: parted(&changes.edges), faces: parted(&changes.faces) }
    }

    /// Whether `edge`, between `faces`, is the crease it was before the edit: it lay between the
    /// same two then, and none of the three is new or changed.
    fn holds(&self, edge: scx_brep::EdgeId, faces: [FaceId; 2]) -> bool {
        let (e, f) = (&self.changes.edges, &self.changes.faces);
        let kept = |x: FaceId| !self.faces.contains(&x) && f.origins(x).is_none() && f.touch(x) != Some(scx_brep::Touch::Geometry);
        let same_faces = || {
            let before: Vec<FaceId> = self.first.edge(edge).into_iter().flat_map(|e| e.fins().map(|fin| fin.face).collect::<Vec<_>>()).collect();
            before == faces || before == [faces[1], faces[0]]
        };
        !self.edges.contains(&edge) && e.origins(edge).is_none() && e.touch(edge).is_none() && faces.into_iter().all(kept) && same_faces()
    }
}

#[cfg(test)]
mod crease_tests;
