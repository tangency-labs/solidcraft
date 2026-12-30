//! Reference triangles belong to a definition, even while its occurrences move. Keep one lazy
//! source mesh and map it into each pose; retain the exact placed B-rep separately in ModelBody.
use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::sync::{Arc, OnceLock};

use cad_values::Vec3;
use solidcraft_geom::Mesh;
use solidcraft_kernel::api::TessPlan;
use solidcraft_kernel::{self as kernel, Body};

use super::ModelBody;

/// Pick indices use the mesh address as a key. Keep it stable across failed
/// display reads without publishing a successful mesh in the definition.
pub(super) fn empty_mesh() -> Arc<Mesh> {
    static EMPTY: OnceLock<Arc<Mesh>> = OnceLock::new();
    EMPTY.get_or_init(Arc::default).clone()
}

/// Display reads share a failure just as they share a mesh. Only an explicit
/// request for a fallible result may try the same definition again.
#[derive(Clone, Copy)]
pub(super) enum MeshRead {
    Display,
    Retry,
}

/// Only successful meshes are published. Serialize cold attempts (including retries)
/// per definition, keeping the last error available to the viewport without meshing
/// again. Reading a warm mesh still takes no lock.
#[derive(Debug, Default)]
pub(crate) struct MeshCell {
    pub(super) ready: OnceLock<Arc<Mesh>>,
    failure: std::sync::Mutex<Option<Box<kernel::KernelError>>>,
}

impl MeshCell {
    pub(super) fn get(&self) -> Option<&Arc<Mesh>> {
        self.ready.get()
    }

    fn make(&self, read: MeshRead, build: impl FnOnce() -> kernel::Result<Mesh>) -> kernel::Result<Arc<Mesh>> {
        if let Some(mesh) = self.get() {
            return Ok(mesh.clone());
        }
        let mut failure = self.failure.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(mesh) = self.get() {
            return Ok(mesh.clone());
        }
        if let (MeshRead::Display, Some(error)) = (read, failure.as_deref()) {
            return Err(error.clone());
        }
        match build() {
            Ok(mesh) => {
                *failure = None;
                Ok(self.ready.get_or_init(|| Arc::new(mesh)).clone())
            }
            Err(error) => {
                if failure.as_deref() != Some(&error) {
                    log::warn!("Display tessellation failed: {error}");
                    *failure = Some(Box::new(error.clone()));
                }
                Err(error)
            }
        }
    }
}

/// A cache that left a body out can notice a successful retry without retaining
/// the definition or asking the kernel to mesh it again.
#[derive(Clone, Debug)]
pub struct MissingReference(std::sync::Weak<MeshCell>);

impl MissingReference {
    pub fn recovered(&self) -> bool {
        self.0.upgrade().is_some_and(|cell| cell.get().is_some())
    }
}

impl ModelBody {
    /// Reuse only an already computed display mesh of the same native import.
    /// Keep this body's exact geometry, names and placement independent.
    pub(super) fn share_native_display_mesh(&self, previous: &Self) {
        if self.mesh.get().is_some() || self.mesh_placement.is_some() || self.mirrored_mesh.is_some() {
            return;
        }
        let Some(prior) = previous.mesh.get() else { return };
        if prior.triangle_count() == 0
            || previous.body.is_mesh()
            || self.body.is_mesh()
            || previous.body.split_lines().is_some()
            || self.body.split_lines().is_some()
            || previous.body.has_pending_lazy_record()
            || self.body.has_pending_lazy_record()
            || previous.display_tol().to_bits() != self.display_tol().to_bits()
            || !crate::is_identity(&previous.source_transform)
            || !crate::is_identity(&self.source_transform)
        {
            return;
        }
        let (Ok(before), Ok(now)) = (previous.body.try_record(), self.body.try_record()) else { return };
        if before == now {
            let _ = self.mesh.ready.set(Arc::clone(prior));
        }
    }

    /// The immutable definition the browser mesher receives. Its reference tolerance
    /// is `display_tol`, independent of placement and of the viewport's display quality.
    pub fn reference_body(&self) -> &Body {
        self.mesh_placement.as_deref().map_or(&self.body, PlacedMesh::body)
    }

    /// A box round what is drawn of [`ModelBody::reference_body`]: of its triangles once they are
    /// made, worked out once, and of its edges ([`Body::outline_bounds`]) until then. A dome reaches
    /// past its edges, so a view of its middle needs the first.
    pub fn reference_bounds(&self) -> solidcraft_geom::Aabb3 {
        let Some(placed) = self.mesh_placement.as_deref() else {
            return if self.reference_ready() { self.mesh_bounds() } else { self.outline_bounds() };
        };
        match placed.mesh.get() {
            Some(mesh) => *placed.queries.bounds.get_or_init(|| mesh.bounds()),
            None => placed.body.outline_bounds(),
        }
    }

    fn reference_cell(&self) -> &Arc<MeshCell> {
        self.mesh_placement.as_deref().map_or(&self.mesh, |placed| &placed.mesh)
    }

    /// Watch the source shared by all placements, even if a retry races the failed read.
    pub fn missing_reference(&self) -> MissingReference {
        MissingReference(Arc::downgrade(self.reference_cell()))
    }

    /// Has this placement's source already been meshed? Does not make a moved copy.
    pub fn reference_ready(&self) -> bool {
        self.reference_cell().get().is_some()
    }

    /// The last failure of this definition, if any. Never wait for a worker here.
    pub fn reference_error(&self) -> Option<kernel::KernelError> {
        let cell = self.reference_cell();
        if cell.get().is_some() {
            return None;
        }
        cell.failure.try_lock().ok()?.as_deref().cloned()
    }

    /// Publish the reference tessellation returned by the browser's worker. Never
    /// replace a mesh another reader has already made. Approximate levels belong
    /// only to the viewport, never to this cell.
    pub fn accept_reference(&self, mesh: Mesh) -> bool {
        let body = self.reference_body();
        if mesh.triangle_count() == 0
            || !mesh.buffers_within(solidcraft_geom::MeshBufferLimits {
                positions: 1_000_000,
                triangles: 1_000_000,
                edges: body.edge_count(),
                stations: 1_000_000,
                faces: body.face_count(),
                unowned_face: None,
            })
        {
            return false;
        }
        let _ = self.reference_cell().ready.set(Arc::new(mesh));
        true
    }

    /// Make the mesh the view draws this body from, and its box, on the thread that built the body
    /// rather than on the window's. For drawing only: the body stays the solid it is.
    pub fn make_drawn(&self) {
        let q = crate::display_quality::current();
        if q != crate::display_quality::DisplayQuality::Normal {
            let _ = self.plan_mesh_at(q);
        }
        let _ = self.mesh_bounds();
    }

    /// This body, `old` moved by `transform`, drawn from `old`'s display mesh moved where that is
    /// made already: a moved solid is not meshed again to be drawn.
    #[must_use]
    pub fn drawn_from(self, old: &ModelBody, transform: &crate::Mat) -> Self {
        if old.mesh.get().is_some()
            && let Some(placed) = PlacedMesh::new(old, transform)
            && let Ok(mesh) = placed.mesh()
        {
            let _ = self.mesh.ready.set(mesh);
        }
        self
    }

    /// [`ModelBody::mesh`] without keeping a placement's moved copy with the body: for a one-off
    /// reader (a thumbnail), which must not leave every placed part's triangles in memory.
    pub fn mesh_uncached(&self) -> kernel::Result<Arc<Mesh>> {
        match (self.mesh.get(), self.mesh_placement.as_deref()) {
            (None, Some(placed)) => placed.mesh(),
            _ => self.try_mesh(),
        }
    }
}

// Compare actual definition meshes only on demand. Never keep a previous model.
#[derive(Debug)]
pub(super) struct OldReference {
    old: Arc<Mesh>,
    equal: OnceLock<bool>,
}

impl OldReference {
    pub(super) fn new(old: Arc<Mesh>) -> Self {
        Self { old, equal: OnceLock::new() }
    }

    fn matches(&self, new: &Mesh) -> bool {
        *self.equal.get_or_init(|| {
            let old = &*self.old;
            // A native record match may already have installed this very Arc.
            if std::ptr::eq(old, new) {
                return true;
            }
            let points = |a: &[Vec3], b: &[Vec3]| {
                a.len() == b.len()
                    && a.iter()
                        .zip(b)
                        .all(|(u, v)| u.x.to_bits() == v.x.to_bits() && u.y.to_bits() == v.y.to_bits() && u.z.to_bits() == v.z.to_bits())
            };
            // All inputs read by moved(), including per-edge flags and face IDs.
            let Mesh {
                positions,
                normals,
                triangles,
                tri_face,
                edges,
                display_only_edges,
                seams,
                smooth_edges,
                tangent_edges,
                sharp_edges,
                edge_faces,
            } = new;
            old.triangle_indices() == triangles.as_slice()
                && old.tri_face == *tri_face
                && old.display_only_edges == *display_only_edges
                && old.seams == *seams
                && old.smooth_edges == *smooth_edges
                && old.tangent_edges == *tangent_edges
                && old.sharp_edges == *sharp_edges
                && old.edge_faces == *edge_faces
                && points(&old.positions, positions)
                && points(&old.normals, normals)
                && old.edges.len() == edges.len()
                && old.edges.iter().zip(edges).all(|(a, b)| points(a, b))
        })
    }
}

/// For short batches of small rigid moves, amortize thread startup over
/// several jobs. Missing, large or edge-heavy meshes keep the usual limit.
/// Only the worker cap changes. Every placement and mesh is still evaluated.
pub(super) fn move_workers<'a>(mut references: impl ExactSizeIterator<Item = Option<&'a Mesh>>) -> usize {
    let count = references.len();
    let small = |mesh: &Mesh| {
        mesh.triangle_count() <= 8192
            && mesh.positions.len() <= 16384
            && mesh.normals.len() <= 16384
            && mesh.edges.len() <= 128
            && mesh.edges.iter().all(|edge| edge.len() <= 128)
    };
    if count <= 128 && references.all(|mesh| mesh.is_some_and(small)) { count.div_ceil(16).max(1) } else { 16 }
}

#[derive(Debug)]
struct PriorCopy {
    reference: Arc<OldReference>,
    placed: Arc<Mesh>,
}

pub(super) type RunningOnCell = Arc<std::sync::Mutex<Option<Box<(Body, Arc<kernel::RunningOn>)>>>>;

