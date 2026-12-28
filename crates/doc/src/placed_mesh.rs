//! Reference triangles belong to a definition, even while its occurrences move. Keep one lazy
//! source mesh and map it into each pose; retain the exact placed B-rep separately in ModelBody.
use solidcraft_geom::prelude::*;
use solidcraft_math::det::DetMath;
use std::sync::{Arc, OnceLock};

use scx_tess_model::TessPlan;
use solidcraft_geom::Mesh;
use solidcraft_kernel::{self as kernel, Body};
use solidcraft_values::Vec3;

use super::ModelBody;

impl ModelBody {
    /// The immutable definition the browser mesher receives. Its reference tolerance
    /// is `display_tol`, independent of placement and of the viewport's display quality.
    pub fn reference_body(&self) -> &Body {
        self.mesh_placement.as_deref().map_or(&self.body, PlacedMesh::body)
    }

    fn reference_cell(&self) -> &OnceLock<Arc<Mesh>> {
        self.mesh_placement.as_deref().map_or(&self.mesh, |placed| &placed.mesh)
    }

    /// Has this placement's source already been meshed? Does not make a moved copy.
    pub fn reference_ready(&self) -> bool {
        self.reference_cell().get().is_some()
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
        let _ = self.reference_cell().set(Arc::new(mesh));
        true
    }

    /// [`ModelBody::mesh`] without keeping a placement's moved copy with the body: for a one-off
    /// reader (a thumbnail), which must not leave every placed part's triangles in memory.
    pub fn mesh_uncached(&self) -> Arc<Mesh> {
        match (self.mesh.get(), self.mesh_placement.as_deref()) {
            (None, Some(placed)) => placed.mesh(),
            _ => self.mesh(),
        }
    }
}

pub(super) type RunningOnCell = Arc<std::sync::Mutex<Option<(Body, Arc<kernel::RunningOn>)>>>;