#[derive(Debug)]
pub(super) struct PlacedMesh {
    prior: Option<std::sync::Mutex<Option<PriorCopy>>>,
    body: Body,
    mesh: Arc<MeshCell>,
    /// The box of `mesh`, unmoved ([`ModelBody::reference_bounds`]), in the definition's own answers.
    /// Shared by every placement, as the mesh is: the box goes over all its points.
    queries: Arc<super::GeometryQueries>,
    /// The definition's display plans and their meshes by display quality (its own cells):
    /// each placement draws them moved, so a part is planned once however often it is placed.
    plans: Arc<[OnceLock<Option<Arc<TessPlan>>>; 4]>,
    plan_meshes: Arc<[OnceLock<Option<Arc<Mesh>>>; 4]>,
    /// The definition's whole-edge continuation table ([`ModelBody::running_on`]), shared by
    /// every proper rigid placement: edge continuation depends only on topology, surface
    /// identity, tangency and crease closings, all invariant under rigid motion, and matches the
    /// definition's display edge indices in `mesh`.
    running_on: RunningOnCell,
    /// The definition's own opposite hand: a copy of a copy is a rigid move of that.
    opposite_hand: Arc<OnceLock<Box<OppositeHand>>>,
    transform: crate::Mat,
    pub(super) tolerance: f64,
}

/// A body's opposite hand: the first mirrored copy made of it, and the matrix that made it. A
/// reflection reverses each face's edge walk, so a copy can't be drawn from its source's triangles.
/// Two reflections do cancel, though: every later mirrored copy of the body, wherever dragging a
/// placement puts it, is a proper rigid move of this one, whose triangles are made once.
#[derive(Debug)]
pub(super) struct OppositeHand {
    /// The body it mirrors, to tell a holder whose body was replaced.
    source: Body,
    definition: ModelBody,
    matrix: crate::Mat,
}

impl PlacedMesh {
    /// Where `copy` (`source` transformed by `matrix`) stands relative to `source`'s opposite
    /// hand. `None` shows it from its own mesh: a matrix that isn't a reflection of the first.
    /// A copy of a copy goes by what its source is drawn from, which outlives that source.
    pub(super) fn mirrored(source: &ModelBody, copy: &Body, matrix: &crate::Mat) -> Option<Self> {
        let (cell, body, matrix) = match source.mirrored_mesh.as_deref() {
            Some(drawn) => (&drawn.opposite_hand, &drawn.body, crate::mat_mul(matrix, &drawn.transform)),
            None => (&source.opposite_hand, &source.body, *matrix),
        };
        let hand = cell.get_or_init(|| {
            Box::new(OppositeHand { source: body.clone(), definition: ModelBody::new(String::new(), copy.clone(), source.feature), matrix })
        });
        if !same_triangles(&hand.source, body) {
            return None;
        }
        Self::new(&hand.definition, &crate::mat_mul(&matrix, &crate::mat_inverse(&hand.matrix)?))
    }

    /// Share the original definition, never a chain of previously placed meshes. A source's
    /// OnceLock lives with its immutable geometry, so edits get a new source automatically.
    pub(super) fn new(source: &ModelBody, transform: &crate::Mat) -> Option<Self> {
        if !proper_rigid(transform) {
            return None;
        }
        Some(match source.mesh_placement.as_deref().or(source.mirrored_mesh.as_deref()) {
            Some(original) => Self {
                prior: None,
                body: original.body.clone(),
                mesh: original.mesh.clone(),
                queries: original.queries.clone(),
                plans: original.plans.clone(),
                plan_meshes: original.plan_meshes.clone(),
                running_on: original.running_on.clone(),
                opposite_hand: original.opposite_hand.clone(),
                transform: crate::mat_mul(transform, &original.transform),
                tolerance: original.tolerance,
            },
            None => Self {
                prior: None,
                body: source.body.clone(),
                mesh: source.mesh.clone(),
                queries: source.geometry_queries.clone(),
                plans: source.plan.clone(),
                plan_meshes: source.plan_mesh.clone(),
                running_on: source.running_on.clone(),
                opposite_hand: source.opposite_hand.clone(),
                transform: *transform,
                tolerance: source.display_tol(),
            },
        })
    }

    /// Identity of the definition's display cells, shared by every placement of it.
    pub(super) fn definition_id(&self) -> usize {
        Arc::as_ptr(&self.mesh) as usize
    }

    /// The definition's display cells, whose address is [`PlacedMesh::definition_id`].
    pub(super) fn definition_cell(&self) -> Arc<MeshCell> {
        self.mesh.clone()
    }

    /// The definition's body, in the definition's place.
    pub(super) fn body(&self) -> &Body {
        &self.body
    }

    /// The definition's body and whole-edge continuation cache ([`ModelBody::running_on`]).
    pub(super) fn running_on_cell(&self) -> (&Body, &RunningOnCell) {
        (&self.body, &self.running_on)
    }

    /// Where this placement puts the definition.
    pub(super) fn transform(&self) -> &crate::Mat {
        &self.transform
    }

    pub(super) fn consider_reference(&mut self, reference: Arc<OldReference>, placed: Arc<Mesh>) {
        self.prior = Some(std::sync::Mutex::new(Some(PriorCopy { reference, placed })));
    }

    /// Inspect only a mesh that is already resident, for scheduling.
    pub(super) fn cached_reference(&self) -> Option<&Mesh> {
        self.mesh.get().map(Arc::as_ref)
    }

    /// A scheduling hint only. Checking does not consume the candidate or
    /// materialise any mesh. The regular mesh path still validates each copy.
    pub(super) fn has_ready_copy(&self) -> bool {
        let (Some(prior), Some(input)) = (&self.prior, self.mesh.get()) else {
            return false;
        };
        prior.try_lock().is_ok_and(|p| p.as_ref().is_some_and(|copy| Arc::ptr_eq(input, &copy.reference.old)))
    }

    pub(super) fn mesh(&self) -> kernel::Result<Arc<Mesh>> {
        let (source, _) = self.source_mesh(MeshRead::Retry)?;
        Ok(self.moved_or_prior(&source))
    }

    /// The definition's mesh `source` moved here: the copy an earlier model made, where that was
    /// made of the very same mesh.
    pub(super) fn moved_or_prior(&self, source: &Mesh) -> Arc<Mesh> {
        if let Some(prior) = self.prior.as_ref().and_then(|p| p.lock().ok()?.take())
            && prior.reference.matches(source)
        {
            return prior.placed;
        }
        Arc::new(self.moved(source))
    }

    /// The definition's display plan at quality `q` (made once, in its own cell), moved here.
    pub(super) fn plan(&self, q: crate::display_quality::DisplayQuality, name: &str) -> Option<Arc<TessPlan>> {
        let source = definition_plan(&self.body, self.plans.get(q.index())?, q, name)?;
        Some(Arc::new(kernel::transformed_plan(&source, &self.transform)))
    }

    /// The definition's display plan at quality `q`, made once in its own cell
    /// ([`ModelBody::warm_plan_in_place`]).
    pub(super) fn warm_plan(&self, q: crate::display_quality::DisplayQuality, name: &str) {
        if let Some(cell) = self.plans.get(q.index()) {
            let _ = definition_plan(&self.body, cell, q, name);
        }
    }

    /// The definition's display plan mesh at quality `q`, moved here.
    pub(super) fn plan_mesh(&self, q: crate::display_quality::DisplayQuality, name: &str) -> Option<Arc<Mesh>> {
        let (source, _) = self.source_plan_mesh(q, name)?;
        Some(Arc::new(self.moved(&source)))
    }

    /// The definition's reference mesh (shared by every placement of it) and this placement.
    pub(super) fn source_mesh(&self, read: MeshRead) -> kernel::Result<(Arc<Mesh>, crate::Mat)> {
        Ok((reference_mesh(&self.body, &self.mesh, &self.plans, read, || self.tolerance)?, self.transform))
    }

    /// The definition's display plan mesh at quality `q` (shared by every placement of it) and
    /// this placement.
    /// The definition's plan meshes, by display quality (made or not yet).
    pub(super) fn plan_mesh_cells(&self) -> &Arc<[OnceLock<Option<Arc<Mesh>>>; 4]> {
        &self.plan_meshes
    }

    pub(super) fn source_plan_mesh(&self, q: crate::display_quality::DisplayQuality, name: &str) -> Option<(Arc<Mesh>, crate::Mat)> {
        let cell = self.plan_meshes.get(q.index())?;
        let source = cell
            .get_or_init(|| {
                let plan = definition_plan(&self.body, self.plans.get(q.index())?, q, name)?;
                self.body.mesh_of(&plan).ok().map(Arc::new)
            })
            .clone()?;
        Some((source, self.transform))
    }

    /// `source` (in the definition's place) moved by this placement.
    pub(super) fn moved(&self, source: &Mesh) -> Mesh {
        Mesh {
            positions: source.positions.iter().map(|p| crate::apply_point(&self.transform, *p)).collect(),
            normals: source.normals.iter().map(|n| crate::apply_vector(&self.transform, *n)).collect(),
            edges: source.edges.iter().map(|edge| edge.iter().map(|p| crate::apply_point(&self.transform, *p)).collect()).collect(),
            display_only_edges: source.display_only_edges,
            triangles: source.triangles.clone(),
            tri_face: source.tri_face.clone(),
            edge_faces: source.edge_faces.clone(),
            seams: source.seams.clone(),
            smooth_edges: source.smooth_edges.clone(),
            tangent_edges: source.tangent_edges.clone(),
            sharp_edges: source.sharp_edges.clone(),
        }
    }
}

/// Whether two bodies mesh to the same triangles: the same shape, split along the same lines.
pub(super) fn same_triangles(a: &Body, b: &Body) -> bool {
    a.same_shape(b)
        && match (a.split_lines(), b.split_lines()) {
            (Some(x), Some(y)) => Arc::ptr_eq(x, y),
            (None, None) => true,
            _ => false,
        }
}

impl ModelBody {
    /// Indexed geometry underlying `mesh_in_place` for a mesh body without authored shading
    /// normals. A rigid occurrence uses the definition's triangles in the definition's frame.
    pub fn flat_mesh_in_place(&self) -> Option<(&[Vec3], &[[u32; 3]])> {
        self.flat_mesh_body_in_place()?.triangle_mesh()
    }

    /// The body's indexed source in the frame of `mesh_in_place`. Clone this to share the
    /// source with a background worker.
    pub fn flat_mesh_body_in_place(&self) -> Option<&Body> {
        let body = self.mesh_placement.as_deref().map_or(&self.body, |placed| &placed.body);
        body.triangle_corner_normals()?.is_empty().then_some(body)
    }

    /// Keep the meshes `old` holds when this body is the same shape: a feature evaluated again
    /// that gives the same solids (an import, from its shared file) doesn't mesh them again.
    pub(super) fn keep_meshes_of(&mut self, old: &ModelBody) {
        if same_triangles(&self.body, &old.body) {
            self.mesh = old.mesh.clone();
            self.plan = old.plan.clone();
            self.plan_mesh = old.plan_mesh.clone();
            self.held_plan = old.held_plan.clone();
            self.opposite_hand = old.opposite_hand.clone();
            self.running_on = old.running_on.clone();
        }
    }

    /// Draw this body, which is `old` moved by `transform` (a body moved to another component),
    /// from `old`'s triangles and display plans: the very ones for the identity, moved for
    /// another rigid motion. Moving a pattern of bodies then meshes none of them again.
    pub(crate) fn drawn_as_moved(&mut self, old: &ModelBody, transform: &crate::Mat) {
        if crate::is_identity(transform) && same_triangles(&self.body, &old.body) {
            self.keep_meshes_of(old);
            self.mesh_placement = old.mesh_placement.clone();
            self.mirrored_mesh = old.mirrored_mesh.clone();
        } else {
            self.mesh_placement = PlacedMesh::new(old, transform).map(Arc::new);
        }
    }
}

/// A set of display cells kept together, held apart from the body that fills them: a body's own
/// cells (its reference mesh, its display plans and their meshes at each quality), its edge
/// polylines, or the definition cells a placed or mirrored copy shares with the other copies of
/// its definition. A result the evaluation cache keeps pays for the units of its bodies once they
/// are filled and no state of the design holds them ([`super::EvalCache`]): they are filled
/// after the result is kept, when a view or a check (Clearance, Interference) meshes the body,
/// and every clone of the body shares them.
#[derive(Clone, Debug)]
pub(super) enum DisplayUnit {
    Own {
        mesh: Arc<MeshCell>,
        plan: Arc<[OnceLock<Option<Arc<TessPlan>>>; 4]>,
        plan_mesh: Arc<[OnceLock<Option<Arc<Mesh>>>; 4]>,
        /// The body's opposite hand, which may be made after the unit is held
        /// ([`DisplayUnit::hand_units`]).
        hand: Arc<OnceLock<Box<OppositeHand>>>,
    },
    /// A body's edge polylines: their own unit, since a body that keeps another's meshes
    /// ([`ModelBody::keep_meshes_of`]) draws its edges again.
    Lines(Arc<OnceLock<kernel::EdgeLines>>),
    Placed(Arc<PlacedMesh>),
}

impl DisplayUnit {
    /// What tells this unit apart while it lives: the address of its reference mesh cell, which
    /// every holder of the unit shares, or of its edge polylines' cell.
    pub(super) fn id(&self) -> usize {
        match self {
            DisplayUnit::Own { mesh, .. } => Arc::as_ptr(mesh) as usize,
            DisplayUnit::Lines(lines) => Arc::as_ptr(lines) as usize,
            DisplayUnit::Placed(placed) => Arc::as_ptr(&placed.mesh) as usize,
        }
    }

    /// The bytes its filled cells hold.
    pub(super) fn filled_bytes(&self) -> usize {
        match self {
            DisplayUnit::Own { mesh, plan, plan_mesh, .. } => filled_bytes(mesh, plan, plan_mesh),
            DisplayUnit::Lines(lines) => lines.get().map_or(0, kernel::EdgeLines::heap_bytes),
            DisplayUnit::Placed(placed) => filled_bytes(&placed.mesh, &placed.plans, &placed.plan_meshes),
        }
    }

    /// Calls `f` with the units of the opposite hands made so far for the body or definition
    /// whose cells these are ([`OppositeHand`]), each with the cell it lives in: they live as
    /// long as that cell does. A hand is made when a copy is first mirrored from the body, which
    /// may be after a holder took this unit, so a holder takes them when the unit is looked at
    /// again.
    pub(super) fn hand_units(&self, mut f: impl FnMut(DisplayUnit, &HandCell)) {
        let cell = match self {
            DisplayUnit::Own { hand, .. } => hand,
            DisplayUnit::Placed(placed) => &placed.opposite_hand,
            DisplayUnit::Lines(_) => return,
        };
        each_hand_unit(cell, &mut |unit| f(unit.held(), cell));
    }
}

/// The cell a body's opposite hand is made in, shared by the body's clones and by the placements
/// of a definition. Its address tells it apart while it lives ([`ModelBody::display_held_ids`]).
pub(super) type HandCell = Arc<OnceLock<Box<OppositeHand>>>;

/// Calls `f` with the units of the opposite hand in `cell` and of those made from it in turn: a
/// definition's own opposite hand is that of the copies mirrored from its copies.
fn each_hand_unit<'a>(cell: &'a OnceLock<Box<OppositeHand>>, f: &mut impl FnMut(UnitOf<'a>)) {
    let mut hand = cell.get();
    while let Some(h) = hand {
        f(UnitOf::Own(&h.definition));
        f(UnitOf::Lines(&h.definition.queries.edge_lines));
        hand = h.definition.opposite_hand.get();
    }
}

/// A [`DisplayUnit`] borrowed from the body that holds it.
enum UnitOf<'a> {
    Own(&'a ModelBody),
    Lines(&'a Arc<OnceLock<kernel::EdgeLines>>),
    Placed(&'a Arc<PlacedMesh>),
}

impl UnitOf<'_> {
    fn id(&self) -> usize {
        match self {
            UnitOf::Own(b) => b.mesh_cell_id(),
            UnitOf::Lines(lines) => Arc::as_ptr(lines) as usize,
            UnitOf::Placed(placed) => Arc::as_ptr(&placed.mesh) as usize,
        }
    }

    fn held(&self) -> DisplayUnit {
        match self {
            UnitOf::Own(b) => {
                DisplayUnit::Own { mesh: b.mesh.clone(), plan: b.plan.clone(), plan_mesh: b.plan_mesh.clone(), hand: b.opposite_hand.clone() }
            }
            UnitOf::Lines(lines) => DisplayUnit::Lines(Arc::clone(lines)),
            UnitOf::Placed(placed) => DisplayUnit::Placed(Arc::clone(placed)),
        }
    }
}

/// The bytes the filled cells of one unit hold: a plan mesh that is the reference mesh itself
/// (Normal quality's) holds none of its own.
fn filled_bytes(mesh: &MeshCell, plans: &[OnceLock<Option<Arc<TessPlan>>>; 4], plan_meshes: &[OnceLock<Option<Arc<Mesh>>>; 4]) -> usize {
    let reference = mesh.get();
    let mut bytes = reference.map_or(0, |m| m.heap_bytes());
    for cell in plans {
        if let Some(Some(plan)) = cell.get() {
            bytes = bytes.saturating_add(plan.heap_bytes());
        }
    }
    for cell in plan_meshes {
        if let Some(Some(m)) = cell.get()
            && !reference.is_some_and(|r| Arc::ptr_eq(r, m))
        {
            bytes = bytes.saturating_add(m.heap_bytes());
        }
    }
    bytes
}

impl ModelBody {
    /// Calls `f` with each of this body's display units: its own cells and edge polylines, its
    /// definition's cells when it is a placed or mirrored copy, and those of the definitions its
    /// opposite hands keep for its mirrored copies ([`OppositeHand`]), which stay alive with it
    /// once those copies are gone. A cell not filled yet is only looked at, never filled.
    fn each_display_unit<'a>(&'a self, f: &mut impl FnMut(UnitOf<'a>)) {
        f(UnitOf::Own(self));
        f(UnitOf::Lines(&self.queries.edge_lines));
        for p in [&self.mesh_placement, &self.mirrored_mesh].into_iter().flatten() {
            f(UnitOf::Placed(p));
        }
        for cell in self.hand_cells() {
            each_hand_unit(cell, f);
        }
    }

    /// The cells this body's opposite hands are made in: its own, and its definition's when it is
    /// a placed or mirrored copy.
    fn hand_cells(&self) -> impl Iterator<Item = &HandCell> {
        let placed = [&self.mesh_placement, &self.mirrored_mesh].into_iter().flatten();
        std::iter::once(&self.opposite_hand).chain(placed.map(|p| &p.opposite_hand))
    }

    /// This body's display units ([`DisplayUnit`], [`ModelBody::each_display_unit`]).
    pub(super) fn display_units(&self, out: &mut Vec<DisplayUnit>) {
        self.each_display_unit(&mut |unit| out.push(unit.held()));
    }

    /// The [`DisplayUnit::id`] of each of this body's display units, without holding them.
    pub(super) fn display_unit_ids(&self, mut out: impl FnMut(usize)) {
        self.each_display_unit(&mut |unit| out(unit.id()));
    }

    /// What a state holding this body holds for display: its units ([`ModelBody::display_unit_ids`])
    /// and the address of each cell its opposite hands are made in ([`HandCell`]), made or not.
    /// A hand made after the state was counted is held through its cell.
    pub(super) fn display_held_ids(&self, mut out: impl FnMut(usize)) {
        self.display_unit_ids(&mut out);
        for cell in self.hand_cells() {
            out(Arc::as_ptr(cell) as usize);
        }
    }
}

/// The display plan of a definition `body` at quality `q`, made once in `cell`.
pub(super) fn definition_plan(
    body: &Body,
    cell: &OnceLock<Option<Arc<TessPlan>>>,
    q: crate::display_quality::DisplayQuality,
    name: &str,
) -> Option<Arc<TessPlan>> {
    // Shared: an imported part keeps the plan its import's check made at Normal quality
    // ([`solidcraft_kernel::Body::keeping_plans`]), which this takes rather than planning again.
    cell.get_or_init(|| match body.mesh_plan_shared(&solidcraft_kernel::MeshTolerance { chord: q.chord(body.size()), angle: Some(q.angle()) }) {
        Ok(plan) => Some(plan),
        Err(e) => {
            log::debug!("{name}: no display plan ({e})");
            None
        }
    })
    .clone()
}

/// The reference mesh of a definition `body`, made once in `mesh`. Where its display plan is made
/// already (in `plans`) at this very tolerance, as Normal quality's is, the mesh is that plan's,
/// to the bit the one planning the body again gives.
pub(super) fn reference_mesh(
    body: &Body,
    mesh: &MeshCell,
    plans: &[OnceLock<Option<Arc<TessPlan>>>; 4],
    read: MeshRead,
    tolerance: impl FnOnce() -> f64,
) -> kernel::Result<Arc<Mesh>> {
    mesh.make(read, || {
        let t = solidcraft_kernel::MeshTolerance { chord: tolerance(), angle: Some(kernel::DISPLAY_ANGLE) };
        let q = crate::display_quality::DisplayQuality::Normal;
        let planned_at = || solidcraft_kernel::MeshTolerance { chord: q.chord(body.size()), angle: Some(q.angle()) };
        let plan = plans.get(q.index()).and_then(OnceLock::get).and_then(Option::as_ref).filter(|_| planned_at().key() == t.key());
        let mut mesh = match plan {
            Some(plan) => {
                #[cfg(test)]
                super::cost_tests::count_planned_mesh();
                body.mesh_with_plan(&t, plan)
            }
            None => body.mesh(&t),
        }?;
        if let Some((positions, triangles)) = body.triangle_mesh() {
            mesh.edges = mesh_outlines(positions, triangles, body.fan_diagonals().unwrap_or_default());
            mesh.display_only_edges = true;
        }
        Ok(mesh)
    })
}

/// Display lines for an imported triangle mesh: open boundaries, non-manifold sides and
/// creases of at least 30 degrees. The shared vertex indices come from the existing mesh body;
/// the geometry, winding and triangle topology are left to the importer. Sides the reader
/// marked as fan diagonals are left out whatever their fold when they are an interior side of
/// exactly two valid triangles, as a polygon fan split's own diagonal is: a degenerate
/// neighbour or a second face using the side turns it into a boundary or a non-manifold side,
/// which is drawn (#26924).
fn mesh_outlines(positions: &[Vec3], triangles: &[[u32; 3]], fan_diagonals: &[[u32; 2]]) -> Vec<Vec<Vec3>> {
    let normal = |index: usize| {
        let t = triangles.get(index)?;
        let (a, b, c) = (positions.get(t[0] as usize)?, positions.get(t[1] as usize)?, positions.get(t[2] as usize)?);
        (*b - *a).cross(*c - *a).normalized()
    };
    // One compact record per side, sorted for deterministic output, instead of a map of
    // separately allocated adjacency lists. Mesh imports already cap the triangle count.
    let mut sides = Vec::with_capacity(triangles.len().saturating_mul(3));
    for (i, t) in triangles.iter().enumerate() {
        let Ok(triangle) = u32::try_from(i) else { continue };
        if normal(i).is_some() {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                sides.push((a.min(b), a.max(b), triangle));
            }
        }
    }
    sides.sort_unstable();
    let marked: std::collections::HashSet<(u32, u32)> = fan_diagonals.iter().map(|&[a, b]| (a.min(b), a.max(b))).filter(|&(a, b)| a != b).collect();
    let cos = 30f64.to_radians().det_cos();
    let mut edges = Vec::new();
    for side in sides.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
        let Some(&(a, b, _)) = side.first() else { continue };
        if marked.contains(&(a, b)) && side.len() == 2 {
            continue;
        }
        let visible = match side {
            [(_, _, i), (_, _, j)] => normal(*i as usize).zip(normal(*j as usize)).is_some_and(|(n, m)| n.dot(m) <= cos),
            _ => true,
        };
        if visible && positions.get(a as usize).is_some() && positions.get(b as usize).is_some() {
            edges.push((a, b));
        }
    }
    straight_runs(positions, &edges)
}