#[derive(Debug)]
pub(super) struct PlacedMesh {
    body: Body,
    mesh: Arc<OnceLock<Arc<Mesh>>>,
    /// The definition's display plans and their meshes by display quality (its own cells):
    /// each placement draws them moved, so a part is planned once however often it is placed.
    plans: Arc<[OnceLock<Option<Arc<TessPlan>>>; 4]>,
    plan_meshes: Arc<[OnceLock<Option<Arc<Mesh>>>; 4]>,
    /// The definition's sampled displays by display quality (its own cells), which its display
    /// plans, plan meshes and reference mesh are (behaviour decision 42).
    sampled: SampledCells,
    /// The definition's refinement steps refused (behaviour decision 45), which every placement
    /// shares.
    refine_refused: RefineRefused,
    /// The definition's whole-edge continuation table ([`ModelBody::running_on`]), shared by
    /// every proper rigid placement: edge continuation depends only on topology, surface
    /// identity, tangency and crease closings, all invariant under rigid motion, and matches the
    /// definition's display edge indices in `mesh`.
    running_on: RunningOnCell,
    /// The definition's own opposite hand: a copy of a copy is a rigid move of that.
    opposite_hand: Arc<OnceLock<OppositeHand>>,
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
        let hand = cell.get_or_init(|| OppositeHand {
            source: body.clone(),
            definition: ModelBody::new(String::new(), copy.clone(), source.feature),
            matrix,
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
                body: original.body.clone(),
                mesh: original.mesh.clone(),
                plans: original.plans.clone(),
                plan_meshes: original.plan_meshes.clone(),
                sampled: original.sampled.clone(),
                refine_refused: original.refine_refused.clone(),
                running_on: original.running_on.clone(),
                opposite_hand: original.opposite_hand.clone(),
                transform: crate::mat_mul(transform, &original.transform),
                tolerance: original.tolerance,
            },
            None => Self {
                body: source.body.clone(),
                mesh: source.mesh.clone(),
                plans: source.plan.clone(),
                plan_meshes: source.plan_mesh.clone(),
                sampled: source.sampled.clone(),
                refine_refused: source.refine_refused.clone(),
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
    pub(super) fn definition_cell(&self) -> Arc<OnceLock<Arc<Mesh>>> {
        self.mesh.clone()
    }

    /// The definition's refinement steps refused ([`ModelBody::refined_source`]).
    pub(super) fn refine_refused(&self) -> &RefineRefused {
        &self.refine_refused
    }

    /// Whether the definition's reference mesh is made.
    pub(super) fn mesh_made(&self) -> bool {
        self.mesh.get().is_some()
    }

    /// The definition's body, in the definition's place.
    pub(super) fn body(&self) -> &Body {
        &self.body
    }

    /// The definition's body and whole-edge continuation cache ([`ModelBody::running_on`]).
    pub(super) fn running_on_cell(&self) -> (&Body, &std::sync::Mutex<Option<(Body, Arc<kernel::RunningOn>)>>) {
        (&self.body, &self.running_on)
    }

    /// Where this placement puts the definition.
    pub(super) fn transform(&self) -> &crate::Mat {
        &self.transform
    }

    pub(super) fn mesh(&self) -> Arc<Mesh> {
        Arc::new(self.moved(&reference_mesh(&self.body, &self.mesh, self.tolerance)))
    }

    /// The definition's display plan at quality `q` (made once, in its own cell), moved here.
    pub(super) fn plan(&self, q: crate::display_quality::DisplayQuality, name: &str) -> Option<Arc<TessPlan>> {
        let source = definition_plan(&self.body, &self.sampled, self.plans.get(q.index())?, q, name)?;
        match source.transformed(&crate::scx_values::affine_of(&self.transform)) {
            Ok(plan) => Some(Arc::new(plan)),
            Err(e) => {
                log::debug!("{name}: no placed display plan ({e})");
                None
            }
        }
    }

    /// The definition's display plan at quality `q`, made once in its own cell
    /// ([`ModelBody::warm_plan_in_place`]).
    pub(super) fn warm_plan(&self, q: crate::display_quality::DisplayQuality, name: &str) {
        if let Some(cell) = self.plans.get(q.index()) {
            let _ = definition_plan(&self.body, &self.sampled, cell, q, name);
        }
    }

    /// The definition's display plan mesh at quality `q`, moved here.
    pub(super) fn plan_mesh(&self, q: crate::display_quality::DisplayQuality, name: &str) -> Option<Arc<Mesh>> {
        let (source, _) = self.source_plan_mesh(q, name)?;
        Some(Arc::new(self.moved(&source)))
    }

    /// The definition's reference mesh (shared by every placement of it) and this placement.
    pub(super) fn source_mesh(&self) -> (Arc<Mesh>, crate::Mat) {
        (reference_mesh(&self.body, &self.mesh, self.tolerance), self.transform)
    }

    /// The definition's display plan mesh at quality `q` (shared by every placement of it) and
    /// this placement.
    /// The definition's plan meshes, by display quality (made or not yet).
    pub(super) fn plan_mesh_cells(&self) -> &Arc<[OnceLock<Option<Arc<Mesh>>>; 4]> {
        &self.plan_meshes
    }

    pub(super) fn source_plan_mesh(&self, q: crate::display_quality::DisplayQuality, name: &str) -> Option<(Arc<Mesh>, crate::Mat)> {
        let cell = self.plan_meshes.get(q.index())?;
        // Not kept while none: a definition past its sampled budget is planned once that ends
        // (PF5448).
        let source = match cell.get() {
            Some(made) => made.clone()?,
            None => {
                let plan = definition_plan(&self.body, &self.sampled, self.plans.get(q.index())?, q, name)?;
                let made = plan_mesh_of(&self.body, &self.sampled, &plan)?;
                cell.get_or_init(|| Some(made)).clone()?
            }
        };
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
            self.sampled = old.sampled.clone();
            self.refine_refused = old.refine_refused.clone();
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
/// cells (its reference mesh, its display plans, their meshes and its sampled displays at each quality), its edge
/// polylines, or the definition cells a placed or mirrored copy shares with the other copies of
/// its definition. A result the evaluation cache keeps pays for the units of its bodies once they
/// are filled and no state of the design holds them ([`super::EvalCache`]): they are filled
/// after the result is kept, when a view or a check (Clearance, Interference) meshes the body,
/// and every clone of the body shares them.
#[derive(Clone, Debug)]
pub(super) enum DisplayUnit {
    Own {
        mesh: Arc<OnceLock<Arc<Mesh>>>,
        plan: Arc<[OnceLock<Option<Arc<TessPlan>>>; 4]>,
        plan_mesh: Arc<[OnceLock<Option<Arc<Mesh>>>; 4]>,
        sampled: SampledCells,
        /// The body's opposite hand, which may be made after the unit is held
        /// ([`DisplayUnit::hand_units`]).
        hand: Arc<OnceLock<OppositeHand>>,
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
            DisplayUnit::Own { mesh, plan, plan_mesh, sampled, .. } => filled_bytes(mesh, plan, plan_mesh, sampled),
            DisplayUnit::Lines(lines) => lines.get().map_or(0, kernel::EdgeLines::heap_bytes),
            DisplayUnit::Placed(placed) => filled_bytes(&placed.mesh, &placed.plans, &placed.plan_meshes, &placed.sampled),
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
pub(super) type HandCell = Arc<OnceLock<OppositeHand>>;

/// Calls `f` with the units of the opposite hand in `cell` and of those made from it in turn: a
/// definition's own opposite hand is that of the copies mirrored from its copies.
fn each_hand_unit<'a>(cell: &'a OnceLock<OppositeHand>, f: &mut impl FnMut(UnitOf<'a>)) {
    let mut hand = cell.get();
    while let Some(h) = hand {
        f(UnitOf::Own(&h.definition));
        f(UnitOf::Lines(&h.definition.edge_lines));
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
            UnitOf::Own(b) => DisplayUnit::Own {
                mesh: b.mesh.clone(),
                plan: b.plan.clone(),
                plan_mesh: b.plan_mesh.clone(),
                sampled: b.sampled.clone(),
                hand: b.opposite_hand.clone(),
            },
            UnitOf::Lines(lines) => DisplayUnit::Lines(Arc::clone(lines)),
            UnitOf::Placed(placed) => DisplayUnit::Placed(Arc::clone(placed)),
        }
    }
}

/// The bytes the filled cells of one unit hold. The display plans and their meshes are mostly the
/// sampled displays' own (behaviour decision 42), and Normal quality's mesh can be the reference
/// mesh: each plan and mesh counts once.
fn filled_bytes(
    mesh: &OnceLock<Arc<Mesh>>,
    plans: &[OnceLock<Option<Arc<TessPlan>>>; 4],
    plan_meshes: &[OnceLock<Option<Arc<Mesh>>>; 4],
    sampled: &[OnceLock<Option<kernel::SampledDisplay>>; 4],
) -> usize {
    let sampled = || sampled.iter().filter_map(|cell| cell.get()?.as_ref());
    let mut plans: Vec<&Arc<TessPlan>> =
        plans.iter().filter_map(|cell| cell.get()?.as_ref()).chain(sampled().map(kernel::SampledDisplay::drawing_plan)).collect();
    plans.sort_unstable_by_key(|p| Arc::as_ptr(p));
    plans.dedup_by(|a, b| Arc::ptr_eq(a, b));
    let mut meshes: Vec<&Arc<Mesh>> = mesh
        .get()
        .into_iter()
        .chain(plan_meshes.iter().filter_map(|cell| cell.get()?.as_ref()))
        .chain(sampled().map(kernel::SampledDisplay::drawing_mesh))
        .collect();
    meshes.sort_unstable_by_key(|m| Arc::as_ptr(m));
    meshes.dedup_by(|a, b| Arc::ptr_eq(a, b));
    let plans = plans.into_iter().map(|p| kernel::plan_heap_bytes(p));
    plans.chain(meshes.into_iter().map(|m| m.heap_bytes())).fold(0, usize::saturating_add)
}

impl ModelBody {
    /// Calls `f` with each of this body's display units: its own cells and edge polylines, its
    /// definition's cells when it is a placed or mirrored copy, and those of the definitions its
    /// opposite hands keep for its mirrored copies ([`OppositeHand`]), which stay alive with it
    /// once those copies are gone. A cell not filled yet is only looked at, never filled.
    fn each_display_unit<'a>(&'a self, f: &mut impl FnMut(UnitOf<'a>)) {
        f(UnitOf::Own(self));
        f(UnitOf::Lines(&self.edge_lines));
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

/// What became of a sampled display asked for within a budget ([`ModelBody::sampled_display_within`]).
#[derive(Clone, Debug)]
pub enum SampledWithin {
    /// Made in time (or made before): draw the body from it until its proved display is made.
    Made(kernel::SampledDisplay),
    /// The body has none (a placed copy, a mesh body, or the kernel refused it).
    None,
    /// Not made within the budget, now or on its one try: it is left to end on its own, and kept
    /// when it does ([`SAMPLED_LATE_LIMIT`]); till then the body keeps the last picture drawn of
    /// it, and it is never drawn from its proved display (PF5448).
    OverBudget,
    /// Not tried: [`MAX_ABANDONED`] sampled displays past their budget still run.
    Busy,
}

/// How many sampled displays left past their budget may still run before no other is started.
pub const MAX_ABANDONED: usize = 2;

/// How long one body's sampled display may be waited for (behaviour decisions 37 and 42). A
/// sampled display is made in a fraction of the proved one's time, so a body past this is one
/// scx is stuck on: it is left to end on its own and drawn when it does ([`SAMPLED_LATE_LIMIT`]).
pub const SAMPLED_BUDGET: std::time::Duration = std::time::Duration::from_secs(5);

/// How long a sampled display left past its budget may run, from when it began, before it is
/// asked to stop (PF5448): one that ends sooner is kept and drawn, so a body over its budget on
/// a design's first open is drawn late rather than not at all; one still running then is stuck,
/// and stopping it frees its place among the [`MAX_ABANDONED`].
pub const SAMPLED_LATE_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

/// A body's sampled displays by display quality ([`ModelBody::sampled_display_at`]).
pub(super) type SampledCells = Arc<[OnceLock<Option<kernel::SampledDisplay>>; 4]>;

/// The sampled display of `body` at display quality `q`, kept in its cell of `cells` (made once,
/// within `budget`, [`ModelBody::sampled_display_within`]). What is kept is what came of the one
/// try: the display, or none (refused, or past its budget), so no later ask waits out a budget
/// again; an ask while it is being made waits for that one. One past its budget is left to end
/// on its own and kept apart when it does ([`late`]): from then on it answers as made. Nothing
/// is kept while [`MAX_ABANDONED`] run, so a later ask tries it. `names`: the body's and its
/// part's, for the log. The browser build, which cannot start a thread, makes it in place.
fn sampled_at(
    body: &Body,
    cells: &SampledCells,
    names: (&str, &str),
    q: crate::display_quality::DisplayQuality,
    budget: std::time::Duration,
) -> SampledWithin {
    let Some(cell) = cells.get(q.index()) else { return SampledWithin::None };
    // Not tried, and nothing kept, while MAX_ABANDONED run: a later ask tries it (PF5448: a body
    // is drawn from nothing but its sampled display, so a kept "none" would never be drawn).
    #[cfg(not(target_arch = "wasm32"))]
    if cell.get().is_none() && (abandoned_sampled_displays() >= MAX_ABANDONED || NO_ROOM.with(std::cell::Cell::get)) {
        return SampledWithin::Busy;
    }
    let mut tried = None;
    let made = cell
        .get_or_init(|| {
            let t = kernel::MeshTolerance { chord: q.chord(body.size()), angle: Some(q.angle()) };
            let outcome = within::sampled(
                body,
                Arc::as_ptr(cells) as usize,
                names,
                t,
                budget,
                ("its sampled display", "not drawn until it ends"),
                Some((Arc::downgrade(cells), q.index())),
            );
            let made = match &outcome {
                SampledWithin::Made(made) => Some(made.clone()),
                SampledWithin::None | SampledWithin::OverBudget => None,
                // Put off (the room went while this waited for the cell): noted, so the empty
                // cell is never read as refused, and tried again at a later ask.
                SampledWithin::Busy => {
                    #[cfg(not(target_arch = "wasm32"))]
                    late_note(&Arc::downgrade(cells), q.index(), Late::Busy);
                    None
                }
            };
            tried = Some(outcome);
            made
        })
        .clone();
    // A kept "none" answers as the try it came of: past its budget (made since, or still
    // running), put off (tried now if there is room), or refused.
    tried.unwrap_or_else(|| match made {
        Some(made) => SampledWithin::Made(made),
        None => match late(cells, q) {
            Some(Late::Made(made)) => SampledWithin::Made(made),
            Some(Late::Running) => SampledWithin::OverBudget,
            Some(Late::Busy) => put_off_sampled(body, cells, names, q, budget),
            Some(Late::Refused) | None => SampledWithin::None,
        },
    })
}

/// The sampled display put off at `cells`' quality `q` ([`Late::Busy`]), made now within
/// `budget` if there is room, and noted as any try is: made, refused, or left past its budget.
fn put_off_sampled(
    body: &Body,
    cells: &SampledCells,
    names: (&str, &str),
    q: crate::display_quality::DisplayQuality,
    budget: std::time::Duration,
) -> SampledWithin {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (body, cells, names, q, budget);
        SampledWithin::Busy
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if abandoned_sampled_displays() >= MAX_ABANDONED || !late_claim(cells, q.index()) {
            return SampledWithin::Busy;
        }
        let weak = Arc::downgrade(cells);
        let t = kernel::MeshTolerance { chord: q.chord(body.size()), angle: Some(q.angle()) };
        let what = ("its sampled display", "not drawn until it ends");
        let outcome = within::sampled(body, Arc::as_ptr(cells) as usize, names, t, budget, what, Some((weak.clone(), q.index())));
        match &outcome {
            SampledWithin::Made(made) => {
                late_note(&weak, q.index(), Late::Made(made.clone()));
                LATE_CHANGED.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            }
            SampledWithin::None => late_note(&weak, q.index(), Late::Refused),
            SampledWithin::Busy => late_note(&weak, q.index(), Late::Busy),
            // Noted running when it was left.
            SampledWithin::OverBudget => {}
        }
        outcome
    }
}

/// What became of a sampled display left past its budget ([`sampled_at`]).
/// The browser build never leaves one past its budget, so it makes none of these.
#[derive(Clone, Debug)]
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(super) enum Late {
    /// Still running.
    Running,
    /// Ended, made: the body is drawn from it.
    Made(kernel::SampledDisplay),
    /// Ended, not made (refused, or stopped at [`SAMPLED_LATE_LIMIT`]): asked for coarser.
    Refused,
    /// Not tried: [`MAX_ABANDONED`] sampled displays past their budget ran when it was asked
    /// for, and its cell was kept empty-handed. Tried again at the next ask once one ends
    /// ([`late_sampled_changed`]); never read as refused.
    Busy,
}

/// The sampled cells (held weakly) and quality of each try past its budget, and what became of
/// it (PF5448): a body over its budget is drawn from its sampled display once it ends. A weak
/// hold keeps the cells' address while the entry stands, so another body's cells never take it;
/// entries of dropped bodies go at the next try.
type LateTries = Vec<(std::sync::Weak<[OnceLock<Option<kernel::SampledDisplay>>; 4]>, usize, Late)>;
static LATE: std::sync::Mutex<LateTries> = std::sync::Mutex::new(Vec::new());
/// How often a sampled display left past its budget has ended, or one put off has been made
/// ([`late_sampled_changed`]).
static LATE_CHANGED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Whether a sampled display left past its budget still runs: a viewport looks again now and
/// then until none does, to draw what it makes, and to ask again for the ones put off while it
/// ran ([`SampledWithin::Busy`]) (PF5448).
pub fn late_sampled_running() -> bool {
    abandoned_sampled_displays() > 0
}

/// Changes whenever a sampled display left past its budget ends (made, refused or stopped,
/// freeing room for one put off), or one put off is made: a viewport's scene, which drew those
/// bodies as not drawn, is built again when this changes (PF5448).
pub fn late_sampled_changed() -> u64 {
    LATE_CHANGED.load(std::sync::atomic::Ordering::Acquire)
}

fn same_cells(
    e: &std::sync::Weak<[OnceLock<Option<kernel::SampledDisplay>>; 4]>,
    cells: *const [OnceLock<Option<kernel::SampledDisplay>>; 4],
) -> bool {
    std::ptr::eq(e.as_ptr(), cells)
}

/// Note a try at `cells`' quality `q` left past its budget, running.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn late_began(cells: &std::sync::Weak<[OnceLock<Option<kernel::SampledDisplay>>; 4]>, q: usize) {
    late_note(cells, q, Late::Running);
}

/// Note what became of the try at `cells`' quality `q`, in place of what was noted.
#[cfg(not(target_arch = "wasm32"))]
fn late_note(cells: &std::sync::Weak<[OnceLock<Option<kernel::SampledDisplay>>; 4]>, q: usize, state: Late) {
    if let Ok(mut tries) = LATE.lock() {
        tries.retain(|(c, at, _)| c.strong_count() > 0 && !(same_cells(c, cells.as_ptr()) && *at == q));
        tries.push((cells.clone(), q, state));
    }
}

/// Take the put-off try at `cells`' quality `q` to make now: `false` when it is not put off
/// (another ask took it).
#[cfg(not(target_arch = "wasm32"))]
fn late_claim(cells: &SampledCells, q: usize) -> bool {
    let Ok(mut tries) = LATE.lock() else { return false };
    match tries.iter_mut().find(|(c, at, _)| same_cells(c, Arc::as_ptr(cells)) && *at == q) {
        Some((_, _, state)) if matches!(state, Late::Busy) => {
            *state = Late::Running;
            true
        }
        _ => false,
    }
}

/// Keep what a try left past its budget made, once it ends.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn late_ended(
    cells: &std::sync::Weak<[OnceLock<Option<kernel::SampledDisplay>>; 4]>,
    q: usize,
    made: kernel::Result<kernel::SampledDisplay>,
) {
    if let Ok(mut tries) = LATE.lock()
        && let Some((_, _, state)) = tries.iter_mut().find(|(c, at, _)| same_cells(c, cells.as_ptr()) && *at == q)
    {
        *state = made.map_or(Late::Refused, Late::Made);
    }
}

/// What became of the try at `cells`' quality `q` left past its budget, if it was.
pub(super) fn late(cells: &SampledCells, q: crate::display_quality::DisplayQuality) -> Option<Late> {
    let tries = LATE.lock().ok()?;
    tries.iter().find(|(c, at, _)| same_cells(c, Arc::as_ptr(cells)) && *at == q.index()).map(|(_, _, state)| state.clone())
}

/// The sampled display kept at `cells`' quality `q`: made in its budget, or made since, past it.
pub(super) fn kept_sampled(cells: &SampledCells, q: crate::display_quality::DisplayQuality) -> Option<kernel::SampledDisplay> {
    match cells.get(q.index())?.get()? {
        Some(made) => Some(made.clone()),
        None => match late(cells, q)? {
            Late::Made(made) => Some(made),
            Late::Running | Late::Refused | Late::Busy => None,
        },
    }
}

/// The refinement steps of a body whose sampled display failed or took past its budget, by
/// display quality: the least such step at each (0: none). Behaviour decision 45.
pub(super) type RefineRefused = Arc<[std::sync::atomic::AtomicU8; 4]>;

/// `body`'s display refined `k` steps finer than `q` ([`ModelBody::refined_source`]): its sampled
/// display at `t`, made now within `budget` and kept nowhere. Never proved (behaviour decision
/// 45): `None` where the sampled display fails or takes past its budget, and the viewport keeps
/// the coarser display it draws. That is noted in `refused` and logged once, naming the body and
/// its part (`names`); from then on this step and every finer one at `q` answer `None` at once,
/// untried, until the body changes (a changed body has cells of its own). `id` names the body
/// for [`hold_sampled_display_for_tests`]. Not tried while [`MAX_ABANDONED`] sampled displays
/// past their budget still run, which is not noted: a later ask tries it.
pub(super) fn refined_sampled(
    body: &Body,
    id: usize,
    (name, part): (&str, &str),
    (q, k): (crate::display_quality::DisplayQuality, u8),
    t: kernel::MeshTolerance,
    budget: std::time::Duration,
    refused: &RefineRefused,
) -> Option<(Arc<TessPlan>, Arc<Mesh>)> {
    use std::sync::atomic::Ordering;
    let cell = refused.get(q.index())?;
    let from = cell.load(Ordering::Acquire);
    if from != 0 && k >= from {
        log::debug!("{name}: not refined {k} steps; its sampled display refined {from} steps was not made");
        return None;
    }
    let made = {
        let what = format!("its sampled display refined {k} steps");
        within::sampled(body, id, (name, part), t, budget, (&what, "kept at the coarser display drawn"), None)
    };
    match made {
        SampledWithin::Made(sampled) => Some((Arc::clone(sampled.drawing_plan()), Arc::clone(sampled.drawing_mesh()))),
        SampledWithin::Busy => {
            log::debug!("{name}: not refined {k} steps now: sampled displays past their budget still run");
            None
        }
        SampledWithin::None | SampledWithin::OverBudget => {
            let _ = cell.try_update(Ordering::AcqRel, Ordering::Acquire, |was| (was == 0 || k < was).then_some(k));
            None
        }
    }
}

/// Sampled displays left past their budget that still run.
pub fn abandoned_sampled_displays() -> usize {
    within::ABANDONED.load(std::sync::atomic::Ordering::Acquire)
}

/// Make the sampled display of `body` (and of the copies sharing its display) wait, on its
/// worker, until the guard is dropped, whatever stops it: a body whose sampled display never
/// ends, for tests of the budget ([`ModelBody::sampled_display_within`]).
#[doc(hidden)]
pub fn hold_sampled_display_for_tests(body: &ModelBody) -> HeldSampled {
    let id = Arc::as_ptr(&body.sampled) as usize;
    if let Ok(mut held) = within::HELD.lock() {
        held.push(id);
    }
    HeldSampled(id)
}

thread_local! {
    /// Set while a [`NoRoom`] lives on this thread ([`no_room_for_tests`]).
    static NO_ROOM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While the guard lives, a sampled display not tried yet and asked on this thread is put off
/// ([`SampledWithin::Busy`]: nothing tried, nothing kept), as if [`MAX_ABANDONED`] past their
/// budget ran, without holding any: for tests of a put-off body that leave other threads' room
/// alone.
#[doc(hidden)]
pub fn no_room_for_tests() -> NoRoom {
    NO_ROOM.with(|n| n.set(true));
    NoRoom(())
}

/// Puts off untried sampled displays on its thread until dropped ([`no_room_for_tests`]).
#[doc(hidden)]
pub struct NoRoom(());

impl Drop for NoRoom {
    fn drop(&mut self) {
        NO_ROOM.with(|n| n.set(false));
    }
}

/// Holds a body's sampled display until dropped ([`hold_sampled_display_for_tests`]).
#[doc(hidden)]
pub struct HeldSampled(usize);

impl Drop for HeldSampled {
    fn drop(&mut self) {
        if let Ok(mut held) = within::HELD.lock() {
            held.retain(|id| *id != self.0);
        }
    }
}

/// The browser build's `within`: it cannot start a thread, so a sampled display is made now,
/// in place, with no budget; none is ever left past its budget, and nothing waits on `HELD`.
#[cfg(target_arch = "wasm32")]
mod within {
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;

    use solidcraft_kernel as kernel;

    use super::SampledWithin;

    /// Always 0: nothing is left past its budget here.
    pub(super) static ABANDONED: AtomicUsize = AtomicUsize::new(0);
    /// Bodies held for a test; nothing here waits on them (no worker to hold).
    pub(super) static HELD: Mutex<Vec<usize>> = Mutex::new(Vec::new());

    /// A body's sampled cells (held weakly) and the quality a try is kept at when it ends late.
    pub(super) type KeepLate = (std::sync::Weak<[std::sync::OnceLock<Option<kernel::SampledDisplay>>; 4]>, usize);

    /// `body`'s sampled display at `t`, made now: `budget`, `id` and `keep_late` have nothing to
    /// do here. Logged as the native build logs a display not made.
    pub(super) fn sampled(
        body: &kernel::Body,
        id: usize,
        (name, part): (&str, &str),
        t: kernel::MeshTolerance,
        budget: Duration,
        (what, instead): (&str, &str),
        keep_late: Option<KeepLate>,
    ) -> SampledWithin {
        let _ = (id, budget, keep_late);
        match body.sampled_display(&t) {
            Ok(made) => SampledWithin::Made(made),
            Err(e) => {
                log::info!("{name} (part {part}): {what} was not made ({e}); {instead}");
                SampledWithin::None
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod within {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use solidcraft_kernel as kernel;

    use super::{MAX_ABANDONED, SampledWithin};

    pub(super) static ABANDONED: AtomicUsize = AtomicUsize::new(0);
    /// The bodies (their sampled cells' address) whose sampled display waits for a test.
    pub(super) static HELD: Mutex<Vec<usize>> = Mutex::new(Vec::new());

    fn held(id: usize) -> bool {
        HELD.lock().is_ok_and(|h| h.contains(&id))
    }

    /// The worker's result, or that its caller left it, or that it ended after that.
    enum Handoff {
        Waiting,
        Done(kernel::Result<kernel::SampledDisplay>),
        Left,
        EndedLate,
    }

    /// A body's sampled cells (held weakly) and the quality a try is kept at when it ends late.
    pub(super) type KeepLate = (std::sync::Weak<[std::sync::OnceLock<Option<kernel::SampledDisplay>>; 4]>, usize);

    /// `body`'s sampled display at `t` within `budget`, made on a worker of its own; past the
    /// budget the worker is left to end on its own, counted until it does. With `keep_late` it
    /// runs on until [`super::SAMPLED_LATE_LIMIT`] from when it began, then is asked to stop, and
    /// what it makes is kept ([`super::late_ended`]); without, it is asked to stop at once and
    /// what it makes is not used. `id` names the body for [`HELD`]; `name` and `part` for the
    /// log. `what` names the display in the log, and `instead` what is drawn without it.
    pub(super) fn sampled(
        body: &kernel::Body,
        id: usize,
        (name, part): (&str, &str),
        t: kernel::MeshTolerance,
        budget: Duration,
        (what, instead): (&str, &str),
        keep_late: Option<KeepLate>,
    ) -> SampledWithin {
        if ABANDONED.load(Ordering::Acquire) >= MAX_ABANDONED {
            return SampledWithin::Busy;
        }
        let worker_body = body.clone();
        let worker_name = name.to_string();
        let worker_what = what.to_string();
        let worker_t = t;
        let stop = kernel::Stop::new();
        let handoff = Arc::new((Mutex::new(Handoff::Waiting), std::sync::Condvar::new()));
        let (worker_stop, worker_handoff) = (stop.clone(), handoff.clone());
        let worker_keep = keep_late.clone();
        let started = Instant::now();
        let spawned = kernel::kernel_thread("sampled-display").spawn(move || {
            while held(id) {
                std::thread::sleep(Duration::from_millis(5));
            }
            let made = worker_stop.within(|| kernel::guard("sampled display", || worker_body.sampled_display(&worker_t)));
            let (lock, ready) = &*worker_handoff;
            let Ok(mut h) = lock.lock() else { return };
            if matches!(*h, Handoff::Left) {
                let kept = if worker_keep.is_some() && made.is_ok() { "; kept and drawn" } else { "" };
                log::warn!("{worker_name}: {worker_what} ended {:.1} s after it began, past its budget{kept}", started.elapsed().as_secs_f64());
                // Kept before it stops counting: whoever sees it ended finds what it made.
                if let Some((cells, q)) = &worker_keep {
                    super::late_ended(cells, *q, made);
                }
                ABANDONED.fetch_sub(1, Ordering::AcqRel);
                super::LATE_CHANGED.fetch_add(1, Ordering::AcqRel);
                *h = Handoff::EndedLate;
                ready.notify_all();
                return;
            }
            *h = Handoff::Done(made);
            ready.notify_all();
        });
        if spawned.is_err() {
            // No thread: made here, as it was before there was a budget.
            return body.sampled_display(&t).map_or(SampledWithin::None, SampledWithin::Made);
        }
        let (lock, ready) = &*handoff;
        let Ok(guard) = lock.lock() else { return SampledWithin::OverBudget };
        let Ok((mut h, _)) = ready.wait_timeout_while(guard, budget, |h| matches!(h, Handoff::Waiting)) else {
            return SampledWithin::OverBudget;
        };
        match std::mem::replace(&mut *h, Handoff::Left) {
            Handoff::Done(made) => match made {
                Ok(made) => SampledWithin::Made(made),
                Err(e) => {
                    log::info!("{name} (part {part}): {what} was not made ({e}); {instead}");
                    SampledWithin::None
                }
            },
            _ => {
                // Left to end on its own, and counted until it ends. Kept late: noted before the
                // worker can see it left (this holds the handoff), and asked to stop at the late
                // limit by a watch of its own; else asked to stop now.
                ABANDONED.fetch_add(1, Ordering::AcqRel);
                let watched = keep_late.is_some_and(|(cells, q)| {
                    super::late_began(&cells, q);
                    let (watch_handoff, watch_stop) = (handoff.clone(), stop.clone());
                    let until = started + super::SAMPLED_LATE_LIMIT;
                    kernel::kernel_thread("sampled-display-late")
                        .spawn(move || {
                            let (lock, ended) = &*watch_handoff;
                            let Ok(h) = lock.lock() else { return watch_stop.stop() };
                            let left = until.saturating_duration_since(Instant::now());
                            if ended.wait_timeout_while(h, left, |h| matches!(h, Handoff::Left)).is_ok_and(|(h, _)| matches!(*h, Handoff::Left)) {
                                watch_stop.stop();
                            }
                        })
                        .is_ok()
                });
                if !watched {
                    stop.stop();
                }
                log::warn!("{name} (part {part}): {what} took over its budget of {:.1} s; {instead}", budget.as_secs_f64());
                SampledWithin::OverBudget
            }
        }
    }
}

impl ModelBody {
    /// The sampled display at display quality `q` ([`kernel::SampledDisplay`], behaviour
    /// decision 20: the display plan with its chord proofs deferred, and its mesh): what a
    /// viewport draws this body from while its proved display
    /// ([`ModelBody::mesh`], [`ModelBody::gpu_plan_at`], [`ModelBody::plan_mesh_at`]) is made in
    /// the background. Made once per level, at the plan's tolerance at `q` (at Normal, the
    /// reference mesh's). `None` for a rigidly placed copy (drawn from its definition's mesh,
    /// moved) and a body the kernel has none for (a mesh body): those are drawn once proved.
    pub fn sampled_display_at(&self, q: crate::display_quality::DisplayQuality) -> Option<kernel::SampledDisplay> {
        if self.mesh_placement.is_some() {
            return None;
        }
        let cell = self.sampled.get(q.index())?;
        cell.get_or_init(|| {
            let t = solidcraft_kernel::MeshTolerance { chord: q.chord(self.body.size()), angle: Some(q.angle()) };
            match self.body.sampled_display(&t) {
                Ok(sampled) => Some(sampled),
                Err(e) => {
                    log::debug!("{}: no sampled display mesh ({e})", self.name);
                    None
                }
            }
        })
        .clone()
    }

    /// The mesh a viewport or preview draws this body with at display quality `q` (PF5448:
    /// drawing never makes the proved mesh, which is only for certified export and picks): its
    /// sampled display's drawing mesh at `q`, else at the coarser qualities in turn, made now in
    /// the body's cells with no budget (a worker's ask: the preview's job). A rigidly placed copy
    /// is drawn from its definition's sampled display, moved. A body that draws its own triangles
    /// (a mesh body: they are the data) is drawn from them ([`ModelBody::mesh`]). `Err` says why
    /// it is not drawn: the caller draws its outline or nothing and notes it, never the proved
    /// mesh in its place.
    pub fn drawing_mesh_at(&self, q: crate::display_quality::DisplayQuality) -> Result<Arc<Mesh>, String> {
        let (body, cells) = self.drawing_source();
        if draws_own_triangles(body) {
            return Ok(self.mesh());
        }
        // Once a quality took past its budget, the coarser ones are made within it too: a timed
        // out display never sets off unbudgeted work here.
        let timed_out = std::cell::Cell::new(false);
        let made = sampled_or_coarser(&self.name, q, |level| {
            let Some(cell) = cells.get(level.index()) else { return SampledWithin::None };
            if cell.get().is_none() && timed_out.get() {
                return sampled_at(body, cells, (&self.name, &self.name), level, SAMPLED_BUDGET);
            }
            let made = cell.get_or_init(|| {
                let t = solidcraft_kernel::MeshTolerance { chord: level.chord(body.size()), angle: Some(level.angle()) };
                match body.sampled_display(&t) {
                    Ok(sampled) => Some(sampled),
                    Err(e) => {
                        log::debug!("{}: no sampled display mesh at {level:?} quality ({e})", self.name);
                        None
                    }
                }
            });
            if let Some(made) = made {
                return SampledWithin::Made(made.clone());
            }
            // An empty cell answers as the try it came of: one past its budget is drawn once it
            // ends and holds back the coarser ones till then; one put off is tried again.
            match late(cells, level) {
                Some(Late::Made(made)) => SampledWithin::Made(made),
                Some(Late::Running) => SampledWithin::OverBudget,
                Some(Late::Busy) => put_off_sampled(body, cells, (&self.name, &self.name), level, SAMPLED_BUDGET),
                Some(Late::Refused) => {
                    timed_out.set(true);
                    SampledWithin::None
                }
                None => SampledWithin::None,
            }
        })
        .map_err(|why| why.to_string())?;
        Ok(self.placed_drawing(made.drawing_mesh()))
    }

    /// [`ModelBody::drawing_mesh_at`] if what it draws is made already, at `q` or a coarser
    /// quality: asking never makes a sampled display (the window thread's ask). A body that draws
    /// its own triangles is drawn from them, as before ([`ModelBody::mesh`]).
    pub fn drawing_mesh_made(&self, q: crate::display_quality::DisplayQuality) -> Option<Arc<Mesh>> {
        let (body, cells) = self.drawing_source();
        if draws_own_triangles(body) {
            return Some(self.mesh());
        }
        let coarser = crate::display_quality::DisplayQuality::ALL[..q.index()].iter().rev();
        let made = std::iter::once(&q).chain(coarser).find_map(|&level| kept_sampled(cells, level))?;
        Some(self.placed_drawing(made.drawing_mesh()))
    }

    /// Whether this body is not drawn at display quality `q` (PF5448): its sampled display at `q`
    /// was tried and not made (past its budget, or refused) and none is made at a coarser
    /// quality, and drawing never makes its proved display in its place. Asking makes nothing.
    pub fn not_drawn(&self, q: crate::display_quality::DisplayQuality) -> bool {
        let (body, cells) = self.drawing_source();
        !draws_own_triangles(body) && cells.get(q.index()).and_then(OnceLock::get).is_some_and(Option::is_none) && self.drawing_mesh_made(q).is_none()
    }

    /// Whether this body draws its own triangles rather than a sampled display (a mesh body,
    /// one another kernel holds): only these are drawn from their mesh.
    pub fn draws_own_triangles(&self) -> bool {
        draws_own_triangles(self.drawing_source().0)
    }

    /// The body a drawing mesh is made of and its sampled cells: a placed copy's definition's.
    fn drawing_source(&self) -> (&Body, &SampledCells) {
        match self.mesh_placement.as_deref() {
            Some(placed) => (&placed.body, &placed.sampled),
            None => (&self.body, &self.sampled),
        }
    }

    /// `source`, a drawing mesh of [`ModelBody::drawing_source`], in this body's place.
    fn placed_drawing(&self, source: &Arc<Mesh>) -> Arc<Mesh> {
        match self.mesh_placement.as_deref() {
            Some(placed) => Arc::new(placed.moved(source)),
            None => Arc::clone(source),
        }
    }

    /// [`ModelBody::sampled_display_at`] given at most `budget` to be made (behaviour decision
    /// 37): made on a worker thread of its own, and kept as `sampled_display_at` keeps it when it
    /// is made in time. Past the budget the work is left to end on its own and kept when it does
    /// (PF5448, [`late_sampled_changed`]), asked to stop at [`SAMPLED_LATE_LIMIT`];
    /// the body is not drawn till then, and never from its proved display. While
    /// [`MAX_ABANDONED`] such workers still run, no other is started ([`SampledWithin::Busy`]):
    /// threads stuck in one body's sampled display cannot grow without bound. The browser build,
    /// which cannot start a thread, makes it in place with no budget.
    pub fn sampled_display_within(&self, q: crate::display_quality::DisplayQuality, budget: std::time::Duration) -> SampledWithin {
        if self.mesh_placement.is_some() {
            return SampledWithin::None;
        }
        sampled_at(&self.body, &self.sampled, (&self.name, self.definition_name()), q, budget)
    }

    /// A mesh to draw this body's picture with (a design's thumbnail), never kept with it: its
    /// reference mesh if made; else its sampled display's mesh, the one made already or one made
    /// now (behaviour decision 20), moved for a placed copy. Only a picture may read it: it is not
    /// the mesh a decision reads ([`ModelBody::mesh`]). Made under the caller's stop: a stopped or
    /// refused sampled display gives `None`, and nothing stopped is kept.
    pub fn picture_mesh(&self, q: crate::display_quality::DisplayQuality) -> Option<Arc<Mesh>> {
        if let Some(mesh) = self.cached_mesh() {
            return Some(mesh);
        }
        let tolerance = |body: &Body| solidcraft_kernel::MeshTolerance { chord: q.chord(body.size()), angle: Some(q.angle()) };
        match self.mesh_placement.as_deref() {
            Some(placed) => {
                if let Some(mesh) = placed.mesh.get() {
                    return Some(Arc::new(placed.moved(mesh)));
                }
                let sampled = placed.body.sampled_display(&tolerance(&placed.body)).ok()?;
                Some(Arc::new(placed.moved(sampled.drawing_mesh())))
            }
            None => {
                if let Some(sampled) = self.sampled_display_made(q) {
                    return Some(Arc::clone(sampled.drawing_mesh()));
                }
                let sampled = self.body.sampled_display(&tolerance(&self.body)).ok()?;
                Some(Arc::clone(sampled.drawing_mesh()))
            }
        }
    }

    /// What the display plans made of this body left out, a line per face with no triangles
    /// ([`kernel::Body::display_holes`], scx PF2907): a placed copy's are its definition's, which
    /// is planned for it. Empty while what is drawn is whole; asking never plans it.
    pub fn display_holes(&self) -> Vec<String> {
        match self.mesh_placement.as_deref() {
            Some(placed) => placed.body.display_holes(),
            None => self.body.display_holes(),
        }
    }

    /// [`ModelBody::sampled_display_at`] if it is made already; asking never makes it.
    pub fn sampled_display_made(&self, q: crate::display_quality::DisplayQuality) -> Option<kernel::SampledDisplay> {
        kept_sampled(&self.sampled, q)
    }

    /// Whether the proved display a viewport draws this body from at `q` is made: the reference
    /// mesh, and the GPU plan (`plans`, a viewport drawing from plans) and the plan's mesh (with
    /// plans, or at a quality other than Normal), as `open_meshing::warm` makes them. Asking does
    /// not make them.
    pub fn proved_display_made(&self, q: crate::display_quality::DisplayQuality, plans: bool) -> bool {
        let mesh = match self.mesh_placement.as_deref() {
            Some(placed) => placed.mesh_made(),
            None => self.mesh.get().is_some(),
        };
        // A sampled display with no deferred face is proved throughout: it is drawn for good,
        // in place of the display plan and its mesh ([`ModelBody::sampled_display_final`]).
        let drawn_sampled = self.sampled_display_final(q);
        let plan = !plans || drawn_sampled || self.mesh_placement.is_some() || self.plan.get(q.index()).is_none_or(|cell| cell.get().is_some());
        let plan_mesh = (!plans && q == crate::display_quality::DisplayQuality::Normal) || drawn_sampled || self.plan_mesh_in_place_made(q);
        mesh && plan && plan_mesh
    }

    /// Whether this body's sampled display at `q` is made and defers no face's proof: every
    /// chord bound in it is proved, so a viewport keeps drawing it rather than make the display
    /// plan again under `Proofs::Prove` (behaviour decision 20). Picks still read the reference
    /// mesh ([`ModelBody::mesh`]).
    pub fn sampled_display_final(&self, q: crate::display_quality::DisplayQuality) -> bool {
        self.sampled_display_made(q).is_some_and(|s| s.deferred_faces() == 0)
    }
}

/// The display plan of a definition `body` at quality `q`, made once in `cell`: its sampled
/// display's plan (behaviour decision 42, made once in its cell of `sampled`, within
/// [`SAMPLED_BUDGET`]). Drawing never makes the proved plan (PF5448): a sampled display the kernel
/// refuses is asked for at the coarser qualities, coarsest last ([`sampled_or_coarser`]); one
/// refused at every quality leaves the body with no plan (`None`, logged), and the viewport keeps
/// the last picture it drew of it, or notes it as not drawn. One past its budget keeps nothing
/// either: the body is not drawn till it ends, and a later ask plans it from the display it made
/// ([`late`]). While [`MAX_ABANDONED`] sampled displays past their budget still run nothing is
/// kept, so a later ask tries again. Only a body that draws its own triangles ([`draws_own_triangles`]: a mesh body,
/// one another kernel holds) is planned from what it has.
pub(super) fn definition_plan(
    body: &Body,
    sampled: &SampledCells,
    cell: &OnceLock<Option<Arc<TessPlan>>>,
    q: crate::display_quality::DisplayQuality,
    name: &str,
) -> Option<Arc<TessPlan>> {
    if let Some(plan) = cell.get() {
        return plan.clone();
    }
    let plan = if draws_own_triangles(body) {
        // Shared: an imported part keeps the plan its import's check made at Normal quality
        // ([`solidcraft_kernel::Body::keeping_plans`]), which this takes rather than planning
        // again.
        match body.mesh_plan_shared(&solidcraft_kernel::MeshTolerance { chord: q.chord(body.size()), angle: Some(q.angle()) }) {
            Ok(plan) => Some(plan),
            Err(e) => {
                log::debug!("{name}: no display plan ({e})");
                None
            }
        }
    } else {
        return sampled_plan(cell, name, q, |level| sampled_at(body, sampled, (name, name), level, SAMPLED_BUDGET));
    };
    cell.get_or_init(|| plan).clone()
}

/// The sampled display's plan at `q` (else at a coarser quality, [`sampled_or_coarser`]), made
/// by `make` and kept in `cell` once there is an outcome: made, or refused at every quality.
/// One past its budget or put off ([`SampledWithin::Busy`]), at `q` or a coarser quality, keeps
/// nothing: a later ask tries again (PF5448).
pub(super) fn sampled_plan(
    cell: &OnceLock<Option<Arc<TessPlan>>>,
    name: &str,
    q: crate::display_quality::DisplayQuality,
    make: impl Fn(crate::display_quality::DisplayQuality) -> SampledWithin,
) -> Option<Arc<TessPlan>> {
    if let Some(plan) = cell.get() {
        return plan.clone();
    }
    let plan = match make(q) {
        SampledWithin::Made(made) => Some(Arc::clone(made.drawing_plan())),
        // Not tried: nothing kept, so a later ask tries it. Past its budget (logged when it
        // was left): nothing kept either, so a later ask plans it from the display once it
        // ends; till then it is not drawn, and its proved display is not made for drawing.
        SampledWithin::Busy | SampledWithin::OverBudget => return None,
        SampledWithin::None => match sampled_or_coarser(name, q, &make) {
            Ok(made) => Some(Arc::clone(made.drawing_plan())),
            // Not made yet at a coarser quality: nothing kept, so a later ask tries again.
            Err(why @ NotSampled::Pending(_)) => {
                log::debug!("{name}: not drawn yet: {why}");
                return None;
            }
            Err(why) => {
                log::warn!("{name}: not drawn: {why}");
                None
            }
        },
    };
    cell.get_or_init(|| plan).clone()
}

/// Whether `body` draws its own triangles rather than a sampled display: a mesh body (its
/// triangles are the data), or one another kernel holds and draws. The kernel has no sampled
/// display for these ([`kernel::Body::sampled_display`]); a display copy of another body has
/// its original's, moved (PF5448).
pub(super) fn draws_own_triangles(body: &Body) -> bool {
    body.is_mesh() || body.held_elsewhere()
}

/// The sampled display of a B-rep `body` at quality `q`, else at each coarser quality in turn
/// (PF5448: a body the kernel samples at no quality is not drawn, and never drawn proved in its
/// place). `make` makes (or finds) it at a quality, in that quality's cell of `cells`.
pub(super) fn sampled_or_coarser(
    name: &str,
    q: crate::display_quality::DisplayQuality,
    make: impl Fn(crate::display_quality::DisplayQuality) -> SampledWithin,
) -> Result<kernel::SampledDisplay, NotSampled> {
    let coarser = crate::display_quality::DisplayQuality::ALL[..q.index()].iter().rev();
    for &level in std::iter::once(&q).chain(coarser) {
        match make(level) {
            SampledWithin::Made(made) => {
                if level != q {
                    log::info!("{name}: drawn from its sampled display at {level:?} quality: at {q:?} it was not made");
                }
                return Ok(made);
            }
            SampledWithin::None => {}
            SampledWithin::OverBudget => return Err(NotSampled::Pending(format!("its sampled display at {level:?} quality took past its budget"))),
            SampledWithin::Busy => {
                return Err(NotSampled::Pending(format!("its sampled display at {level:?} quality waits for others past their budget")));
            }
        }
    }
    Err(NotSampled::Refused)
}

/// Why [`sampled_or_coarser`] has no sampled display: refused at every quality (an outcome,
/// kept), or not made yet at one (past its budget, or put off): kept nowhere, so a later ask
/// tries again (PF5448).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum NotSampled {
    Refused,
    Pending(String),
}

impl std::fmt::Display for NotSampled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotSampled::Refused => f.write_str("its sampled display was not made"),
            NotSampled::Pending(why) => f.write_str(why),
        }
    }
}

/// The sampled display's mesh when `plan` is that display's plan ([`definition_plan`]); `None`
/// for a proved plan.
pub(super) fn sampled_plan_mesh(sampled: &SampledCells, plan: &Arc<TessPlan>) -> Option<Arc<Mesh>> {
    // Searched at every quality: a plan drawn at `q` may be a coarser quality's sampled display
    // ([`definition_plan`]).
    // One made past its budget too ([`late`]).
    let made = crate::display_quality::DisplayQuality::ALL
        .iter()
        .filter_map(|&q| kept_sampled(sampled, q))
        .find(|made| Arc::ptr_eq(made.drawing_plan(), plan))?;
    Some(Arc::clone(made.drawing_mesh()))
}

/// The mesh of `plan`, `body`'s display plan at quality `q`: its sampled display's mesh when it
/// is that display's plan, else the plan evaluated.
pub(super) fn plan_mesh_of(body: &Body, sampled: &SampledCells, plan: &Arc<TessPlan>) -> Option<Arc<Mesh>> {
    sampled_plan_mesh(sampled, plan).or_else(|| body.mesh_of(plan).ok().map(Arc::new))
}

/// The reference mesh of a definition `body` at `tolerance`, made once in `mesh`: proved, as the
/// model reads it (holes finding their surface, picks naming their face, sketch planes). It is
/// not drawn (behaviour decision 42: the display is the sampled display).
pub(super) fn reference_mesh(body: &Body, mesh: &OnceLock<Arc<Mesh>>, tolerance: f64) -> Arc<Mesh> {
    mesh.get_or_init(|| {
        let mut mesh = body.mesh(&solidcraft_kernel::MeshTolerance { chord: tolerance, angle: Some(kernel::DISPLAY_ANGLE) }).unwrap_or_default();
        if let Some((positions, triangles)) = body.triangle_mesh() {
            mesh.edges = mesh_outlines(positions, triangles, body.fan_diagonals().unwrap_or_default());
            mesh.display_only_edges = true;
        }
        Arc::new(mesh)
    })
    .clone()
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
    measured: Arc<OnceLock<(Body, kernel::BodyMeasure)>>,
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
        let definition = match self.measured.get() {
            Some((measured, m)) if measured.same(&self.source) => m.clone(),
            _ => {
                #[cfg(test)]
                super::cost_tests::count(|c| c.measures += 1);
                // Measured for its placements only: a kernel form the definition did not hold
                // before is let go again (the measure stays on its record), so placing a body
                // keeps no form of the definition that measuring the placement itself would not
                // have kept. The definition's body can be shared with another session opened from
                // the same records, which must not find a form there (#27248).
                match kernel::measure(&self.source) {
                    Ok(m) => {
                        let _ = self.measured.set((self.source.clone(), m.clone()));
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
    use solidcraft_math::det::DetMath;
    use solidcraft_values::{Plane, Vec2};

    use super::*;
    use crate::scx_values::{sp, sv};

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
    /// when it was set up, handed to scx (an scx box) only if asked.
    #[derive(Debug)]
    struct HeldBox {
        /// The scx box it hands over, through scx's own neutral model.
        solid: Body,
        mesh: kernel::api::HeldMesh,
        bounds: [[f64; 3]; 2],
        counts: (usize, usize),
    }

    impl kernel::api::HeldBody for HeldBox {
        fn backend(&self) -> kernel::api::BackendId {
            kernel::api::BackendId("held box")
        }
        fn to_neutral(&self) -> Option<Result<kernel::api::NeutralBody, kernel::api::BackendError>> {
            self.solid.held_body()?.to_neutral()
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
            Some(Ok(self.mesh.clone()))
        }
    }

    /// A body [`HeldBox`] holds: an scx box's triangles and body, taken once here.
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
        Body::held(Arc::new(HeldBox { solid: solid.clone(), mesh, bounds: [[0.0; 3], p(hi)], counts }))
    }

    /// A body another kernel holds is drawn and picked as a window draws and picks a body: its
    /// display mesh (no display plan, so drawn from that mesh), its box and tolerance, whether
    /// it is closed, and a face and an edge under the pointer. Its kernel answers each, so it
    /// is never handed to scx.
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
        assert!(body.body.taken().is_none(), "drawn and picked without handing the body to scx");
        // Its face is scx's face of that number, when the body is handed over later.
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
            let local = own.mesh();
            for (m, plan) in [a, b].iter().zip(&plans) {
                assert!(!Arc::ptr_eq(plan, &own));
                let moved = plan.mesh();
                assert_eq!(moved.triangles, local.triangles);
                for (p, q) in local.positions.iter().zip(&moved.positions) {
                    assert!(crate::apply_point(m, sp(*p)).dist(sp(*q)) < 1e-9, "{p:?} -> {q:?}");
                }
                for (n, k) in local.normals.iter().flatten().zip(moved.normals.iter().flatten()) {
                    assert!(crate::apply_vector(m, sv(*n)).dist(sv(*k)) < 1e-9);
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

    /// Behaviour decision 42 (replacing decision 20's upgrade): a body's display is its sampled
    /// display. Its display plan and the plan's mesh at every quality, Normal included and
    /// whether or not the reference mesh is made first, and every refinement step are the sampled
    /// display's, made under `Proofs::Defer`, and no plan of the body is made proved for them.
    /// The reference mesh the model and picks read stays proved, made only when asked for, and is
    /// never what is drawn. A placed copy is drawn from its definition's sampled display, moved.
    #[test]
    fn a_bodys_display_is_its_sampled_display_and_nothing_is_proved_for_it() {
        let _room = room();
        let q = crate::display_quality::DisplayQuality::Normal;
        let body = ModelBody::new("Ball".into(), kernel::sphere(Vec3::ZERO, 6.).unwrap(), 1);
        assert!(body.sampled_display_made(q).is_none(), "asking does not make it");
        let copy = body.clone();
        let plan = body.display_plan_at(q).unwrap();
        let sampled = copy.sampled_display_made(q).expect("the display plan made it, in the cell the copies share");
        assert!(Arc::ptr_eq(&plan, sampled.drawing_plan()), "the display plan is the sampled display's");
        assert!(Arc::ptr_eq(&body.plan_mesh_at(q).unwrap(), sampled.drawing_mesh()), "and so is its mesh");
        let fine = crate::display_quality::DisplayQuality::Fine;
        let fine_plan = body.display_plan_at(fine).unwrap();
        assert!(Arc::ptr_eq(&fine_plan, body.sampled_display_made(fine).unwrap().drawing_plan()), "at every quality");
        assert!(Arc::ptr_eq(&body.plan_mesh_at(fine).unwrap(), body.sampled_display_made(fine).unwrap().drawing_mesh()));
        for k in 1..=2 {
            let (_, refined) = body.refined_source(q, k).expect("a refinement");
            let t = kernel::MeshTolerance { chord: q.refined_chord(body.body.size(), k), angle: Some(q.refined_angle(k)) };
            let fresh = body.body.sampled_display(&t).unwrap();
            assert_eq!(
                (&refined.positions, &refined.triangles),
                (&fresh.drawing_mesh().positions, &fresh.drawing_mesh().triangles),
                "step {k} is the sampled display there"
            );
        }
        assert_eq!(body.body.display_plans_made().0, 0, "no plan of the body was proved for its display");
        // The reference mesh, for the model and picks, is proved and is not drawn.
        let reference = body.mesh();
        assert_eq!(body.body.display_plans_made().0, 1, "the reference mesh is proved");
        assert!(!Arc::ptr_eq(&reference, sampled.drawing_mesh()));
        let later = ModelBody::new("Later".into(), kernel::sphere(Vec3::ZERO, 6.).unwrap(), 1);
        let _ = later.mesh();
        assert!(
            Arc::ptr_eq(&later.plan_mesh_at(q).unwrap(), later.sampled_display_made(q).unwrap().drawing_mesh()),
            "made after the reference mesh, still sampled"
        );
        let placed = {
            let m = crate::rigid(Vec3::new(20., 0., 0.), Vec3::ZERO, Vec3::Z, 0.0);
            let mut p = ModelBody::new("Copy".into(), body.body.clone(), 1);
            p.mesh_placement = Some(Arc::new(PlacedMesh::new(&body, &m).unwrap()));
            p
        };
        assert!(placed.sampled_display_at(q).is_none(), "a placed copy has no sampled display of its own");
        let moved = placed.plan_mesh_at(q).unwrap();
        assert_eq!(moved.triangles, sampled.drawing_mesh().triangles, "it is drawn from its definition's, moved");
        assert!(placed.display_plan_at(q).is_some() && placed.refined_source(q, 1).is_some());
        assert_eq!(body.body.display_plans_made().0, 1, "nothing more proved");
    }

    /// Behaviour decision 37: a sampled display made in its budget is kept as one made without
    /// a budget; one past it is left running, and while [`MAX_ABANDONED`] are left running no
    /// other is started, so threads stuck in it are bounded. PF5448: one left running is kept
    /// when it ends, and the body is drawn from it.
    #[test]
    fn a_sampled_display_past_its_budget_is_left_and_the_left_ones_are_bounded() {
        let _room = room();
        let q = crate::display_quality::current();
        let budget = std::time::Duration::from_millis(50);
        let quick = ModelBody::new("Quick".into(), kernel::sphere(Vec3::ZERO, 6.).unwrap(), 1);
        assert!(matches!(quick.sampled_display_within(q, std::time::Duration::from_secs(120)), SampledWithin::Made(_)));
        assert!(quick.sampled_display_made(q).is_some(), "kept");
        let stuck: Vec<ModelBody> =
            (0..=MAX_ABANDONED).map(|i| ModelBody::new(format!("Stuck{i}"), kernel::sphere(Vec3::ZERO, 6.).unwrap(), 1)).collect();
        let held: Vec<_> = stuck.iter().map(hold_sampled_display_for_tests).collect();
        let before = abandoned_sampled_displays();
        let outcomes: Vec<_> = stuck.iter().map(|b| b.sampled_display_within(q, budget)).collect();
        let left = outcomes.iter().filter(|o| matches!(o, SampledWithin::OverBudget)).count();
        assert_eq!(left, MAX_ABANDONED - before.min(MAX_ABANDONED), "{outcomes:?}");
        assert!(matches!(outcomes.last(), Some(SampledWithin::Busy)), "none started past the limit: {outcomes:?}");
        assert_eq!(abandoned_sampled_displays(), MAX_ABANDONED);
        // A body past its budget has none from then on, and asked again it answers at once
        // rather than wait out another budget. It is not drawn: drawing never makes its proved
        // plan in its place (PF5448).
        for (b, outcome) in stuck.iter().zip(&outcomes) {
            if matches!(outcome, SampledWithin::OverBudget) {
                let began = std::time::Instant::now();
                assert!(matches!(b.sampled_display_within(q, std::time::Duration::from_secs(120)), SampledWithin::OverBudget));
                assert!(began.elapsed() < std::time::Duration::from_secs(60), "answered without waiting");
                assert!(b.display_plan_at(q).is_none(), "no plan: not drawn");
                assert!(b.not_drawn(q) && b.drawing_mesh_made(q).is_none(), "noted as not drawn");
                assert_eq!(b.body.display_plans_made().0, 0, "nothing proved for drawing");
            }
        }
        // One not started while MAX_ABANDONED ran kept nothing: asked again, it is made.
        let busy = stuck.last().unwrap();
        assert!(busy.sampled_display_made(q).is_none() && !busy.not_drawn(q), "nothing kept for the one not tried");
        drop(held);
        let began = std::time::Instant::now();
        while abandoned_sampled_displays() > before {
            assert!(began.elapsed().as_secs() < 60, "the left workers end once let go");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // PF5448: one left past its budget is kept when it ends, and drawn from then on: its
        // plan and mesh are its sampled display's, and nothing is proved for it.
        for (b, outcome) in stuck.iter().zip(&outcomes) {
            if matches!(outcome, SampledWithin::OverBudget) {
                let made = b.sampled_display_made(q).expect("made late, kept");
                assert!(matches!(b.sampled_display_within(q, budget), SampledWithin::Made(_)), "answers as made");
                assert!(Arc::ptr_eq(&b.display_plan_at(q).expect("planned once it ended"), made.drawing_plan()));
                assert!(Arc::ptr_eq(&b.drawing_mesh_made(q).expect("drawn"), made.drawing_mesh()));
                assert!(!b.not_drawn(q));
                assert_eq!(b.body.display_plans_made().0, 0, "nothing proved for drawing");
            }
        }
        assert!(busy.display_plan_at(q).is_some(), "tried once the others ended");
        assert_eq!(busy.body.display_plans_made().0, 0, "from its sampled display");
    }

    /// Behaviour decision 45 (scx PF3866: a proved plan at a fine refinement never returned): a
    /// refinement whose sampled display takes past its budget is `None`, so the viewport keeps
    /// the coarser display it draws, and no plan of the body is ever made proved for it. That
    /// step and the finer ones are not tried again while the body is unchanged, the coarser steps
    /// still are, and a changed body is refined again. A body's first display past its budget is
    /// still drawn from its proved plan (decisions 37 and 42).
    #[test]
    fn a_refinement_past_its_budget_keeps_the_coarser_display_and_proves_nothing() {
        let _room = room();
        let q = crate::display_quality::DisplayQuality::Normal;
        let budget = std::time::Duration::from_millis(50);
        let generous = std::time::Duration::from_secs(120);
        let before = abandoned_sampled_displays();
        let let_go = || {
            let began = std::time::Instant::now();
            while abandoned_sampled_displays() > before {
                assert!(began.elapsed().as_secs() < 60, "the left worker ends once let go");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };
        let body = ModelBody::new("Corner".into(), kernel::sphere(Vec3::ZERO, 6.).unwrap(), 1);
        let coarse = body.display_plan_at(q).unwrap();
        assert_eq!(body.body.display_plans_made(), (0, 1), "drawn from its sampled display");
        let held = hold_sampled_display_for_tests(&body);
        assert!(body.refined_within(q, 2, budget).is_none(), "past its budget: no refinement");
        drop(held);
        let_go();
        assert_eq!(body.body.display_plans_made().0, 0, "no proved plan was made in its place");
        let sampled_made = body.body.display_plans_made().1;
        for k in [2, 3] {
            let began = std::time::Instant::now();
            assert!(body.refined_within(q, k, generous).is_none(), "step {k} is not tried again");
            assert!(began.elapsed() < std::time::Duration::from_secs(10), "answered at once");
        }
        assert_eq!(body.body.display_plans_made(), (0, sampled_made), "nothing planned for them");
        assert!(Arc::ptr_eq(&body.display_plan_at(q).unwrap(), &coarse), "the coarser display stays");
        assert!(body.refined_within(q, 1, generous).is_some(), "a coarser step is still refined");
        assert_eq!(body.body.display_plans_made().0, 0, "sampled");
        // The body changed (an edit makes a new one): refined again.
        let changed = ModelBody::new("Corner".into(), kernel::sphere(Vec3::ZERO, 7.).unwrap(), 1);
        assert!(changed.refined_within(q, 2, generous).is_some(), "a changed body is refined again");
        assert_eq!(changed.body.display_plans_made(), (0, 1), "from its sampled display");
        // A first display past its budget is not drawn while it runs, and never drawn proved; it
        // is kept once it ends and drawn from then on (PF5448).
        let first = ModelBody::new("First".into(), kernel::sphere(Vec3::ZERO, 5.).unwrap(), 1);
        let held = hold_sampled_display_for_tests(&first);
        assert!(matches!(first.sampled_display_within(q, budget), SampledWithin::OverBudget));
        assert!(first.display_plan_at(q).is_none() && first.not_drawn(q), "not drawn while it runs");
        drop(held);
        let_go();
        let late = first.sampled_display_made(q).expect("kept once it ended");
        assert!(Arc::ptr_eq(&first.display_plan_at(q).expect("drawn"), late.drawing_plan()) && !first.not_drawn(q));
        assert_eq!(first.body.display_plans_made().0, 0, "nothing proved for drawing");
    }

    /// PF5448: a display copy (the kernel's copy of a part that shows the part's display, as a
    /// STEP import's repeated parts are) is drawn from the part's sampled display, moved, never
    /// from its proved mesh, which it drew before.
    #[test]
    fn a_display_copy_is_drawn_from_its_parts_sampled_display_moved() {
        let q = crate::display_quality::DisplayQuality::Normal;
        let part = kernel::sphere(Vec3::ZERO, 6.).unwrap();
        let share = kernel::DisplayShare::new(part.clone());
        let at = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [30., 0., 0., 1.]];
        let copy = kernel::transform(&part, Vec3::new(30., 0., 0.), Vec3::ZERO, Vec3::Z, 0.0).unwrap().with_display_share(&share, at);
        let body = ModelBody::new("Copy".into(), copy, 1);
        assert!(!body.draws_own_triangles(), "it has a sampled display");
        let drawn = body.drawing_mesh_at(q).expect("drawn");
        let t = kernel::MeshTolerance { chord: q.chord(part.size()), angle: Some(q.angle()) };
        let of_part = part.sampled_display(&t).unwrap();
        assert_eq!(drawn.triangles, of_part.drawing_mesh().triangles, "the part's triangles");
        for (p, d) in of_part.drawing_mesh().positions.iter().zip(&drawn.positions) {
            assert!((*p + Vec3::new(30., 0., 0.)).dist(*d) < 1e-9, "moved: {p:?} -> {d:?}");
        }
        assert!(body.display_plan_at(q).is_some(), "planned from it");
        assert_eq!(body.body.display_plans_made().0, 0, "nothing proved for drawing");
    }

    /// PF5448: a rigidly placed copy is drawn from its definition's sampled display, moved (the
    /// preview drew it from its proved reference mesh), and drawing it makes nothing proved.
    #[test]
    fn a_placed_copy_is_drawn_from_its_definitions_sampled_display_moved() {
        use crate::display_quality::DisplayQuality;
        let q = DisplayQuality::Normal;
        let source = ModelBody::new("Part".into(), kernel::cylinder(Vec3::ZERO, Vec3::Z, 2., 8.).unwrap(), 1);
        let m = crate::rigid(Vec3::new(10., 20., 30.), Vec3::ZERO, Vec3::Z, 0.7);
        let mut copy = ModelBody::new("Copy".into(), kernel::transform_matrix(&source.body, m).unwrap(), 1);
        copy.mesh_placement = Some(Arc::new(PlacedMesh::new(&source, &m).unwrap()));
        assert!(copy.drawing_mesh_made(q).is_none(), "nothing made by asking");
        let drawn = copy.drawing_mesh_at(q).unwrap();
        let sampled = source.sampled_display_made(q).expect("made in the definition's cell, once for every copy");
        let own = sampled.drawing_mesh();
        assert_eq!(drawn.triangles, own.triangles, "its definition's triangles");
        assert_eq!(drawn.positions.len(), own.positions.len());
        for (a, b) in own.positions.iter().zip(&drawn.positions) {
            assert!(crate::apply_point(&m, *a).dist(*b) < 1e-9, "moved by the placement");
        }
        assert_eq!(copy.drawing_mesh_made(q).unwrap().triangles, drawn.triangles, "found made");
        let placed = copy.mesh_placement.as_deref().unwrap();
        assert!(!placed.mesh_made() && copy.cached_mesh().is_none(), "no reference mesh made");
        assert_eq!(source.body.display_plans_made().0, 0, "nothing proved");
        assert!(!copy.not_drawn(q));
    }

    /// PF5448: a sampled display not made at a quality is asked for at each coarser one in turn,
    /// coarsest last, and the first made is drawn; one past its budget, or none made at any, is
    /// not drawn, with why.
    #[test]
    fn a_refused_sampled_display_is_asked_for_coarser() {
        use crate::display_quality::DisplayQuality;
        let made = kernel::sphere(Vec3::ZERO, 3.).unwrap().sampled_display(&kernel::MeshTolerance { chord: 0.05, angle: None }).unwrap();
        let asked = std::sync::Mutex::new(Vec::new());
        let only_coarse = |level: DisplayQuality| {
            asked.lock().unwrap().push(level);
            if level == DisplayQuality::Coarse { SampledWithin::Made(made.clone()) } else { SampledWithin::None }
        };
        let got = sampled_or_coarser("Ball", DisplayQuality::Fine, only_coarse).unwrap();
        assert!(Arc::ptr_eq(got.drawing_mesh(), made.drawing_mesh()));
        assert_eq!(*asked.lock().unwrap(), [DisplayQuality::Fine, DisplayQuality::Normal, DisplayQuality::Coarse]);
        assert_eq!(sampled_or_coarser("Ball", DisplayQuality::Ultra, |_| SampledWithin::None).unwrap_err(), NotSampled::Refused);
        let over = sampled_or_coarser("Ball", DisplayQuality::Normal, |_| SampledWithin::OverBudget).unwrap_err();
        assert!(matches!(&over, NotSampled::Pending(why) if why.contains("budget")), "{over}");
    }

    /// The tests that fill the room for sampled displays past their budget ([`MAX_ABANDONED`]),
    /// or need it free, run one at a time.
    static ROOM: std::sync::Mutex<()> = std::sync::Mutex::new(());
    fn room() -> std::sync::MutexGuard<'static, ()> {
        ROOM.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// PF5448 (t2's probe 1): a sampled display refused at Fine and put off at Normal
    /// ([`SampledWithin::Busy`]) keeps no plan; once there is room and Normal is made, the same
    /// cell has the plan. A refusal at every quality is an outcome, and kept.
    #[test]
    fn a_plan_put_off_at_a_coarser_quality_is_kept_nowhere_and_made_once_there_is_room() {
        use crate::display_quality::DisplayQuality;
        let made = kernel::sphere(Vec3::ZERO, 3.).unwrap().sampled_display(&kernel::MeshTolerance { chord: 0.05, angle: None }).unwrap();
        let room = std::sync::atomic::AtomicBool::new(false);
        let probe = |level: DisplayQuality| match level {
            DisplayQuality::Normal if room.load(std::sync::atomic::Ordering::Acquire) => SampledWithin::Made(made.clone()),
            DisplayQuality::Normal => SampledWithin::Busy,
            _ => SampledWithin::None,
        };
        let cell = OnceLock::new();
        assert!(sampled_plan(&cell, "Ball", DisplayQuality::Fine, probe).is_none(), "no plan while put off");
        assert!(cell.get().is_none(), "nothing kept: {:?}", cell.get().map(Option::is_some));
        room.store(true, std::sync::atomic::Ordering::Release);
        let plan = sampled_plan(&cell, "Ball", DisplayQuality::Fine, probe).expect("made once there is room");
        assert!(Arc::ptr_eq(&plan, made.drawing_plan()), "the Normal display's plan");
        assert!(cell.get().is_some_and(Option::is_some), "kept");
        // Past its budget at a coarser quality: nothing kept either.
        let over = |level: DisplayQuality| if level == DisplayQuality::Normal { SampledWithin::OverBudget } else { SampledWithin::None };
        let cell = OnceLock::new();
        assert!(sampled_plan(&cell, "Ball", DisplayQuality::Fine, over).is_none() && cell.get().is_none());
        let refused = OnceLock::new();
        assert!(sampled_plan(&refused, "Ball", DisplayQuality::Fine, |_| SampledWithin::None).is_none());
        assert!(refused.get().is_some_and(Option::is_none), "refused at every quality: kept");
    }

    /// PF5448 (t2's probe 1, through the outer API): while [`MAX_ABANDONED`] sampled displays
    /// past their budget run, an ordinary body and a placed copy asked for their plan get none,
    /// and keep nothing in their plan, plan-mesh or sampled cells; once those end
    /// ([`late_sampled_changed`] moves) both are planned from their sampled displays.
    #[test]
    fn a_body_and_a_placed_copy_put_off_are_planned_once_there_is_room() {
        let _room = room();
        use crate::display_quality::DisplayQuality;
        let q = DisplayQuality::Normal;
        let budget = std::time::Duration::from_millis(50);
        let plain = ModelBody::new("Plain".into(), kernel::sphere(Vec3::ZERO, 5.).unwrap(), 1);
        let source = ModelBody::new("Part".into(), kernel::cylinder(Vec3::ZERO, Vec3::Z, 2., 8.).unwrap(), 1);
        let m = crate::rigid(Vec3::new(10., 20., 30.), Vec3::ZERO, Vec3::Z, 0.7);
        let mut copy = ModelBody::new("Copy".into(), kernel::transform_matrix(&source.body, m).unwrap(), 1);
        copy.mesh_placement = Some(Arc::new(PlacedMesh::new(&source, &m).unwrap()));
        let stuck: Vec<ModelBody> =
            (0..MAX_ABANDONED).map(|i| ModelBody::new(format!("Full{i}"), kernel::sphere(Vec3::ZERO, 6.).unwrap(), 1)).collect();
        let held: Vec<_> = stuck.iter().map(hold_sampled_display_for_tests).collect();
        for b in &stuck {
            let _ = b.sampled_display_within(q, budget);
        }
        assert!(abandoned_sampled_displays() >= MAX_ABANDONED);
        let changed = late_sampled_changed();
        assert!(plain.display_plan_at(q).is_none() && plain.plan_mesh_at(q).is_none(), "put off: none now");
        assert!(copy.display_plan_at(q).is_none() && copy.plan_mesh_in_place_at(q).is_none(), "put off: none now");
        assert!(plain.plan[q.index()].get().is_none() && plain.plan_mesh[q.index()].get().is_none(), "nothing kept");
        assert!(plain.sampled[q.index()].get().is_none());
        assert!(copy.plan[q.index()].get().is_none() && source.plan[q.index()].get().is_none() && source.sampled[q.index()].get().is_none());
        assert!(!copy.plan_mesh_in_place_made(q), "nothing kept for the copy's definition");
        drop(held);
        let began = std::time::Instant::now();
        while abandoned_sampled_displays() >= MAX_ABANDONED {
            assert!(began.elapsed().as_secs() < 60, "the held ones end once let go");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(late_sampled_changed() > changed, "a viewport builds its scene again");
        let plan = plain.display_plan_at(q).expect("planned once there is room");
        assert!(Arc::ptr_eq(&plan, plain.sampled_display_made(q).unwrap().drawing_plan()), "from its sampled display");
        assert!(copy.display_plan_at(q).is_some() && copy.plan_mesh_in_place_at(q).is_some(), "the copy too");
        assert_eq!((plain.body.display_plans_made().0, source.body.display_plans_made().0), (0, 0), "nothing proved");
    }

    /// PF5448: a sampled cell left empty by a try put off inside the worker's own room check
    /// ([`Late::Busy`]) is never read as refused: the next ask makes it.
    #[test]
    fn a_sampled_cell_left_empty_by_a_put_off_try_is_made_at_the_next_ask() {
        let _room = room();
        let q = crate::display_quality::DisplayQuality::Normal;
        let body = ModelBody::new("Late".into(), kernel::sphere(Vec3::ZERO, 4.).unwrap(), 1);
        body.sampled[q.index()].set(None).unwrap();
        late_note(&Arc::downgrade(&body.sampled), q.index(), Late::Busy);
        let began = std::time::Instant::now();
        let made = loop {
            match body.sampled_display_within(q, std::time::Duration::from_secs(120)) {
                SampledWithin::Made(made) => break made,
                SampledWithin::Busy => {
                    assert!(began.elapsed().as_secs() < 60, "room comes once others end");
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                other => panic!("made at the next ask with room: {other:?}"),
            }
        };
        assert!(Arc::ptr_eq(body.sampled_display_made(q).unwrap().drawing_plan(), made.drawing_plan()), "kept");
        assert!(Arc::ptr_eq(&body.display_plan_at(q).unwrap(), made.drawing_plan()));
    }

    /// PF5448 (t2: a timeout then a preview ask): a preview's ask for a body whose sampled
    /// display is past its budget and still running answers at once, not drawn, and sets off no
    /// coarser display; once the late one ends the preview draws it.
    #[test]
    fn a_preview_ask_after_a_timeout_starts_no_coarser_work() {
        let _room = room();
        use crate::display_quality::DisplayQuality;
        let q = DisplayQuality::Fine;
        let body = ModelBody::new("Slow".into(), kernel::sphere(Vec3::ZERO, 6.).unwrap(), 1);
        let held = hold_sampled_display_for_tests(&body);
        let began = std::time::Instant::now();
        let outcome = loop {
            match body.sampled_display_within(q, std::time::Duration::from_millis(50)) {
                SampledWithin::Busy => {
                    assert!(began.elapsed().as_secs() < 60, "room comes once others end");
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                other => break other,
            }
        };
        assert!(matches!(outcome, SampledWithin::OverBudget), "{outcome:?}");
        let asked = std::time::Instant::now();
        let why = body.drawing_mesh_at(q).expect_err("not drawn while it runs");
        assert!(why.contains("budget"), "{why}");
        assert!(asked.elapsed() < std::time::Duration::from_secs(5), "answered at once");
        for coarser in [DisplayQuality::Coarse, DisplayQuality::Normal] {
            assert!(body.sampled[coarser.index()].get().is_none(), "nothing made at {coarser:?}");
        }
        drop(held);
        let began = std::time::Instant::now();
        while matches!(late(&body.sampled, q), Some(Late::Running)) {
            assert!(began.elapsed().as_secs() < 60, "the late one ends once let go");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let drawn = body.drawing_mesh_at(q).expect("drawn once it ends");
        assert!(Arc::ptr_eq(&drawn, body.sampled_display_made(q).unwrap().drawing_mesh()));
        assert!(body.sampled[DisplayQuality::Normal.index()].get().is_none(), "still nothing coarser");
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