/// The outline sides `sides` (vertex index pairs) as polylines: sides that run on straight
/// through a vertex no other outline side meets are one line. A mesh whose straight edges are
/// in pieces (a box exported at a grid's spacing) then has one outline per edge, as its CAD
/// model did, and a click on it measures the whole edge.
fn straight_runs(positions: &[Vec3], sides: &[(u32, u32)]) -> Vec<Vec<Vec3>> {
    let mut at: std::collections::BTreeMap<u32, Vec<usize>> = std::collections::BTreeMap::new();
    for (i, &(a, b)) in sides.iter().enumerate() {
        at.entry(a).or_default().push(i);
        at.entry(b).or_default().push(i);
    }
    let point = |v: u32| positions.get(v as usize).copied().unwrap_or(Vec3::ZERO);
    let other = |i: usize, v: u32| sides.get(i).map_or(v, |&(a, b)| if a == v { b } else { a });
    // The side that continues `i` straight on through `v`, when `v` joins exactly two.
    let next = |i: usize, v: u32| -> Option<usize> {
        let [p, q] = at.get(&v)?.as_slice() else { return None };
        let j = if *p == i { *q } else { *p };
        let (into, out) = ((point(v) - point(other(i, v))).normalized()?, (point(other(j, v)) - point(v)).normalized()?);
        (into.dot(out) > 1.0 - 1e-9).then_some(j)
    };
    let mut used = vec![false; sides.len()];
    // Marks side `i` used; false when it already was.
    let mut take = |i: usize| used.get_mut(i).is_some_and(|u| !std::mem::replace(u, true));
    let mut runs = Vec::new();
    for (i, &(a, b)) in sides.iter().enumerate() {
        if !take(i) {
            continue;
        }
        let mut run = std::collections::VecDeque::from([a, b]);
        for (mut side, mut end, front) in [(i, b, false), (i, a, true)] {
            while let Some(j) = next(side, end).filter(|j| take(*j)) {
                end = other(j, end);
                side = j;
                if front {
                    run.push_front(end);
                } else {
                    run.push_back(end);
                }
            }
        }
        runs.push(run.into_iter().map(point).collect());
    }
    runs
}

/// A placement's measure from the measure of the body it places (#27247). A proper rigid
/// motion keeps the volume, the area and the topology counts, and moves the centre of mass; the
/// box is the placement's own exact box. So a part placed 1,936 times is integrated once, not
/// once per placement, and a placement measures the same whether its definition was evaluated
/// or opened from a saved model: the definition's measure is.
#[derive(Debug)]
pub(super) struct PlacedMeasure {
    /// The definition's body and its own measure cell (shared with the definition).
    source: Body,
    measured: Arc<OnceLock<Box<(Body, kernel::BodyMeasure)>>>,
    /// The placed body this was made for, to tell a holder whose body was replaced.
    placed: Body,
    transform: crate::Mat,
}

impl PlacedMeasure {
    /// Share the original definition, never a chain of previously placed measures: when
    /// `source` already measures from a still-valid origin (and carries no saved measure bits
    /// of its own), compose onto that origin so a pattern-of-pattern or a component placement
    /// of a pattern copy still shares the origin's single integration (#27247, #29828).
    /// Returns `None` (the placement measures itself) for a motion that is not proper rigid, a
    /// mesh body (an open mesh's centre is its box's, and its box keeps positions no triangle uses,
    /// which its measure leaves out), or a composed motion that is not proper rigid. If
    /// `source`'s own link is stale, `source` is shared directly as an unlinked definition.
    pub(super) fn new(source: &ModelBody, placed: &Body, transform: &crate::Mat) -> Option<Self> {
        if !proper_rigid(transform) || source.body.is_mesh() {
            return None;
        }
        if source.body.cached_measure_bits().0.is_none()
            && let Some(link) = source.measure_placement.as_deref().filter(|link| link.placed.same(&source.body))
        {
            let composed = crate::mat_mul(transform, &link.transform);
            return proper_rigid(&composed).then(|| Self {
                source: link.source.clone(),
                measured: link.measured.clone(),
                placed: placed.clone(),
                transform: composed,
            });
        }
        Some(Self { source: source.body.clone(), measured: source.measured.clone(), placed: placed.clone(), transform: *transform })
    }

    /// The definition's body `body` places, or `None` when `body` is not the body this placement was
    /// made for.
    pub(super) fn definition(&self, body: &Body) -> Option<&Body> {
        self.placed.same(body).then_some(&self.source)
    }

    /// The measure of `body` (the placement) from its definition's, or `None` when `body` is not
    /// the body this placement was made for.
    pub(super) fn measure(&self, body: &Body) -> Option<kernel::Result<kernel::BodyMeasure>> {
        if !self.placed.same(body) {
            return None;
        }
        let definition = match self.measured.get().map(Box::as_ref) {
            Some((measured, m)) if measured.same(&self.source) => m.clone(),
            _ => {
                #[cfg(test)]
                super::cost_tests::count(|c| c.measures += 1);
                // Measured for its placements only: a kernel form the definition did not hold
                // before is let go again (the measure stays on its record), so placing a body
                // keeps no form of the definition that measuring the placement itself would not
                // have kept. The definition's body can be shared with another session opened from
                // the same records, which must not find a form there (#27248).
                let before = self.source.kernel_forms_snapshot();
                let measured = kernel::measure(&self.source);
                self.source.release_kernel_forms_since(before);
                match measured {
                    Ok(m) => {
                        let _ = self.measured.set(Box::new((self.source.clone(), m.clone())));
                        m
                    }
                    Err(e) => return Some(Err(e)),
                }
            }
        };
        let bbox = match body.exact_bounds() {
            Ok(b) => b,
            Err(e) => return Some(Err(e)),
        };
        Some(Ok(kernel::BodyMeasure { centroid: crate::apply_point(&self.transform, definition.centroid), bbox, ..definition }))
    }
}

/// Only proper rotations and translations preserve triangle winding, normal lengths and the
/// reference chord tolerance. Scale, shear, reflection and malformed matrices use the mesher.
fn proper_rigid(m: &crate::Mat) -> bool {
    if m.iter().flatten().any(|v| !v.is_finite()) || m[0][3] != 0. || m[1][3] != 0. || m[2][3] != 0. || m[3][3] != 1. {
        return false;
    }
    let [x, y, z] = [Vec3::new(m[0][0], m[0][1], m[0][2]), Vec3::new(m[1][0], m[1][1], m[1][2]), Vec3::new(m[2][0], m[2][1], m[2][2])];
    [x, y, z].iter().all(|v| (v.dot(*v) - 1.).abs() < 1e-9)
        && x.dot(y).abs() < 1e-9
        && x.dot(z).abs() < 1e-9
        && y.dot(z).abs() < 1e-9
        && (x.cross(y).dot(z) - 1.).abs() < 1e-9
}
#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    use cad_values::{Plane, Vec2};

    use super::*;

    #[test]
    fn fan_diagonals_stay_out_of_the_drawn_edges() {
        // One warped quad, fan split [0,1,2] [0,2,3]: the fold across the diagonal 0-2 is
        // about 55 degrees, so the crease rule alone would draw the diagonal (#26924).
        let q = [Vec3::ZERO, Vec3::X, Vec3::new(1., 1., 1.), Vec3::new(0., 1., 0.)];
        let triangles = [[0, 1, 2], [0, 2, 3]];
        let unmarked = mesh_outlines(&q, &triangles, &[]);
        assert_eq!(unmarked.len(), 5, "the fold draws the diagonal without a mark");
        let marked = mesh_outlines(&q, &triangles, &[[0, 2], [2, 0]]);
        assert_eq!(marked.len(), 4, "the marked diagonal is not drawn, whatever its fold");
        let diagonal = [Vec3::ZERO, Vec3::new(1., 1., 1.)];
        assert!(!marked.iter().any(|e| e == &diagonal || e == &[diagonal[1], diagonal[0]]), "{marked:?}");
        // A planar quad's diagonal was already hidden by the crease rule; the mark changes
        // nothing there, and the boundary stays.
        let p = [Vec3::ZERO, Vec3::X, Vec3::new(1., 1., 0.), Vec3::new(0., 1., 0.)];
        assert_eq!(mesh_outlines(&p, &triangles, &[[0, 2]]).len(), 4);
        // A pair that collapsed onto one vertex marks no side and hides nothing.
        assert_eq!(mesh_outlines(&q, &triangles, &[[1, 1]]).len(), 5);
    }

    #[test]
    fn fan_diagonal_marks_keep_the_boundaries_and_non_manifold_sides_they_leave() {
        // A fan-split face whose first triangle collapsed onto the split's own line: the
        // degenerate triangle carries no normal, so the mark's side has one valid incident
        // triangle and is the surface boundary it used to be. Hiding it would erase the
        // outline the reader's face leaves (#26924).
        let p = [Vec3::ZERO, Vec3::X, Vec3::X * 2., Vec3::new(0., 1., 0.)];
        let triangles = [[0, 1, 2], [0, 2, 3]];
        let edges = mesh_outlines(&p, &triangles, &[[0, 2]]);
        assert_eq!(edges.len(), 3, "{edges:?}");
        assert!(edges.iter().any(|e| e == &[Vec3::ZERO, Vec3::X * 2.] || e == &[Vec3::X * 2., Vec3::ZERO]), "{edges:?}");
        // A second face using the marked pair as its own side makes it non-manifold: the
        // three triangles leave seven distinct sides and every one is drawn, as before the
        // mark existed.
        let p = [Vec3::ZERO, Vec3::new(0.5, 1., 0.5), Vec3::X, Vec3::new(0.5, -1., 0.5), Vec3::new(0.5, 0., -1.)];
        let triangles = [[0, 1, 2], [0, 2, 3], [0, 2, 4]];
        let edges = mesh_outlines(&p, &triangles, &[[0, 2]]);
        assert_eq!(edges.len(), 7, "{edges:?}");
        assert!(edges.iter().any(|e| e == &[Vec3::ZERO, Vec3::X] || e == &[Vec3::X, Vec3::ZERO]), "{edges:?}");
    }

    #[test]
    fn mesh_outlines_keep_boundaries_and_creases_without_smooth_facet_lines() {
        // Flat (0 degrees), the sides from Y through the origin to -Y run straight on: one line.
        for (degrees, expected) in [(0.0f64, 3), (15.0, 4), (30.0, 5), (45.0, 5), (90.0, 5)] {
            let angle = degrees.to_radians();
            let p = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(0., -angle.det_cos(), angle.det_sin())];
            let triangles = [[0, 1, 2], [1, 0, 3]];
            let edges = mesh_outlines(&p, &triangles, &[]);
            assert_eq!(edges.len(), expected, "hinge angle {degrees}");
            assert_eq!(edges.iter().any(|e| e == &[Vec3::ZERO, Vec3::X]), degrees >= 30.);
            assert_eq!(edges, mesh_outlines(&p, &triangles, &[]), "deterministic order");
        }
        // A third triangle makes the common side non-manifold: keep it once, even if coplanar.
        let p = [Vec3::ZERO, Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Y * 2.];
        let edges = mesh_outlines(&p, &[[0, 1, 2], [1, 0, 3], [0, 1, 4]], &[]);
        assert_eq!(edges.len(), 7);
        assert_eq!(edges.iter().filter(|e| **e == [Vec3::ZERO, Vec3::X]).count(), 1);
        // The rings of an open faceted cylinder stay visible, but its smooth wall has no
        // diagonals or longitudinal facet lines.
        let n = 36u32;
        let mut p = Vec::new();
        for z in [0., 10.] {
            p.extend((0..n).map(|i| {
                let a = f64::from(i) * std::f64::consts::TAU / f64::from(n);
                Vec3::new(a.det_cos(), a.det_sin(), z)
            }));
        }
        let triangles: Vec<_> = (0..n)
            .flat_map(|i| {
                let j = (i + 1) % n;
                [[i, j, j + n], [i, j + n, i + n]]
            })
            .collect();
        let edges = mesh_outlines(&p, &triangles, &[]);
        assert_eq!(edges.len(), 2 * n as usize);
        assert!(edges.iter().all(|e| e[0].z == e[1].z));
        // A straight edge in pieces (a node at its middle, where the facets of the face meet)
        // is one outline; its corners stay corners.
        let p = [Vec3::ZERO, Vec3::X * 2., Vec3::new(2., 1., 0.), Vec3::Y, Vec3::X];
        let edges = mesh_outlines(&p, &[[0, 4, 3], [4, 1, 2], [4, 2, 3]], &[]);
        assert_eq!(edges.len(), 4, "{edges:?}");
        assert!(edges.iter().any(|e| e == &[Vec3::ZERO, Vec3::X, Vec3::X * 2.] || e == &[Vec3::X * 2., Vec3::X, Vec3::ZERO]), "{edges:?}");
        // Bad indices and zero-area facets do not invent outlines or panic.
        assert!(mesh_outlines(&[Vec3::ZERO, Vec3::X, Vec3::X * 2.], &[[0, 1, 99], [0, 1, 2]], &[]).is_empty());
    }

    /// A kernel holding a box in its own form: its box, counts and triangles given as made
    /// when it was set up, its record (a solidcore box's) only if asked.
    #[derive(Debug)]
    struct HeldBox {
        record: solidcraft_kernel::api::record::brep::Brep,
        mesh: kernel::api::HeldMesh,
        failing: std::sync::atomic::AtomicBool,
        calls: std::sync::atomic::AtomicUsize,
        bounds: [[f64; 3]; 2],
        counts: (usize, usize),
    }

    impl kernel::api::HeldBody for HeldBox {
        fn backend(&self) -> kernel::api::BackendId {
            kernel::api::BackendId("held box")
        }
        fn export(&self) -> Result<kernel::api::Exported, kernel::api::BackendError> {
            Ok(kernel::api::Exported { record: self.record.clone(), history: None })
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn bounds(&self) -> Option<[[f64; 3]; 2]> {
            Some(self.bounds)
        }
        fn counts(&self) -> Option<(usize, usize)> {
            Some(self.counts)
        }
        fn is_sheet(&self) -> Option<bool> {
            Some(false)
        }
        fn tessellate(&self, _chord: f64, _angle: Option<f64>) -> Option<Result<kernel::api::HeldMesh, kernel::api::BackendError>> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if self.failing.load(std::sync::atomic::Ordering::Relaxed) {
                return Some(Err(kernel::api::BackendError::Failed("missing boss boundary".into())));
            }
            Some(Ok(self.mesh.clone()))
        }
    }

    /// A body [`HeldBox`] holds: a solidcore box's triangles and record, taken once here.
    fn held_box(hi: Vec3) -> Body {
        let solid = kernel::box_solid(Vec3::ZERO, hi).unwrap();
        let m = solid.mesh(&kernel::MeshTolerance::chord(0.01)).unwrap();
        let p = |v: Vec3| [v.x, v.y, v.z];
        let mesh = kernel::api::HeldMesh {
            positions: m.positions.iter().copied().map(p).collect(),
            normals: m.normals.iter().copied().map(p).collect(),
            triangles: m.triangles.clone(),
            tri_face: m.tri_face.iter().map(|&f| u64::from(f)).collect(),
            edges: m.edges.iter().map(|e| e.iter().copied().map(p).collect()).collect(),
            edge_faces: m.edge_faces.iter().map(|fs| fs.iter().map(|&f| u64::from(f)).collect()).collect(),
            seams: m.seams.clone(),
            ..Default::default()
        };
        let counts = (solid.face_count(), solid.edge_count());
        Body::held(Arc::new(HeldBox {
            record: solid.try_record().unwrap().clone(),
            mesh,
            bounds: [[0.0; 3], p(hi)],
            counts,
            failing: false.into(),
            calls: 0.into(),
        }))
    }

    #[test]
    fn a_successfully_empty_reference_is_still_cached() {
        let cell = MeshCell::default();
        let empty = cell.make(MeshRead::Display, || Ok(Mesh::default())).unwrap();
        assert!(Arc::ptr_eq(&empty, cell.get().unwrap()));
        assert!(Arc::ptr_eq(&empty, &cell.make(MeshRead::Display, || panic!("already cached")).unwrap()));
    }

    #[test]
    fn display_reads_share_one_failure_until_an_explicit_retry() {
        use std::sync::atomic::Ordering::Relaxed;

        let part = ModelBody::new("Plate".into(), held_box(Vec3::new(2., 3., 4.)), 1);
        let backend = part.body.held_body().unwrap().as_any().downcast_ref::<HeldBox>().unwrap();
        backend.failing.store(true, Relaxed);
        let empty = part.mesh();
        let read = |body: &ModelBody| {
            assert!(Arc::ptr_eq(&empty, &body.mesh()));
            assert!(Arc::ptr_eq(&empty, &body.mesh_in_place().0));
            assert_eq!(body.mesh().triangle_count(), 0);
            assert_eq!(body.mesh_in_place().0.triangle_count(), 0);
            assert_eq!(body.mesh_bounds(), body.outline_bounds());
            assert!(!body.mesh_bounds_made());
        };
        for i in 1..=20 {
            read(&part);
            let mut copy = ModelBody::new("Copy".into(), part.body.clone(), 1);
            let transform = super::super::translation(Vec3::X * f64::from(i));
            copy.mesh_placement = Some(Arc::new(PlacedMesh::new(&part, &transform).unwrap()));
            read(&copy);
            assert_eq!(copy.mesh_in_place().1, transform);
        }
        assert_eq!(backend.calls.load(Relaxed), 1);
        assert!(part.try_mesh().is_err());
        read(&part);
        assert_eq!(backend.calls.load(Relaxed), 2);
        backend.failing.store(false, Relaxed);
        assert_eq!(part.try_mesh_in_place().unwrap().0.triangle_count(), 12);
        assert!(part.reference_error().is_none());
        assert_eq!(part.mesh().triangle_count(), 12);
        assert_eq!(backend.calls.load(Relaxed), 3);
    }

    #[test]
    fn failed_reference_mesh_never_becomes_a_cached_body_or_placement() {
        use crate::display_quality::DisplayQuality;
        use std::sync::atomic::Ordering;
        let hi = Vec3::new(2., 3., 4.);
        let original = ModelBody::new("Plate".into(), kernel::box_solid(Vec3::ZERO, hi).unwrap(), 1);
        let good = original.mesh();
        assert_eq!(good.triangle_count(), 12);
        for planned in [false, true] {
            let edited = ModelBody::new("Plate".into(), held_box(hi), 2);
            let backend = edited.body.held_body().unwrap().as_any().downcast_ref::<HeldBox>().unwrap();
            backend.failing.store(true, Ordering::Relaxed);
            assert_eq!(edited.body.exact_bounds().unwrap().max, hi);
            assert!((edited.measure().unwrap().volume - 24.).abs() < 1e-9);
            if planned {
                // Held bodies normally have no host plan. Supply the matching box plan to
                // exercise mesh_with_plan, which delegates to the holding backend.
                let q = DisplayQuality::Normal;
                edited.plan[q.index()].set(original.display_plan_at(q)).unwrap();
            }
            let mut copy = ModelBody::new("Copy".into(), edited.body.clone(), 2);
            copy.mesh_placement = Some(Arc::new(PlacedMesh::new(&edited, &crate::IDENTITY).unwrap()));
            let (_, calls) = super::super::cost_tests::planned_meshes(|| {
                let error = edited.try_mesh().unwrap_err();
                assert!(error.to_string().contains("missing boss boundary"));
                assert_eq!(edited.reference_error().as_ref(), Some(&error));
                assert!(edited.cached_mesh().is_none() && !edited.reference_ready());
                assert_eq!(copy.try_mesh_in_place().unwrap_err(), error);
                assert_eq!(copy.try_mesh().unwrap_err(), error);
                assert_eq!(copy.mesh_uncached().unwrap_err(), error);
                assert_eq!(copy.reference_error(), Some(error));
                let _ = copy.mesh_bounds();
                assert!(!copy.mesh_bounds_made());
                assert!(copy.cached_mesh().is_none() && !copy.reference_ready());
            });
            assert_eq!(calls > 0, planned);
            assert!(Arc::ptr_eq(&good, &original.mesh()));
            backend.failing.store(false, Ordering::Relaxed);
            assert_eq!(copy.try_mesh().unwrap().triangle_count(), 12);
            assert!(edited.reference_error().is_none() && copy.reference_ready());
            assert_eq!(copy.mesh_bounds().max, hi);
            assert!(Arc::ptr_eq(&edited.mesh(), &copy.mesh_in_place().0));
        }
    }

    /// A body another kernel holds is drawn and picked as a window draws and picks a body: its
    /// display mesh (no display plan, so drawn from that mesh), its box and tolerance, whether
    /// it is closed, and a face and an edge under the pointer. Its kernel answers each, so its
    /// record is never made.
    #[test]
    fn a_body_another_kernel_holds_is_drawn_and_picked_with_no_record() {
        let body = ModelBody::new("Held".into(), held_box(Vec3::new(10., 20., 30.)), 1);
        let q = crate::display_quality::current();
        assert!(body.gpu_plan_at(q).is_none() && body.plan_mesh_at(q).is_none(), "drawn from its mesh");
        let (mesh, place) = body.mesh_in_place();
        assert!(crate::is_identity(&place));
        assert_eq!(mesh.triangles.len(), 12);
        assert_eq!(body.mesh_bounds().max, Vec3::new(10., 20., 30.));
        assert!(body.display_tol() > 0.0);
        assert!(body.is_closed() && !body.is_surface(), "drawn as a closed solid");
        // The window's pick: the triangle under the pointer names its face, and the edge
        // segments near the ray name their edge.
        let index = solidcraft_geom::MeshIndex::new(&mesh);
        let (o, d) = (Vec3::new(5., 5., 100.), Vec3::new(0., 0., -1.));
        let (t, tri) = index.raycast(&mesh, o, d).unwrap();
        assert!((t - 70.).abs() < 1e-9);
        let face = mesh.tri_face[tri];
        let mut near = Vec::new();
        index.segments_near(Vec3::new(0., 0., 100.), d, 0.5, 0., |e, _| near.push(e));
        assert!(!near.is_empty() && near.iter().all(|e| mesh.edge_faces[*e].len() == 2));
        assert_eq!(body.body.held_record_reads(), Some((false, 0)), "{:?}", kernel::record_reads().sites);
        // Its face is the record's face of that number, when the record is made later.
        let plane = body.body.planar_face(face as usize).unwrap();
        assert_eq!(plane.x.cross(plane.y), Vec3::Z);
    }

    #[test]
    fn placed_mesh_is_lazy_and_composes_from_one_immutable_source() {
        let source = ModelBody::new("Part".into(), kernel::box_solid(Vec3::ZERO, Vec3::new(2., 3., 4.)).unwrap(), 1);
        let a = crate::rigid(Vec3::new(10., 20., 30.), Vec3::ZERO, Vec3::Z, 0.7);
        let b = crate::rigid(Vec3::new(3., -5., 2.), Vec3::ZERO, Vec3::X, 0.4);
        let mut first = ModelBody::new("First".into(), kernel::transform_matrix(&source.body, a).unwrap(), 1);
        first.mesh_placement = Some(Arc::new(PlacedMesh::new(&source, &a).unwrap()));
        let mut nested = ModelBody::new("Nested".into(), kernel::transform_matrix(&first.body, b).unwrap(), 1);
        nested.mesh_placement = Some(Arc::new(PlacedMesh::new(&first, &b).unwrap()));
        assert_eq!(first.display_tol(), source.display_tol());
        assert_eq!(nested.display_tol(), source.display_tol());
        assert!(source.cached_mesh().is_none());
        assert!(first.cached_mesh().is_none());
        let mesh = nested.mesh();
        assert!(source.cached_mesh().is_some(), "the canonical source is warmed on demand");
        assert!(first.cached_mesh().is_none(), "composition does not retain or evaluate intermediate poses");
        let local = source.mesh();
        let matrix = crate::mat_mul(&b, &a);
        for (p, q) in local.positions.iter().zip(&mesh.positions) {
            assert!(crate::apply_point(&matrix, *p).dist(*q) < 1e-8);
        }
        let (other, work) = kernel::profile::capture(|| first.mesh());
        assert_eq!(work.tessellate_ms, 0.);
        assert_eq!(other.tri_face, local.tri_face);
        assert!(Arc::ptr_eq(&mesh, &nested.mesh()));
    }

    /// A block 100 x 50 x 20 mm seen on a view's plane measures as worked by hand: its size along
    /// each principal pair of axes, and from an isometric corner (150/sqrt(2) wide, 190/sqrt(6)
    /// high; the box's extremes are its corners, so the mesh gives them exactly). A body meshed
    /// already is measured from its own mesh.
    #[test]
    fn a_bodys_bounds_on_a_plane_are_its_mesh_seen_on_it() {
        let block = ModelBody::new("Block".into(), kernel::box_solid(Vec3::ZERO, Vec3::new(100., 50., 20.)).unwrap(), 1);
        let plane = |x: Vec3, y: Vec3| Plane { origin: Vec3::ZERO, x, y };
        let iso_x = Vec3::new(1., 1., 0.) * (1. / 2f64.sqrt());
        let iso_y = Vec3::new(-1., 1., 2.) * (1. / 6f64.sqrt());
        let views = [
            (plane(Vec3::X, Vec3::Z), (100., 20.)),
            (plane(Vec3::X, Vec3::Y), (100., 50.)),
            (plane(Vec3::Y, Vec3::Z), (50., 20.)),
            (plane(iso_x, iso_y), (150. / 2f64.sqrt(), 190. / 6f64.sqrt())),
        ];
        for (basis, (w, h)) in views {
            let size = block.mesh_bounds_in(&basis).size();
            assert!((size.x - w).abs() < 1e-9 && (size.y - h).abs() < 1e-9, "{basis:?}: {size:?}");
        }
        assert!(block.cached_mesh().is_some(), "an unplaced body measures its own mesh");
        let moved = Plane { origin: Vec3::new(30., 0., 5.), ..plane(Vec3::X, Vec3::Z) };
        let b = block.mesh_bounds_in(&moved);
        assert!(b.min.dist(Vec2::new(-30., -5.)) < 1e-9 && b.max.dist(Vec2::new(70., 15.)) < 1e-9, "{b:?}");
    }

    /// A placement hands out its definition's own meshes and its move without making the moved
    /// copy: every placement of a part gives the same mesh, and that mesh moved is the
    /// placement's own.
    #[test]
    fn placements_share_their_definitions_meshes_in_place() {
        use crate::display_quality::DisplayQuality;
        let source = ModelBody::new("Part".into(), kernel::cylinder(Vec3::ZERO, Vec3::Z, 2., 8.).unwrap(), 1);
        let placed: Vec<ModelBody> =
            [crate::rigid(Vec3::new(10., 20., 30.), Vec3::ZERO, Vec3::Z, 0.7), crate::rigid(Vec3::new(-4., 5., 1.), Vec3::ZERO, Vec3::X, 1.1)]
                .iter()
                .map(|m| {
                    let mut p = ModelBody::new("Copy".into(), kernel::transform_matrix(&source.body, *m).unwrap(), 1);
                    p.mesh_placement = Some(Arc::new(PlacedMesh::new(&source, m).unwrap()));
                    p
                })
                .collect();
        let (own, identity) = source.mesh_in_place();
        assert_eq!(identity, crate::IDENTITY);
        let q = DisplayQuality::parse("normal").unwrap();
        for p in &placed {
            let (mesh, m) = p.mesh_in_place();
            assert!(Arc::ptr_eq(&mesh, &own), "the definition's mesh, not a copy");
            let _ = p.reference_bounds();
            let box_of = |b: &ModelBody| b.mesh_placement.as_ref().map(|m| m.queries.clone()).unwrap();
            assert!(Arc::ptr_eq(&box_of(p), &source.geometry_queries) && source.mesh_bounds_made(), "its box worked out once for all copies");
            assert!(!p.mesh_bounds_made());
            let bounds = p.mesh_bounds();
            assert!(p.mesh_bounds_made() && p.clone().mesh_bounds_made(), "worked out once, shared by its clones");
            let tilted = Plane { origin: Vec3::new(1., 2., 3.), x: Vec3::new(0.6, 0.8, 0.), y: Vec3::Z };
            let seen = p.mesh_bounds_in(&tilted);
            assert!(p.cached_mesh().is_none(), "no moved copy is made");
            let (plan_mesh, pm) = p.plan_mesh_in_place_at(q).unwrap();
            assert!(Arc::ptr_eq(&plan_mesh, &source.plan_mesh_at(q).unwrap()));
            assert_eq!(pm, m);
            let moved = p.mesh();
            assert!(p.cached_mesh().is_some());
            let cached = p.mesh_bounds_in(&tilted);
            assert!(cached.min.dist(seen.min) < 1e-9 && cached.max.dist(seen.max) < 1e-9, "a meshed placement measures its own mesh the same");
            let exact = moved.bounds();
            assert!(bounds.min.dist(exact.min) < 1e-9 && bounds.max.dist(exact.max) < 1e-9, "{bounds:?} vs {exact:?}");
            let on_plane = moved.positions.iter().fold(solidcraft_geom::Aabb2::EMPTY, |mut b, q| {
                b.add(tilted.to_local(*q));
                b
            });
            assert!(seen.min.dist(on_plane.min) < 1e-9 && seen.max.dist(on_plane.max) < 1e-9, "{seen:?} vs {on_plane:?}");
            for (a, b) in mesh.positions.iter().zip(&moved.positions) {
                assert!(crate::apply_point(&m, *a).dist(*b) < 1e-9);
            }
            assert!(!Arc::ptr_eq(&p.display_identity(), &source.display_identity()), "each placement is its own body");
            assert!(Arc::ptr_eq(&p.display_identity(), &p.clone().display_identity()), "clones are the same body");
        }
    }

    /// Placed parts share their definition's display plan (#3044): the definition is planned
    /// once, every placement moves that plan, and a moved plan evaluates to the definition's
    /// points moved, on every kind of surface (planes, revolved and spline surfaces).
    #[test]
    fn placed_parts_are_planned_once_and_draw_the_moved_plan() {
        use crate::display_quality::DisplayQuality;
        let q = DisplayQuality::parse("normal").unwrap();
        for body in [
            kernel::box_solid(Vec3::ZERO, Vec3::new(2., 3., 4.)).unwrap(),
            kernel::cylinder(Vec3::new(1., 0., 0.), Vec3::Z, 2., 8.).unwrap(),
            kernel::torus(Vec3::ZERO, 6., 1.5).unwrap(),
            kernel::sphere(Vec3::new(0., 1., 2.), 3.).unwrap(),
        ] {
            let source = ModelBody::new("Part".into(), body, 1);
            let a = crate::rigid(Vec3::new(10., 20., 30.), Vec3::ZERO, Vec3::Z, 0.7);
            let b = crate::rigid(Vec3::new(-4., 5., 1.), Vec3::new(1., 1., 0.), Vec3::X, 1.1);
            let placed: Vec<ModelBody> = [a, b]
                .iter()
                .map(|m| {
                    let mut p = ModelBody::new("Copy".into(), kernel::transform_matrix(&source.body, *m).unwrap(), 1);
                    p.mesh_placement = Some(Arc::new(PlacedMesh::new(&source, m).unwrap()));
                    p
                })
                .collect();
            assert!(source.plan.get(q.index()).unwrap().get().is_none());
            let plans: Vec<_> = placed.iter().map(|p| p.display_plan_at(q).unwrap()).collect();
            assert!(source.plan.get(q.index()).unwrap().get().is_some(), "placing plans the definition, in its own cell");
            let own = source.display_plan_at(q).unwrap();
            let local = kernel::evaluate::plan_mesh(&own).unwrap();
            for (m, plan) in [a, b].iter().zip(&plans) {
                assert!(!Arc::ptr_eq(plan, &own));
                let moved = kernel::evaluate::plan_mesh(plan).unwrap();
                assert_eq!(moved.triangles, local.triangles);
                for (p, q) in local.positions.iter().zip(&moved.positions) {
                    assert!(crate::apply_point(m, *p).dist(*q) < 1e-9, "{p:?} -> {q:?}");
                }
                for (n, k) in local.normals.iter().zip(&moved.normals) {
                    assert!(crate::apply_vector(m, *n).dist(*k) < 1e-9);
                }
            }
            for (m, p) in [a, b].iter().zip(&placed) {
                let mesh = p.plan_mesh_at(q).unwrap();
                let base = source.plan_mesh_at(q).unwrap();
                assert_eq!(mesh.triangles, base.triangles);
                for (x, y) in base.positions.iter().zip(&mesh.positions) {
                    assert!(crate::apply_point(m, *x).dist(*y) < 1e-9);
                }
            }
        }
    }

    /// #3745: a highlight never waits for a body's plan mesh: the first ask starts it on a
    /// worker and answers `None`, and once made it is the plan mesh, in the body's own cell.
    #[test]
    fn plan_mesh_soon_makes_it_on_a_worker() {
        let body = ModelBody::new("Pin".into(), kernel::cylinder(Vec3::ZERO, Vec3::Z, 2., 8.).unwrap(), 1);
        assert!(body.plan_mesh_soon(crate::display_quality::current()).is_none(), "not made in the asking frame");
        let began = std::time::Instant::now();
        let soon = loop {
            if let Some(mesh) = body.plan_mesh_soon(crate::display_quality::current()) {
                break mesh;
            }
            assert!(began.elapsed() < std::time::Duration::from_secs(30), "the worker made it");
            std::thread::sleep(std::time::Duration::from_millis(2));
        };
        assert!(Arc::ptr_eq(&soon, &body.plan_mesh().unwrap()), "the same mesh, in the body's cell");
    }

    #[test]
    fn world_instances_warm_one_definition_and_an_edit_replaces_it() {
        let mut doc = crate::Document::new("instances");
        let component = doc.add_component(Some("Part"), 0).unwrap();
        doc.body_components.insert("Pin".into(), component);
        let first = doc.occurrences[0].id;
        doc.occurrences[0].transform = crate::rigid(Vec3::new(10., 0., 0.), Vec3::ZERO, Vec3::Y, 0.3);
        doc.add_occurrence(component, 0, crate::rigid(Vec3::new(0., 20., 0.), Vec3::ZERO, Vec3::X, 0.6)).unwrap();
        let mut state = crate::ModelState::default();
        state.bodies.push(ModelBody::new("Pin".into(), kernel::cylinder(Vec3::ZERO, Vec3::Z, 2., 8.).unwrap(), 1));
        let mut cache = super::super::PlacedBodies::default();
        let before = super::super::world_state_reusing(&doc, &state, &mut cache).unwrap();
        assert!(state.bodies[0].cached_mesh().is_none(), "placing bodies must remain lazy");
        let old = before.bodies[0].mesh();
        assert!(state.bodies[0].cached_mesh().is_some());
        let (_, work) = kernel::profile::capture(|| before.bodies[1].mesh());
        assert_eq!(work.tessellate_ms, 0., "the second instance shares the first one's triangulation");
        doc.occurrences.iter_mut().find(|o| o.id == first).unwrap().transform = crate::rigid(Vec3::new(30., 0., 0.), Vec3::ZERO, Vec3::Y, 0.9);
        let moved = super::super::world_state_reusing(&doc, &state, &mut cache).unwrap();
        let (_, work) = kernel::profile::capture(|| moved.bodies[0].mesh());
        assert_eq!(work.tessellate_ms, 0., "a new pose shares the same definition");
        state.bodies[0] = ModelBody::new("Pin".into(), kernel::cylinder(Vec3::ZERO, Vec3::Z, 4., 8.).unwrap(), 1);
        let edited = super::super::world_state_reusing(&doc, &state, &mut cache).unwrap();
        assert!(state.bodies[0].cached_mesh().is_none());
        let new = edited.bodies[0].mesh();
        assert!(state.bodies[0].cached_mesh().is_some(), "changed geometry warms its new definition cache");
        assert_ne!(new.bounds(), moved.bodies[0].mesh().bounds());
        assert!(Arc::ptr_eq(&old, &before.bodies[0].mesh()), "editing does not mutate older snapshots");
    }

    #[test]
    fn repeated_placements_share_the_definition_but_not_their_name_cells() {
        let mut doc = crate::Document::new("shared name source");
        let component = doc.add_component(Some("Part"), 0).unwrap();
        doc.body_components.insert("Pin".into(), component);
        doc.occurrences[0].transform = crate::rigid(Vec3::X, Vec3::ZERO, Vec3::Z, 0.);
        doc.add_occurrence(component, 0, crate::rigid(Vec3::Y, Vec3::ZERO, Vec3::Z, 0.)).unwrap();
        let mut state = crate::ModelState::default();
        let mut part = ModelBody::new("Pin".into(), kernel::box_solid(Vec3::ZERO, Vec3::new(2., 3., 4.)).unwrap(), 1);
        let names = |prefix: &str| crate::naming::NameCell::known(Arc::new((0..6).map(|i| format!("{prefix}-{i}")).collect()));
        part.names = names("before");
        state.bodies.push(part);
        let mut cache = super::super::PlacedBodies::default();
        let before = super::super::world_state_reusing(&doc, &state, &mut cache).unwrap();
        assert_eq!(before.bodies.len(), 2);
        let (a, b) = (&before.bodies[0], &before.bodies[1]);
        let source = a.names.copy_source().unwrap();
        let old_source = Arc::downgrade(source);
        assert!(Arc::ptr_eq(source, b.names.copy_source().unwrap()));
        assert!(!a.names.names_cell().ptr_eq(&b.names.names_cell()));
        let mesh = a.mesh();

        let mut detached = a.clone();
        detached.names = names("detached");
        detached.name = "Detached".into();
        assert_eq!(crate::naming::face_names(&detached)[0], "detached-0");
        assert_eq!(crate::naming::face_names(&state.bodies[0])[0], "before-0");
        assert_eq!(crate::naming::face_names(b)[0], "before-0");

        // A metadata edit keeps the geometry but gives both copies a new naming source.
        state.bodies[0].names = names("after");
        state.bodies[0].feature = 8;
        state.bodies[0].name = "Bolt".into();
        doc.body_components.insert("Bolt".into(), component);
        let after = super::super::world_state_reusing(&doc, &state, &mut cache).unwrap();
        assert!(Arc::ptr_eq(&after.bodies[0].mesh(), &mesh));
        for placed in &after.bodies {
            assert_eq!(placed.feature, 8);
            assert_eq!(placed.source_name.as_deref(), Some("Bolt"));
            assert_eq!(crate::naming::face_names(placed)[0], "after-0");
            assert!(!Arc::ptr_eq(source, placed.names.copy_source().unwrap()));
        }
        assert_eq!(crate::naming::face_names(a)[0], "before-0");
        assert_eq!(crate::naming::face_names(b)[0], "before-0");
        assert_eq!(a.feature, 1);
        assert_eq!(a.name, "Pin");
        drop(before);
        assert!(old_source.upgrade().is_none(), "the new generation does not retain the old naming source");
    }

    #[test]
    fn only_short_batches_of_loaded_small_meshes_share_workers() {
        let source = ModelBody::new("Block".into(), kernel::box_solid(Vec3::ZERO, Vec3::new(1., 2., 3.)).unwrap(), 1);
        let copy = PlacedMesh::new(&source, &crate::IDENTITY).unwrap();
        let workers = |count| move_workers(std::iter::repeat_n(copy.cached_reference(), count));
        assert_eq!(workers(24), 16);
        assert!(source.cached_mesh().is_none());
        let mesh = source.mesh();
        assert_eq!(workers(0), 1);
        assert_eq!(workers(1), 1);
        assert_eq!(workers(24), 2);
        assert_eq!(workers(128), 8);
        assert_eq!(workers(129), 16);
        assert_eq!(move_workers([copy.cached_reference(), None].into_iter()), 16);
        let mut heavy = (*mesh).clone();
        heavy.edges.push(vec![Vec3::X; 129]);
        assert_eq!(move_workers([copy.cached_reference(), Some(&heavy)].into_iter()), 16);
        heavy.edges.pop();
        heavy.triangles.resize(8193, mesh.triangles[0]);
        assert_eq!(move_workers([Some(&heavy)].into_iter()), 16);
    }

    #[test]
    fn placement_queries_share_only_the_geometry_results() {
        let mut doc = crate::Document::new("placement query lifetimes");
        let component = doc.add_component(Some("Part"), 0).unwrap();
        doc.body_components.insert("Pin".into(), component);
        doc.occurrences[0].transform = crate::rigid(Vec3::X, Vec3::ZERO, Vec3::Z, 0.);
        let mut state = crate::ModelState::default();
        let shape = kernel::box_solid(Vec3::ZERO, Vec3::new(2., 3., 4.)).unwrap();
        state.bodies.push(ModelBody::new("Pin".into(), shape, 1));
        let mut cache = crate::PlacedBodies::default();
        let first = crate::world_state_reusing(&doc, &state, &mut cache).unwrap();
        let a = &first.bodies[0];
        let snapshot = a.clone();
        assert!(!a.has_cached_volume() && !a.has_cached_measure());
        assert!((a.volume().unwrap() - 24.).abs() < 1e-8);
        assert!(snapshot.has_cached_volume());
        let bounds = a.mesh_bounds();
        let joint = a.joint_faces().unwrap();
        let curves = a.cam_curves(|| Ok(vec![vec![Vec3::X]])).unwrap();
        assert!(Arc::ptr_eq(&curves, &snapshot.cam_curves(|| Ok(Vec::new())).unwrap()));
        let next = crate::world_state_reusing(&doc, &state, &mut cache).unwrap();
        let b = &next.bodies[0];
        assert!(!b.has_cached_volume());
        assert!(b.mesh_bounds_made());
        assert_eq!(b.mesh_bounds(), bounds);
        assert!(Arc::ptr_eq(&joint, &b.joint_faces().unwrap()));
        let independent = b.cam_curves(|| Ok(vec![vec![Vec3::Y]])).unwrap();
        assert_eq!(independent[0][0], Vec3::Y);
        assert_eq!(curves[0][0], Vec3::X);
        let first_measure = a.measure().unwrap();
        assert!(b.has_cached_measure());
        assert_eq!(first_measure.centroid, b.measure().unwrap().centroid);
        assert_eq!(first_measure.volume.to_bits(), b.measure().unwrap().volume.to_bits());

        let old_outline = a.outline_bounds();
        let old_exact = a.exact_box();
        let mut changed = a.clone();
        changed.body = kernel::box_solid(Vec3::ZERO, Vec3::new(5., 6., 7.)).unwrap();
        assert!(!changed.has_cached_measure() && !changed.has_cached_volume());
        assert!((changed.volume().unwrap() - 210.).abs() < 1e-8);
        assert!((changed.measure().unwrap().volume - 210.).abs() < 1e-8);
        assert!(!Arc::ptr_eq(&joint, &changed.joint_faces().unwrap()));
        assert_ne!(changed.outline_bounds(), old_outline);
        assert_ne!(changed.exact_box(), old_exact);
        assert_eq!(a.outline_bounds(), old_outline);
        assert_eq!(a.exact_box(), old_exact);
        assert!((a.volume().unwrap() - 24.).abs() < 1e-8);
    }

    #[test]
    fn cached_indices_follow_the_shape_on_direct_replacement() {
        let mut original = ModelBody::new("Block".into(), kernel::box_solid(Vec3::ZERO, Vec3::new(1., 2., 3.)).unwrap(), 1);
        original.names = crate::naming::NameCell::known(Arc::new((0..6).map(|i| format!("face-{i}")).collect()));
        let mut changed = original.clone();
        assert!(original.names.cached_edge_names(&original.body).is_none());
        let edges = crate::naming::edge_name_index(&original);
        let vertices = crate::naming::vertex_name_index(&original);
        assert!(Arc::ptr_eq(&edges, &crate::naming::edge_name_index(&changed)));
        assert!(Arc::ptr_eq(&vertices, &crate::naming::vertex_name_index(&changed)));
        changed.body = kernel::box_solid(Vec3::ZERO, Vec3::new(4., 5., 6.)).unwrap();
        assert!(changed.names.cached_edge_names(&changed.body).is_none());
        assert!(!Arc::ptr_eq(&edges, &crate::naming::edge_name_index(&changed)));
        assert!(!Arc::ptr_eq(&vertices, &crate::naming::vertex_name_index(&changed)));
        assert!(Arc::ptr_eq(&edges, &crate::naming::edge_name_index(&original)));
        assert!(Arc::ptr_eq(&vertices, &crate::naming::vertex_name_index(&original)));
        let old = Arc::downgrade(&edges);
        drop(edges);
        drop(original);
        assert!(old.upgrade().is_some());
        drop(changed);
        assert!(old.upgrade().is_none());
    }

    #[test]
    fn cancelled_warmup_preserves_exact_prior_copies_until_the_first_read() {
        let source = ModelBody::new("Pin".into(), kernel::box_solid(Vec3::ZERO, Vec3::new(2., 3., 4.)).unwrap(), 1);
        let prior = Arc::new(OldReference::new(source.mesh()));
        let mut state = crate::ModelState::default();
        let mut meshes = Vec::new();
        for delta in [Vec3::X, Vec3::Y] {
            let matrix = crate::rigid(delta, Vec3::ZERO, Vec3::Z, 0.);
            let mut copy = PlacedMesh::new(&source, &matrix).unwrap();
            let old = copy.mesh().unwrap();
            copy.consider_reference(prior.clone(), old.clone());
            assert!(copy.has_ready_copy());
            let mut body = ModelBody::new("placed".into(), kernel::place_matrix(&source.body, matrix).unwrap(), 1);
            body.mesh_placement = Some(Arc::new(copy));
            state.bodies.push(body);
            meshes.push(old);
        }
        state.warm_meshes(|| false);
        assert!(state.bodies.iter().all(|b| b.mesh.get().is_none() && b.mesh_placement.as_ref().unwrap().has_ready_copy()));
        state.warm_meshes(|| true);
        for (placed, old) in state.bodies.iter().zip(meshes) {
            assert!(Arc::ptr_eq(&placed.mesh(), &old));
            assert!(!placed.mesh_placement.as_ref().unwrap().has_ready_copy());
        }
    }

    #[test]
    fn placements_refresh_their_finish_and_reference_tolerance() {
        let mut doc = crate::Document::new("appearance after placement");
        let component = doc.add_component(Some("Part"), 0).unwrap();
        doc.body_components.insert("Pin".into(), component);
        doc.occurrences[0].transform = crate::rigid(Vec3::Y, Vec3::ZERO, Vec3::Z, 0.);
        let mut state = crate::ModelState::default();
        state.bodies.push(ModelBody::new("Pin".into(), kernel::box_solid(Vec3::ZERO, Vec3::new(2., 3., 4.)).unwrap(), 1));
        let mut cache = super::super::PlacedBodies::default();
        let initial = super::super::world_state_reusing(&doc, &state, &mut cache).unwrap();
        let colour = Some([0.1, 0.3, 0.8]);
        state.bodies[0].body = state.bodies[0].body.clone().with_color(colour);
        let coloured = super::super::world_state_reusing(&doc, &state, &mut cache).unwrap();
        assert_eq!(coloured.bodies[0].body.color(), colour);
        let paint = kernel::Paint { opacity: 0.6, faces: Vec::new(), name: Some("finish".into()), layer: Some("outer".into()) };
        state.bodies[0].body = state.bodies[0].body.clone().with_paint(Some(paint.clone()));
        let painted = super::super::world_state_reusing(&doc, &state, &mut cache).unwrap();
        assert_eq!(painted.bodies[0].body.paint(), Some(&paint));
        assert_eq!(coloured.bodies[0].body.paint(), None);
        assert_eq!(initial.bodies[0].body.color(), None);
        state.bodies[0] = ModelBody::new("Pin".into(), kernel::box_solid(Vec3::ZERO, Vec3::new(200., 3., 4.)).unwrap(), 2);
        let changed = super::super::world_state_reusing(&doc, &state, &mut cache).unwrap();
        assert_eq!(changed.bodies[0].display_tol().to_bits(), state.bodies[0].display_tol().to_bits());
        assert_ne!(changed.bodies[0].display_tol().to_bits(), initial.bodies[0].display_tol().to_bits());
        assert_ne!(changed.bodies[0].mesh().bounds(), initial.bodies[0].mesh().bounds());
    }

    #[test]
    fn placements_taken_as_before_and_placed_again_keep_their_order() {
        let mut doc = crate::Document::new("instances");
        let component = doc.add_component(Some("Part"), 0).unwrap();
        doc.body_components.insert("Pin".into(), component);
        doc.occurrences[0].transform = crate::rigid(Vec3::new(10., 0., 0.), Vec3::ZERO, Vec3::Y, 0.3);
        let second = doc.add_occurrence(component, 0, crate::rigid(Vec3::new(0., 20., 0.), Vec3::ZERO, Vec3::X, 0.6)).unwrap();
        doc.add_occurrence(component, 0, crate::rigid(Vec3::new(0., -20., 5.), Vec3::ZERO, Vec3::Z, 1.1)).unwrap();
        let mut state = crate::ModelState::default();
        state.bodies.push(ModelBody::new("Pin".into(), kernel::cylinder(Vec3::ZERO, Vec3::Z, 2., 8.).unwrap(), 1));
        let mut cache = super::super::PlacedBodies::default();
        let before = super::super::world_state_reusing(&doc, &state, &mut cache).unwrap();
        let meshes: Vec<_> = before.bodies.iter().map(|b| b.mesh()).collect();
        // The middle placement moves: the other two are taken as they were, it is placed again.
        doc.occurrences.iter_mut().find(|o| o.id == second).unwrap().transform = crate::rigid(Vec3::new(0., 40., 0.), Vec3::ZERO, Vec3::X, 0.2);
        let after = super::super::world_state_reusing(&doc, &state, &mut cache).unwrap();
        let fresh = super::super::world_state_reusing(&doc, &state, &mut super::super::PlacedBodies::default()).unwrap();
        let names = |st: &crate::ModelState| st.bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&after), names(&fresh));
        assert_eq!(names(&after), names(&before));
        for (i, (a, f)) in after.bodies.iter().zip(&fresh.bodies).enumerate() {
            assert_eq!(a.mesh().bounds(), f.mesh().bounds(), "body {i} is where a fresh placement puts it");
        }
        assert!(Arc::ptr_eq(&after.bodies[0].mesh(), &meshes[0]) && Arc::ptr_eq(&after.bodies[2].mesh(), &meshes[2]));
        assert!(!Arc::ptr_eq(&after.bodies[1].mesh(), &meshes[1]), "the moved placement is placed again");
    }
    #[test]
    fn only_proper_rigid_affine_matrices_reuse_reference_meshes() {
        let source = ModelBody::new("Part".into(), kernel::box_solid(Vec3::ZERO, Vec3::new(2., 3., 4.)).unwrap(), 1);
        assert!(PlacedMesh::new(&source, &crate::IDENTITY).is_some());
        for (col, row, value) in [(0, 0, -1.), (0, 0, 2.), (0, 1, 0.5), (0, 3, 0.1), (3, 3, 2.), (3, 0, f64::NAN), (3, 2, f64::INFINITY)] {
            let mut matrix = crate::IDENTITY;
            matrix[col][row] = value;
            assert!(PlacedMesh::new(&source, &matrix).is_none(), "{matrix:?}");
        }
        // A positive unit determinant alone is insufficient: this scale changes normals and tolerance.
        let mut scale = crate::IDENTITY;
        scale[0][0] = 2.;
        scale[1][1] = 0.5;
        assert!(PlacedMesh::new(&source, &scale).is_none());
    }
}
