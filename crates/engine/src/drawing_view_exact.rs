//! A drawing view's exact lines (W07 V8, #5866): the shown bodies that `hlr` can draw from their
//! exact bodies, with their visibility worked out on the exact curves and surfaces (scx's hidden
//! lines, `scx_hlr`). The edges drawn, and whether each is a tangent edge, come from the caller
//! ([`Edges`]) by the view's one rule ([`mesh_lines::drawn_edges`]), so a view draws the same
//! edges either way; `hlr` decides only where each is seen.
//!
//! A body is drawn exact unless one of [`Fallback`]'s reasons holds; the caller draws the rest from
//! the mesh projection, which tests them against every shown body, as before. An edge of a body
//! drawn exact that `hlr` doesn't draw (a split between two faces of one surface) comes from the
//! mesh projection alone ([`Exact::split`]). Reference parts follow
//! the mesh projection's rule: their lines are tested against everything, and the model's see
//! through them unless the view says they hide it. So their lines come from a second `hlr` call
//! with them in the scene.
//!
//! A sheet's views share what they learn of the bodies ([`PreparedBodies`], #13218): which bodies
//! `hlr` can draw, and the hidden-line drawings of the scenes already drawn, which don't depend on
//! the view's scale or style.

use solidcraft_math::det::DetMath;
use std::cell::{OnceCell, RefCell};
use std::collections::BTreeMap;
use std::sync::Arc;

use scx_num::frame::Frame;
use scx_num::vector3d::{Point3 as XPoint3, Vec3 as XVec3};
use solidcraft_doc::ModelState;
use solidcraft_geom::drawing_view::ViewFrame;
use solidcraft_geom::prelude::*;
use solidcraft_geom::section::CurveAccuracy;
use solidcraft_geom::{Aabb2, EPS};
use solidcraft_kernel::hlr::{self, Drawing, HlrError, Omissions, SilhouetteCurve};
use solidcraft_values::{Plane, Seg2, Vec2, Vec3};

use super::ShownSet;
use super::lines::{
    CoveredEdge, LineRequest, Piece, Source, ViewLine, Visibility, continues, flatten_paper_arc, joined_sweep, on_arc, paper_arc_fits, within,
};
use crate::mesh_lines::{self, Index, KeptMeshes, Placed, Scene, Stage};

/// The edges the view draws of a body, in its edge order, and which of them are tangent edges.
pub(super) type Edges<'a> = dyn Fn(&Placed) -> (Vec<bool>, Vec<bool>) + Sync + 'a;

/// Why a shown body's lines come from the mesh instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fallback {
    /// A mesh body: it has no exact body to draw from.
    MeshBody,
    /// A face `hlr` doesn't draw exactly: a freeform face, or a span whose visibility waits on one.
    Unsupported,
    /// The body, or its edge numbers, couldn't be read for `hlr`.
    Unread,
    /// A body drawn from the mesh may stand in front of it, and `hlr` can't see that body.
    InFront,
    /// `hlr` refused the view as a whole (past its budget, say).
    Refused,
}

impl Fallback {
    /// What the reason is, for a message.
    pub fn name(self) -> &'static str {
        match self {
            Fallback::MeshBody => "mesh bodies",
            Fallback::Unsupported => "faces the exact lines can't draw",
            Fallback::Unread => "records that can't be read",
            Fallback::InFront => "a mesh body in front",
            Fallback::Refused => "more work than the exact lines allow",
        }
    }
}

/// The exact half of a view's lines.
pub(super) struct Exact {
    /// Per shown body, in the shown set's order: its lines, or why they come from the mesh.
    pub drawn: Vec<std::result::Result<Vec<ViewLine>, Fallback>>,
    /// The edges of bodies drawn exact that the view draws and `hlr` doesn't, by shown body and edge:
    /// splits between two faces of one surface (#2455). The caller draws them from the mesh.
    pub split: Vec<(usize, usize)>,
    /// Exact edges omitted under another stroke, for picks only.
    pub covered_edges: Vec<CoveredEdge>,
    /// Spans `hlr` finds lying on another span that draws the same place, left out (`Cover::Under`).
    pub covered: usize,
    /// Pieces whose visibility `hlr` couldn't tell, drawn as visible.
    pub uncertain: usize,
    /// Bodies this view prepared for `hlr` (not those drawn from the mesh whatever the view); an
    /// earlier view of the sheet had prepared the rest.
    pub prepared: usize,
    /// Scenes this view had `hlr` draw; it took the rest as `hlr` drew them before.
    pub scenes: usize,
    pub prepare_ms: f64,
    pub projection_ms: f64,
    pub occlusion_ms: f64,
}

/// One placement group's first body, and the edges the view draws of it and their tangent flags.
struct Group {
    /// The group's first body, by its index in the placed bodies.
    first: usize,
    drawn: Vec<bool>,
    tangent: Vec<bool>,
    /// The tangent edges a view hiding them leaves out of the drawing, so none covers a line on it.
    left_out: Vec<usize>,
}

/// What one shown set's views have learnt of its bodies for `hlr`: which bodies it can draw (each by
/// its index among the state's bodies and whether its views hide tangent edges), the meshes the last
/// view drew from, and the hidden-line drawings of the scenes drawn. A view of another model state
/// keeps its own and lends nothing.
#[derive(Default)]
pub struct PreparedBodies {
    state: Option<Arc<ModelState>>,
    /// Per body, by its index among the state's bodies and whether its views hide tangent edges:
    /// whether `hlr` can draw it, or why it can't whatever the view.
    bodies: BTreeMap<(usize, bool), std::result::Result<(), Fallback>>,
    /// The meshes the last view that drew bodies from the mesh drew them from, with what finds
    /// their lines whatever the view: a view that asks for the same ones draws from them.
    meshes: Option<(MeshesOf, Scene, Arc<Index>)>,
    /// The bodies' meshes, each kept on its own: a design change meshes only the bodies it changed.
    body_meshes: KeptMeshes,
    /// Model-only mesh views, oldest first. Like the index, these can go under sheet pressure.
    projections: Vec<Projection>,
    /// What `hlr` drew of scenes of these bodies, the latest last ([`FoundOf`]): a view that asks
    /// for a scene again, at another scale or in another style, draws from it.
    found: Vec<(FoundOf, Arc<Drawing>)>,
}

/// What a sheet keeps between drawings, by kind, in the order it lets go of them when it keeps too
/// much ([`PreparedBodies::shrink`]): what is quickest to make again for the bytes it holds goes first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeptKind {
    /// The mesh index and any intervals a view kept for another style.
    Index,
    /// The bodies' meshes.
    Meshes,
    /// The bodies prepared for `hlr`: preparing a section's cut bodies again takes longest.
    Prepared,
    /// What `hlr` drew of scenes: a scale change draws from it at once, and it is small.
    Found,
}

impl KeptKind {
    /// Every kind, in the order a sheet lets go of them.
    pub(crate) const ALL: [KeptKind; 4] = [KeptKind::Index, KeptKind::Meshes, KeptKind::Prepared, KeptKind::Found];
}

/// Which hidden-line drawing a view asks `hlr` for: the scene's bodies in its order (each by its
/// index among the state's bodies, the index of the body its geometry is from, and where it is
/// from that one, in bits), with their tangent edges left out or not, seen along the view's axes
/// (their bits). Neither the view's scale nor what it shows of the lines comes into it.
#[derive(Clone, PartialEq, Eq)]
struct FoundOf {
    bodies: Vec<(usize, usize, Vec<u64>)>,
    hides: bool,
    axes: [u64; 6],
}

/// The work one `hlr` call may do, in scx's units, unless the work over this thread sets less.
pub(super) const WORK_BUDGET: u64 = 1 << 30;

/// Which meshes a view's mesh projection draws from: the shown bodies, by their index among the
/// state's bodies and in the shown set's order, at a chord (model millimetres, its bits), with the
/// tangent edges drawn or not.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct MeshesOf {
    bodies: Arc<[MeshPlacement]>,
    chord: u64,
    tangent_edges: bool,
}

/// The same model can be drawn against another configuration's definitions, changing
/// which placements share a mesh. The scene and its projected intervals must agree.
#[derive(PartialEq, Eq)]
struct MeshPlacement {
    index: usize,
    group: usize,
    transform: [[u64; 4]; 4],
}

impl MeshesOf {
    pub(super) fn new(shown: &ShownSet, placed: &[Placed<'_>], chord: f64, tangent_edges: bool) -> Self {
        let bodies = shown
            .bodies
            .iter()
            .zip(placed)
            .map(|(body, p)| MeshPlacement { index: body.index, group: p.group, transform: p.transform.map(|row| row.map(f64::to_bits)) })
            .collect();
        Self { bodies, chord: chord.to_bits(), tangent_edges }
    }
}

/// A mesh view is tied to one immutable model state. Its ordered bodies, sampling,
/// orientation and all relative placements must match. Paper placement and the choice
/// of which owners to draw take effect only after the merge.
#[derive(PartialEq, Eq)]
pub(super) struct ProjectionOf {
    meshes: MeshesOf,
    basis: [[u64; 3]; 3],
}

impl ProjectionOf {
    pub(super) fn new(meshes: MeshesOf, basis: &solidcraft_values::Plane) -> Self {
        Self { meshes, basis: [basis.origin, basis.x, basis.y].map(|v| [v.x, v.y, v.z].map(f64::to_bits)) }
    }
}

/// What the sheet still needs once the meshes and their index have gone.
pub(super) struct Sources {
    pub tangent: Vec<Vec<bool>>,
    pub shared_meshes: usize,
    pub triangles: usize,
}

pub(super) struct Projection {
    pub of: ProjectionOf,
    pub intervals: mesh_lines::Intervals,
    pub sources: Arc<Sources>,
}

impl Projection {
    fn bytes(&self) -> usize {
        let tangent = &self.sources.tangent;
        let rows = tangent.capacity().saturating_mul(size_of::<Vec<bool>>());
        let bodies = std::mem::size_of_val(&*self.of.meshes.bodies).saturating_add(2 * size_of::<usize>());
        let sources = size_of::<Sources>() + 2 * size_of::<usize>();
        tangent.iter().map(Vec::capacity).chain([rows, bodies, sources, self.intervals.bytes()]).fold(0, usize::saturating_add)
    }
}

impl PreparedBodies {
    /// The lines `hlr` drew that are kept at most, over all the scenes kept: the oldest scene goes first.
    pub(crate) const KEPT_LINES: usize = 400_000;
    /// The heap retained for what is known of the bodies for `hlr` once no view waits
    /// ([`Self::rest`]). scx's hidden lines read the bodies themselves, so this is a flag per body
    /// and stays far below it; a section's caches are bounded by it all the same.
    pub(crate) const KEPT_BYTES: usize = 256 << 20;

    /// Whether these are, or can now become, the bodies of `state`.
    pub(super) fn serves(&mut self, state: &Arc<ModelState>) -> bool {
        Arc::ptr_eq(self.state.get_or_insert_with(|| state.clone()), state)
    }

    pub(super) fn projection(&self, of: &ProjectionOf) -> Option<&Projection> {
        self.projections.iter().find(|view| view.of == *of)
    }

    /// At most four views together, also charged to the sheet's overall limit.
    pub(super) fn keep_projection(&mut self, view: Projection) {
        const MAX_VIEWS: usize = 4;
        const MAX_BYTES: usize = 64 << 20;
        if view.bytes().saturating_add(MAX_VIEWS * size_of::<Projection>()) > MAX_BYTES {
            return;
        }
        if self.projections.len() == MAX_VIEWS {
            self.projections.remove(0);
        }
        self.projections.push(view);
        self.trim_projections(MAX_BYTES);
    }

    fn projection_bytes(&self) -> usize {
        let slots = self.projections.capacity().saturating_mul(size_of::<Projection>());
        self.projections.iter().map(Projection::bytes).fold(slots, usize::saturating_add)
    }

    fn trim_projections(&mut self, most: usize) {
        while !self.projections.is_empty() && self.projection_bytes() > most {
            self.projections.remove(0);
        }
        if self.projections.is_empty() {
            self.projections = Vec::new();
        }
    }

    /// The meshes `of` asks for and what finds their lines, as `make` makes them from the bodies'
    /// meshes kept so far: the last view's when it asked for the same ones of `state`, and kept for
    /// the next view. The meshing is the same for every view of one scale, and on freeform bodies it
    /// is most of a view's work (#25781).
    pub(super) fn meshes(
        &mut self,
        state: &Arc<ModelState>,
        of: MeshesOf,
        make: impl FnOnce(&mut KeptMeshes) -> crate::Result<(Scene, Index)>,
    ) -> crate::Result<(Scene, Arc<Index>)> {
        let serves = self.serves(state);
        if serves && let Some((_, scene, index)) = self.meshes.as_ref().filter(|(kept, ..)| *kept == of) {
            return Ok((scene.clone(), index.clone()));
        }
        let mut own = KeptMeshes::default();
        let (scene, index) = make(if serves { &mut self.body_meshes } else { &mut own })?;
        let index = Arc::new(index);
        if serves {
            self.meshes = Some((of, scene.clone(), index.clone()));
        }
        Ok((scene, index))
    }

    /// Lets go of what only a view still to draw is worth keeping for: the meshes. What stays serves
    /// the next view of this model state without asking `hlr` for a scene it drew: a view whose
    /// scale or style changes, or a view added to the sheet.
    pub fn rest(&mut self) {
        self.meshes = None;
    }

    /// The heap what is known of the bodies for `hlr` holds: a flag per body and tangent-edge
    /// choice, since scx's hidden lines read the bodies themselves and nothing is prepared for it.
    fn retained_body_bytes(&self) -> usize {
        self.bodies.len().saturating_mul(std::mem::size_of::<((usize, bool), std::result::Result<(), Fallback>)>())
    }

    /// The heap what is kept of `kind` holds once these rest.
    pub(crate) fn kept_bytes(&self, kind: KeptKind) -> usize {
        match kind {
            KeptKind::Index => self.body_meshes.index.bytes().saturating_add(self.projection_bytes()),
            KeptKind::Meshes => self.body_meshes.bytes(),
            KeptKind::Prepared => self.retained_body_bytes(),
            KeptKind::Found => self.found.iter().map(|(_, drawing)| found_bytes(drawing)).fold(0, usize::saturating_add),
        }
    }

    /// Lets go of what is kept of `kind` until it holds at most `most` bytes: the oldest meshes,
    /// indexes and scenes first, and what is known of the bodies all at once (a later view looks
    /// at them again).
    pub(crate) fn shrink(&mut self, kind: KeptKind, most: usize) {
        match kind {
            KeptKind::Index => {
                self.body_meshes.index.trim(most.saturating_sub(self.projection_bytes()));
                self.trim_projections(most.saturating_sub(self.body_meshes.index.bytes()));
            }
            KeptKind::Meshes => self.body_meshes.trim(most),
            KeptKind::Prepared => {
                if self.retained_body_bytes() > most {
                    self.bodies.clear();
                }
            }
            KeptKind::Found => {
                let mut bytes = self.kept_bytes(KeptKind::Found);
                while bytes > most && !self.found.is_empty() {
                    bytes = bytes.saturating_sub(found_bytes(&self.found.remove(0).1));
                }
            }
        }
    }

    /// Retained HLR work, counted across the section caches as well as within each one: the bytes
    /// known of the bodies and the lines of the scenes kept.
    pub(crate) fn retained_hlr(&self) -> (usize, usize) {
        let lines = self.found.iter().map(|(_, drawing)| drawing.lines.len()).fold(0, usize::saturating_add);
        (self.retained_body_bytes(), lines)
    }

    /// Keeps `drawing` as what `hlr` drew for `of`, within [`Self::KEPT_LINES`].
    fn keep_found(found: &mut Vec<(FoundOf, Arc<Drawing>)>, of: FoundOf, drawing: Arc<Drawing>) {
        found.retain(|(kept, _)| *kept != of);
        found.push((of, drawing));
        let mut lines = found.iter().map(|(_, d)| d.lines.len()).fold(0usize, usize::saturating_add);
        while lines > Self::KEPT_LINES && found.len() > 1 {
            lines -= found.remove(0).1.lines.len();
        }
    }

    /// Makes these the bodies of `state`, as far as they are: a design change, even one that
    /// moves no geometry, gives the model a new state. A body the new state holds unchanged (by its
    /// name, as the same display cell: the same geometry at the same place, with the same edges)
    /// stays known as one `hlr` can draw or not. A scene stays as `hlr` drew it when every body in
    /// it does. The meshes go.
    pub fn carry(&mut self, state: &Arc<ModelState>) {
        let Some(old) = self.state.clone().filter(|old| !Arc::ptr_eq(old, state)) else { return };
        self.meshes = None;
        self.projections = Vec::new();
        self.body_meshes.only_of(state);
        let at: BTreeMap<&str, usize> = state.bodies.iter().enumerate().map(|(index, body)| (body.name.as_str(), index)).collect();
        let cell = |body: &solidcraft_doc::ModelBody| Arc::as_ptr(&body.display_identity()) as *const ();
        // Where a body of the old state is in the new one, when it is there unchanged. The old
        // state is held until this returns, so no cell of its bodies can have gone and come back.
        let same = |index: usize| -> Option<usize> {
            let was = old.bodies.get(index)?;
            let now = *at.get(was.name.as_str())?;
            state.bodies.get(now).filter(|body| cell(body) == cell(was)).map(|_| now)
        };
        self.bodies =
            std::mem::take(&mut self.bodies).into_iter().filter_map(|((index, hides), known)| Some(((same(index)?, hides), known))).collect();
        self.found = std::mem::take(&mut self.found)
            .into_iter()
            .filter_map(|(mut of, drawing)| {
                of.bodies = of.bodies.into_iter().map(|(body, first, place)| Some((same(body)?, same(first)?, place))).collect::<Option<_>>()?;
                Some((of, drawing))
            })
            .collect();
        self.state = Some(state.clone());
    }

    /// Whether the meshes of a view's mesh projection are kept.
    #[cfg(test)]
    pub fn holds_meshes(&self) -> bool {
        self.meshes.is_some()
    }
}

/// The exact lines of the bodies `placed` holds, one per shown body of `shown` and in its order, in
/// the view `frame` places on paper, as `request` asks, with the `edges` the view draws. What an
/// earlier view learnt of the bodies comes from `prepared`, and what this view learns is kept
/// there. Each `hlr` call may do `budget` work at most ([`WORK_BUDGET`]). `None` when cancelled.
pub(super) fn lines(
    placed: &[Placed],
    shown: &ShownSet,
    frame: &ViewFrame,
    request: &LineRequest,
    budget: u64,
    edges: &Edges,
    prepared: &mut PreparedBodies,
) -> Option<Exact> {
    let started = web_time::Instant::now();
    let stage = Stage::new("hidden_lines", placed.len());
    let cancel = || stage.check().is_err();
    let mut own = PreparedBodies::default();
    let prepared = if prepared.serves(&shown.state) { prepared } else { &mut own };
    // Bodies prepared for `hlr`, as the pin counts them (the definitions it made): a body drawn
    // from the mesh whatever the view (a mesh body, one `hlr` can't read) is not prepared.
    let ready = |p: &PreparedBodies| p.bodies.values().filter(|b| b.is_ok()).count();
    let known = ready(prepared);
    let groups = prepare(
        placed,
        shown,
        !request.tangent_edges,
        edges,
        &cancel,
        &|| {
            let _ = stage.advance(1);
        },
        prepared,
    )?;
    let newly = ready(prepared).saturating_sub(known);
    // What `hlr` drew before, for [`Calls::draw`] to read and add to.
    let found = RefCell::new(std::mem::take(&mut prepared.found));
    let groups = groups.as_slice();
    let found = &found;
    let stage = &stage;
    let exact = (|| -> Option<Exact> {
        let cancel = || stage.check().is_err();
        let prepare_ms = started.elapsed().as_secs_f64() * 1000.;
        let reference: Vec<bool> = (0..placed.len()).map(|i| shown.bodies.get(i).is_some_and(|b| b.reference)).collect();
        let mut drawn: Vec<std::result::Result<Vec<ViewLine>, Fallback>> = placed
            .iter()
            .map(|item| groups.get(item.group).ok_or(Fallback::Unread).and_then(|g| g.as_ref().map(|_| Vec::new()).map_err(|f| *f)))
            .collect();
        let basis = frame.basis();
        // The bodies' boxes on the view, read only when a body drawn from the mesh may hide one drawn
        // exact, or a reference part is drawn exact.
        let boxes = OnceCell::new();
        let boxes = || {
            boxes
                .get_or_init(|| {
                    solidcraft_kernel::map_on_threads(placed, mesh_lines::every_core(), |item| view_box(item, &basis))
                        .into_iter()
                        .map(Option::flatten)
                        .collect::<Vec<ViewBox>>()
                })
                .as_slice()
        };
        if drawn.iter().any(Result::is_err) {
            in_front(&reference, request.reference_hides_model, boxes(), &mut drawn);
        }
        let mut exact = Exact {
            drawn,
            split: Vec::new(),
            covered_edges: Vec::new(),
            covered: 0,
            uncertain: 0,
            prepared: newly,
            scenes: 0,
            prepare_ms,
            projection_ms: 0.0,
            occlusion_ms: 0.0,
        };
        // The view looks along the basis's y × x, its screen's axes the basis's x and y.
        let Ok(view) = hlr::View::new(xvec(basis.y.cross(basis.x)), xvec(basis.y)) else {
            refuse(&mut exact, |_| true);
            return Some(exact);
        };
        let indices: Vec<usize> = shown.bodies.iter().map(|b| b.index).collect();
        // Groups are numbered in the order of their first bodies.
        let firsts: Vec<usize> = placed.iter().zip(&indices).filter(|(item, _)| item.first).map(|(_, index)| *index).collect();
        let calls = Calls {
            groups,
            placed,
            shown,
            indices: &indices,
            firsts: &firsts,
            found,
            reference: &reference,
            frame,
            request,
            view,
            basis,
            budget,
            clip: reference.contains(&false).then_some(request.shows),
            model_chord: request.chord_mm / frame.scale().factor(),
        };
        // The model's lines, tested against the model, and against the reference parts when they hide it.
        let model: Vec<usize> = (0..placed.len()).filter(|i| !reference[*i] || request.reference_hides_model).collect();
        calls.draw(&model, false, &cancel, &mut exact)?;
        // The reference parts' own lines, tested against everything: every reference part, first, so one
        // on a model line keeps all of it, then each model body that may hide one drawn exact.
        let drawn_exact: Vec<usize> = (0..placed.len()).filter(|i| reference[*i] && exact.drawn.get(*i).is_some_and(Result::is_ok)).collect();
        if !drawn_exact.is_empty() {
            let hides_one = |i: usize| drawn_exact.iter().any(|r| may_hide(boxes().get(i).copied().flatten(), boxes().get(*r).copied().flatten()));
            let (parts, others): (Vec<usize>, Vec<usize>) = (0..placed.len()).partition(|i| reference[*i]);
            let scene: Vec<usize> = parts.into_iter().chain(others.into_iter().filter(|i| hides_one(*i))).collect();
            calls.draw(&scene, true, &cancel, &mut exact)?;
        }
        stage.advance(placed.len()).ok()?;
        Some(exact)
    })();
    prepared.found = found.take();
    exact
}

/// SolidCraft's vector as scx's.
fn xvec(v: Vec3) -> XVec3 {
    XVec3::new(v.x, v.y, v.z)
}

/// What a view's `hlr` calls share.
struct Calls<'a> {
    groups: &'a [std::result::Result<Group, Fallback>],
    placed: &'a [Placed<'a>],
    shown: &'a ShownSet,
    /// Per shown body, its index among the state's bodies.
    indices: &'a [usize],
    /// Per placement group, the index among the state's bodies of its first body, whose geometry
    /// the group shares.
    firsts: &'a [usize],
    /// What `hlr` drew before of scenes of these bodies, and what this view has it draw.
    found: &'a RefCell<Vec<(FoundOf, Arc<Drawing>)>>,
    /// Per shown body, whether it is a reference part.
    reference: &'a [bool],
    frame: &'a ViewFrame,
    request: &'a LineRequest,
    view: hlr::View,
    /// The work each `hlr` call may do at most.
    budget: u64,
    /// The view's plane: lines are measured on it from its origin.
    basis: Plane,
    /// What reference lines are cut to: what the view's boundary holds, when it shows model parts too
    /// (only then can they reach past it).
    clip: Option<Aabb2>,
    /// The view's chord in model millimetres.
    model_chord: f64,
}

impl Calls<'_> {
    /// The group of shown body `i`, when `hlr` can draw it.
    fn group(&self, i: usize) -> Option<&Group> {
        self.placed.get(i).and_then(|item| self.groups.get(item.group)).and_then(|g| g.as_ref().ok())
    }

    /// Group `g`'s first body, when it has an exact body.
    fn brep(&self, g: &Group) -> Option<&solidcraft_kernel::Body> {
        self.placed.get(g.first).map(|item| &item.body.body).filter(|body| body.view().is_ok())
    }

    /// Where shown body `i` is: its group's first body moved by its transform, as a frame.
    fn frame_of(&self, i: usize) -> Option<Frame> {
        let item = self.placed.get(i)?;
        let column = |c: usize| item.transform.get(c).map(|c| XVec3::new(c[0], c[1], c[2]));
        let origin = column(3)?;
        Frame::from_axes(XPoint3::new(origin.x, origin.y, origin.z), column(0)?, column(2)?).ok()
    }

    /// Whether edge `edge` of shown body `i` is a straight edge seen end on: it draws as a point, and
    /// `hlr` gives it no line.
    fn end_on(&self, i: usize, g: &Group, edge: usize) -> bool {
        let (Some(item), Some(first)) = (self.placed.get(i), self.placed.get(g.first)) else { return false };
        let body = &first.body.body;
        if !matches!(body.edge_exact(edge), Some((scx_curve::Curve::Line(_), _))) {
            return false;
        }
        let Some(c) = body.edge_curve(edge) else { return false };
        let [t0, t1] = c.interval();
        let (Some(a), Some(b)) = (c.point(t0), c.point(t1)) else { return false };
        let d = b - a;
        let column = |k: usize| item.transform.get(k).map_or(Vec3::ZERO, |c| Vec3::new(c[0], c[1], c[2]));
        let along = column(0) * d.x + column(1) * d.y + column(2) * d.z;
        // Seen end on when its image on the screen is shorter than the body's resolution.
        let across = (along.dot(self.basis.x).det_powi(2) + along.dot(self.basis.y).det_powi(2)).sqrt();
        across <= body.tolerance()
    }

    /// The omissions of group `g`'s body at `at` in the scene: the tangent edges it leaves out, and
    /// its first body's section edges that draw differently ([`super::SectionEdges`]). `None` when an edge can't be
    /// named.
    fn omit(&self, omissions: &mut Omissions, at: usize, g: &Group) -> Option<()> {
        let body = &self.placed.get(g.first)?.body.body;
        let ids = |edges: &mut dyn Iterator<Item = usize>| edges.map(|e| body.edge_id(e).ok()).collect::<Option<Vec<_>>>();
        omissions.omit_edges(at, ids(&mut g.left_out.iter().copied())?);
        // Every edge the view does not draw (a seam, a split between faces of one surface) is an
        // omission: it covers no coincident line, so a free-form face's rim along it is drawn as
        // its own silhouette, exact, and the face stays on the exact route (the pin's
        // `Prepared::omit_edges`, scx PF4651).
        omissions.omit_edges(at, ids(&mut g.drawn.iter().enumerate().filter(|(_, d)| !**d).map(|(e, _)| e))?);
        let Some(omit) = self.shown.bodies.get(g.first).and_then(|b| self.shown.section_edges.get(&b.index)) else { return Some(()) };
        omissions.omit_edges(at, ids(&mut omit.omitted.iter().copied())?);
        omissions.clip_silhouettes(at, omit.silhouettes.iter().cloned());
        for (&edge, clip) in &omit.partial {
            let id = body.edge_id(edge).ok()?;
            // An edge still marked drawable but absent from HLR is drawn by the mesh.
            // A curve can change height nonlinearly; clip its displayed segments there.
            // Only a straight edge takes ranges; `hlr` refuses the whole scene for any other.
            let straight = matches!(body.edge_exact(edge), Some((scx_curve::Curve::Line(_), _)));
            let restricted = straight && clip.line_ranges().is_some_and(|ranges| omissions.restrict_line_edge(at, id, &ranges).is_ok());
            if !restricted {
                omissions.omit_edges(at, [id]);
            }
        }
        Some(())
    }

    /// One `hidden_lines` call, its scene each of `members` that `hlr` can draw, in that order: the
    /// lines of the members still drawn exact that are reference parts, or not, as `of_reference`
    /// says. `None` when cancelled.
    fn draw(&self, members: &[usize], of_reference: bool, cancel: &(dyn Fn() -> bool + Sync), exact: &mut Exact) -> Option<()> {
        let keep: Vec<bool> =
            (0..self.placed.len()).map(|i| self.reference.get(i) == Some(&of_reference) && exact.drawn.get(i).is_some_and(Result::is_ok)).collect();
        let mut scene: Vec<(&solidcraft_kernel::Body, Frame)> = Vec::new();
        let mut omissions = Omissions::default();
        let mut shown_at = Vec::new();
        let mut unread = Vec::new();
        for &i in members {
            let Some(g) = self.group(i) else { continue };
            let (Some(brep), Some(frame)) = (self.brep(g), self.frame_of(i)) else {
                unread.push(i);
                continue;
            };
            if self.omit(&mut omissions, scene.len(), g).is_none() {
                unread.push(i);
                continue;
            }
            scene.push((brep, frame));
            shown_at.push(i);
        }
        if !unread.is_empty() {
            // A body left out of the scene hides nothing there: every body it might hide goes to the mesh.
            refuse(exact, |i| keep.get(i) == Some(&true));
            return Some(());
        }
        if !shown_at.iter().any(|i| keep.get(*i) == Some(&true)) {
            return Some(());
        }
        if cancel() {
            return None;
        }
        // The scene is the same at any scale and whatever the view shows of its lines, so `hlr`
        // draws it once for a model state: the view drawn again takes what it drew (#25781).
        let member = |i: &usize| {
            let item = self.placed.get(*i)?;
            let place = item.transform.iter().flatten().map(|v| v.to_bits()).collect();
            Some((*self.indices.get(*i)?, *self.firsts.get(item.group)?, place))
        };
        let Some(bodies) = shown_at.iter().map(member).collect::<Option<Vec<_>>>() else {
            refuse(exact, |i| keep.get(i) == Some(&true));
            return Some(());
        };
        let of = FoundOf {
            bodies,
            hides: !self.request.tangent_edges,
            axes: [self.view.x(), self.view.y()].map(|v| [v.x, v.y, v.z].map(f64::to_bits)).concat().try_into().unwrap_or_default(),
        };
        let kept = self.found.borrow().iter().find(|(kept, _)| *kept == of).map(|(_, drawing)| drawing.clone());
        let found = match kept {
            Some(found) => found,
            None => {
                let started = web_time::Instant::now();
                let found = match hlr::hidden_lines_within(&scene, &self.view, &omissions, self.budget) {
                    Ok(found) => Arc::new(found),
                    Err(HlrError::Stopped) => return None,
                    Err(_) => {
                        refuse(exact, |i| keep.get(i) == Some(&true));
                        return Some(());
                    }
                };
                if cancel() {
                    return None;
                }
                // `hlr` reports no split of its time between projecting and occluding: all of it
                // counts as occlusion.
                exact.occlusion_ms += started.elapsed().as_secs_f64() * 1000.;
                exact.scenes += 1;
                PreparedBodies::keep_found(&mut self.found.borrow_mut(), of, found.clone());
                found
            }
        };
        // A body with a face `hlr` couldn't find the silhouettes of, or a line whose visibility waits
        // on one, goes to the mesh: what it hides, or where it is seen, isn't known.
        let mut unsupported: Vec<bool> = vec![false; shown_at.len()];
        for (body, _) in &found.unsupported {
            if let Some(slot) = unsupported.get_mut(*body) {
                *slot = true;
            }
        }
        for line in &found.lines {
            if line.spans.iter().any(|s| matches!(s.visibility, hlr::Visibility::Pending(_)))
                && let Some(slot) = unsupported.get_mut(line.body)
            {
                *slot = true;
            }
        }
        if unsupported.iter().any(|u| *u) {
            // A body the scene can't settle may hide any other: all of them go to the mesh.
            for i in shown_at.iter().filter(|i| keep.get(**i) == Some(&true)) {
                if let Some(slot) = exact.drawn.get_mut(*i).filter(|d| d.is_ok()) {
                    *slot = Err(Fallback::Unsupported);
                }
            }
            return Some(());
        }
        // A drawable edge without an HLR line goes to the mesh. This includes seams and curved
        // edges trimmed along a jog.
        let mut has_line: Vec<Vec<bool>> = shown_at.iter().map(|i| self.group(*i).map_or(Vec::new(), |g| vec![false; g.drawn.len()])).collect();
        for line in &found.lines {
            let hlr::Source::Edge(id) = &line.source else { continue };
            let edge = shown_at.get(line.body).and_then(|i| self.group(*i)).and_then(|g| self.placed.get(g.first)?.body.body.edge_index(*id));
            if let (Some(edge), Some(seen)) = (edge, has_line.get_mut(line.body))
                && let Some(slot) = seen.get_mut(edge)
            {
                *slot = true;
            }
        }
        for (at, i) in shown_at.iter().enumerate().filter(|(_, i)| keep.get(**i) == Some(&true)) {
            let (Some(g), Some(seen)) = (self.group(*i), has_line.get(at)) else { continue };
            let unseen = g.drawn.iter().zip(seen).enumerate().filter(|(_, (drawn, seen))| **drawn && !**seen);
            let unseen: Vec<usize> = unseen.map(|(edge, _)| edge).filter(|edge| !self.end_on(*i, g, *edge)).collect();
            exact.split.extend(unseen.into_iter().map(|edge| (*i, edge)));
        }
        let hidden = if of_reference { self.request.reference_hidden } else { self.request.hidden };
        let clip = self.clip.filter(|_| of_reference);
        for line in &found.lines {
            let Some(&i) = shown_at.get(line.body).filter(|i| keep.get(**i) == Some(&true)) else { continue };
            let (Some(g), Some((_, place))) = (self.group(i), scene.get(line.body)) else { continue };
            let Some(body) = self.placed.get(g.first).map(|item| &item.body.body) else { continue };
            let (source, curve) = match &line.source {
                hlr::Source::Edge(id) => {
                    let Some(edge) = body.edge_index(*id) else { continue };
                    if g.drawn.get(edge) != Some(&true) {
                        continue;
                    }
                    let Some((curve, _)) = body.edge_exact(edge) else { continue };
                    (Source::Edge { edge, tangent: g.tangent.get(edge) == Some(&true) }, Drawn::Edge(curve))
                }
                hlr::Source::Silhouette { face, curve } => {
                    let Some(face) = body.face_index(*face) else { continue };
                    (Source::Silhouette { face }, Drawn::Silhouette(curve.clone()))
                }
            };
            let Some(Ok(lines)) = exact.drawn.get_mut(i) else { continue };
            // The spans drawn, neighbours shown alike merged into one run: `hlr` names the face
            // that hides a span, so two hidden spans behind different faces come apart, where the
            // drawing shows one line. A span `hlr` finds lying on another that draws the same
            // place is left out (`Cover::Under`, the pin's covered piece): a box's back edges on
            // its front outline, a seam's silhouette on an omitted edge.
            let mut runs_shown: Vec<([f64; 2], Visibility)> = Vec::with_capacity(line.spans.len());
            for span in &line.spans {
                if span.cover != hlr::Cover::Drawn {
                    exact.covered += 1;
                    // Their model references are kept apart from the painted paths, bounded per
                    // view, for picks only. Never an end-on edge or a chord.
                    const MAX_COVERED_EDGES: usize = 8192;
                    if hidden
                        && !of_reference
                        && matches!(span.cover, hlr::Cover::Under { .. })
                        // A coincident trim can be uncertain even when the cover pass has paired it.
                        && matches!(span.visibility, hlr::Visibility::Hidden { .. } | hlr::Visibility::Uncertain)
                        && exact.covered_edges.len() < MAX_COVERED_EDGES
                        && matches!(source, Source::Edge { .. })
                    {
                        let remaining = MAX_COVERED_EDGES - exact.covered_edges.len();
                        let (geometry, accuracy) = curve.on_plane([span.t.min(), span.t.max()], place, &self.basis, self.model_chord);
                        let depth = curve.depth(0.5 * (span.t.min() + span.t.max()), place, &self.basis, &self.view).unwrap_or(f64::INFINITY);
                        for seg in covered_segments(&geometry, accuracy).take(remaining) {
                            let paper = self.frame.seg_to_paper(&seg);
                            if paper_arc_fits(&paper) {
                                exact.covered_edges.push(CoveredEdge { shown: i, source, seg: paper, depth });
                            }
                        }
                    }
                    continue;
                }
                let Some(visibility) = shown_as(span.visibility, hidden, &mut exact.uncertain) else { continue };
                match runs_shown.last_mut() {
                    Some((t, shown)) if *shown == visibility && t[1] == span.t.min() => t[1] = span.t.max(),
                    _ => runs_shown.push(([span.t.min(), span.t.max()], visibility)),
                }
            }
            let mut pieces = Vec::with_capacity(runs_shown.len());
            for (t, visibility) in runs_shown {
                let (geometry, accuracy) = curve.on_plane(t, place, &self.basis, self.model_chord);
                let runs = match clip {
                    Some(area) => clipped(&geometry, &area, self.model_chord),
                    None => vec![(geometry, false)],
                };
                for (run, chorded) in runs {
                    let (path, accuracy) = on_paper(&run, accuracy, self.frame, self.request.chord_mm, chorded);
                    pieces.push(Piece { visibility, path, accuracy });
                }
            }
            if !pieces.is_empty() {
                lines.push(ViewLine { shown: i, reference: of_reference, source, pieces });
            }
        }
        Some(())
    }
}

/// The curve a drawn line runs along, in its body's coordinates.
enum Drawn {
    Edge(scx_curve::Curve),
    Silhouette(SilhouetteCurve),
}

/// The most points a curve with no closed-form image is sampled at, over one span.
const MAX_SAMPLES: usize = 4096;

impl Drawn {
    /// The point at `t`, in the body's coordinates.
    fn point(&self, t: f64) -> XPoint3 {
        match self {
            Drawn::Edge(c) => c.point(t),
            Drawn::Silhouette(c) => c.point(t),
        }
    }

    /// Whether the curve is a circle or an ellipse with its angle for parameter: its image under a
    /// parallel projection is exact as rational quadratic pieces.
    fn conic(&self) -> bool {
        matches!(self, Drawn::Edge(scx_curve::Curve::Circle(_) | scx_curve::Curve::Ellipse(_)) | Drawn::Silhouette(SilhouetteCurve::Circle(_)))
    }

    fn straight(&self) -> bool {
        matches!(self, Drawn::Edge(scx_curve::Curve::Line(_)) | Drawn::Silhouette(SilhouetteCurve::Line(_)))
    }

    /// How far into `view` the curve's point at `t` lies past the view's `plane`, placed by `place`.
    /// `None` where the view gives no frame.
    fn depth(&self, t: f64, place: &Frame, plane: &Plane, view: &hlr::View) -> Option<f64> {
        let o = plane.origin;
        let sight = Frame::new(XPoint3::new(o.x, o.y, o.z), *view.d(), *view.x())?;
        Some(sight.to_local(place.to_world(self.point(t))).z)
    }

    /// The curve over `t` placed by `place`, on the view's `plane` (measured from its origin along
    /// its x and y), with its accuracy there: a line exact, a circle or ellipse as exact conic
    /// pieces of at most a quarter turn, anything else points on the curve within `chord` of each
    /// other, sampled.
    fn on_plane(&self, t: [f64; 2], place: &Frame, plane: &Plane, chord: f64) -> (Vec<Seg2>, CurveAccuracy) {
        let at = |p: XPoint3| {
            let (o, x, y, z) = (place.origin(), *place.x(), *place.y(), *place.z());
            let w = Vec3::new(o.x, o.y, o.z) + Vec3::new(x.x, x.y, x.z) * p.x + Vec3::new(y.x, y.y, y.z) * p.y + Vec3::new(z.x, z.y, z.z) * p.z;
            let r = w - plane.origin;
            Vec2::new(r.dot(plane.x), r.dot(plane.y))
        };
        let [t0, t1] = t;
        if self.straight() {
            return (vec![Seg2::Line { a: at(self.point(t0)), b: at(self.point(t1)) }], CurveAccuracy::Analytic);
        }
        if self.conic() {
            // Pieces of at most a quarter turn; each the rational quadratic through its ends with its
            // apex where the end tangents meet and weight the cosine of half its turn. A parallel
            // projection is affine, so it keeps the pieces and their weights.
            let pieces = ((t1 - t0).abs() / std::f64::consts::FRAC_PI_2).ceil().max(1.0) as usize;
            let step = (t1 - t0) / pieces as f64;
            let half = step / 2.0;
            let segs = (0..pieces)
                .map(|k| {
                    let (a, b) = (t0 + step * k as f64, t0 + step * (k + 1) as f64);
                    let mid = (a + b) / 2.0;
                    let (m, opposite) = (at(self.point(mid)), at(self.point(mid + std::f64::consts::PI)));
                    let centre = (m + opposite) * 0.5;
                    let apex = centre + (m - centre) * (1.0 / half.det_cos());
                    Seg2::Conic { a: at(self.point(a)), apex, b: at(self.point(b)), w: half.det_cos() }
                })
                .collect();
            return (segs, CurveAccuracy::Analytic);
        }
        // No closed-form image: points on the curve, as close as the chord on a first pass of 64 says.
        let first: Vec<Vec2> = (0..=64).map(|k| at(self.point(t0 + (t1 - t0) * k as f64 / 64.0))).collect();
        let length: f64 = first.windows(2).filter_map(|w| Some(w.first()?.dist(*w.get(1)?))).sum();
        let count = ((length / chord.max(EPS)).ceil() as usize).clamp(64, MAX_SAMPLES);
        let points: Vec<Vec2> = (0..=count).map(|k| at(self.point(t0 + (t1 - t0) * k as f64 / count as f64))).collect();
        let segs = points.windows(2).filter_map(|w| Some(Seg2::Line { a: *w.first()?, b: *w.get(1)? })).collect();
        (segs, CurveAccuracy::Sampled { max_sample_deviation_mm: 0.0 })
    }
}

/// HLR can split one circular edge into several rational quadratics. Keep each
/// exact span with its edge, without flattening other conics or accepting chords.
fn covered_segments(geometry: &[Seg2], accuracy: CurveAccuracy) -> impl Iterator<Item = Seg2> {
    let geometry = match accuracy {
        CurveAccuracy::Analytic => geometry,
        _ => &[],
    };
    geometry.iter().filter_map(move |&seg| {
        let seg = match seg {
            Seg2::Line { .. } if geometry.len() == 1 => seg,
            Seg2::Arc { .. } => seg,
            Seg2::Conic { a, apex, b, w } => circular(a, apex, b, w)?,
            _ => return None,
        };
        (seg.length() > EPS).then_some(seg)
    })
}

/// The parts of `path` (on the view's plane) inside `area`, each run end to end, and whether it was
/// cut on chords within `chord`: a piece inside is kept as it is and a line is cut where it
/// crosses. Another curve is cut on its chords, and an arc's part (a circular conic's too) then
/// drawn on its circle ([`on_arc`]), as the mesh projection draws one; an exact cut of a curve at a
/// box isn't the app's maths to do.
fn clipped(path: &[Seg2], area: &Aabb2, chord: f64) -> Vec<(Vec<Seg2>, bool)> {
    let mut runs: Vec<(Vec<Seg2>, bool)> = Vec::new();
    // The last part kept reached the end of its piece, so a part from the next one's start goes on.
    let mut going = false;
    for seg in path {
        if inside(seg, area) {
            match runs.last_mut() {
                Some((run, _)) if going => run.push(*seg),
                _ => runs.push((vec![*seg], false)),
            }
            going = true;
            continue;
        }
        let seg = &match *seg {
            Seg2::Conic { a, apex, b, w } => circular(a, apex, b, w).unwrap_or(*seg),
            _ => *seg,
        };
        let curve = !matches!(seg, Seg2::Line { .. });
        let points = if curve { seg.polyline(chord) } else { vec![seg.start(), seg.end()] };
        // Runs of the chords' parts inside, each with whether it starts at the piece's start.
        let mut kept: Vec<(Vec<Vec2>, bool)> = Vec::new();
        let mut ends = false;
        for (k, w) in points.windows(2).enumerate() {
            let &[a, b] = w else { continue };
            ends = false;
            let Some((p, q)) = within(a, b, area).filter(|(p, q)| p.dist(*q) > EPS) else { continue };
            match kept.last_mut() {
                Some((run, _)) if run.last().is_some_and(|last| last.dist(p) <= EPS) => run.push(q),
                _ => kept.push((vec![p, q], k == 0 && p.dist(a) <= EPS)),
            }
            ends = q.dist(b) <= EPS;
        }
        let near = |radius: f64| super::lines::near(chord, radius);
        for (points, starts) in kept {
            let part = match seg {
                Seg2::Arc { .. } => on_arc(seg, &points, false, near, 0.0).map(|(arc, _)| vec![arc]),
                _ => None,
            };
            let part = part.unwrap_or_else(|| points.windows(2).filter_map(|w| Some(Seg2::Line { a: *w.first()?, b: *w.get(1)? })).collect());
            match runs.last_mut() {
                Some((run, chorded)) if going && starts => {
                    run.extend(part);
                    *chorded |= curve;
                }
                _ => runs.push((part, curve)),
            }
            going = false;
        }
        going = ends;
    }
    runs
}

/// Whether all of `seg` lies in `area`: a line's or an arc's own box does, or a conic's control
/// triangle (the conic lies within it). Any other curve is cut on its chords.
fn inside(seg: &Seg2, area: &Aabb2) -> bool {
    match *seg {
        Seg2::Line { .. } | Seg2::Arc { .. } => {
            let b = seg.bounds();
            area.contains(b.min) && area.contains(b.max)
        }
        Seg2::Conic { a, apex, b, .. } => [a, apex, b].into_iter().all(|p| area.contains(p)),
        _ => false,
    }
}

/// How the view draws a span `hlr` sees at `visibility`, or `None` when it doesn't: a hidden one
/// only when `hidden` lines are asked for, and an uncertain one as visible (counted in
/// `uncertain`). A span whose visibility waits on something `hlr` can't do yet sends its body to
/// the mesh before this is asked, so it is never drawn here.
fn shown_as(visibility: hlr::Visibility, hidden: bool, uncertain: &mut usize) -> Option<Visibility> {
    match visibility {
        hlr::Visibility::Visible => Some(Visibility::Visible),
        hlr::Visibility::Hidden { .. } => hidden.then_some(Visibility::Hidden),
        hlr::Visibility::Uncertain => {
            *uncertain += 1;
            Some(Visibility::Visible)
        }
        _ => None,
    }
}

/// Every body still drawn exact that `which` names sent to the mesh: `hlr` couldn't draw them.
fn refuse(exact: &mut Exact, which: impl Fn(usize) -> bool) {
    for (_, d) in exact.drawn.iter_mut().enumerate().filter(|(i, d)| d.is_ok() && which(*i)) {
        *d = Err(Fallback::Refused);
    }
}

/// The heap a scene `hlr` drew holds: its lines, each line's spans, and the faces it left out. Each
/// is counted at its capacity and its element's size.
fn found_bytes(drawing: &Drawing) -> usize {
    fn buffer<T>(items: &Vec<T>) -> usize {
        items.capacity().saturating_mul(std::mem::size_of::<T>())
    }
    drawing
        .lines
        .iter()
        .map(|line| buffer(&line.spans))
        .fold(buffer(&drawing.lines), usize::saturating_add)
        .saturating_add(buffer(&drawing.unsupported))
}

/// Per placement group, its first body, with whether `hlr` can draw it (known from an earlier view
/// that `hides` tangent edges alike, or worked out now) and the `edges` this view draws of it. When
/// it `hides` them, the tangent edges it leaves out are left out of the drawing too, so none covers
/// a line it lies on (a round's silhouette seen along the flat face the round meets, #24560). Each
/// body is known by its index among the shown set's state's bodies. The edges are classified side
/// by side, on the meshes' own worker cap, because a frame of a thousand tubes has a thousand
/// bodies (#20484); `done` is called as each body is known. `None` when cancelled, keeping only the
/// bodies known whole.
fn prepare(
    placed: &[Placed],
    shown: &ShownSet,
    hides: bool,
    edges: &Edges,
    cancel: &(dyn Fn() -> bool + Sync),
    done: &(dyn Fn() + Sync),
    prepared: &mut PreparedBodies,
) -> Option<Vec<std::result::Result<Group, Fallback>>> {
    let firsts: Vec<(usize, &Placed)> = placed.iter().enumerate().filter(|(_, item)| item.first).collect();
    let index_of = |i: usize| shown.bodies.get(i).map(|b| (b.index, hides));
    // Classify drawn and tangent edges side by side: on a many-body assembly with cold display
    // meshes, calling `edges(item)` serially tessellates every unique body on one thread (#20484).
    // The bodies with the most faces start first (main's #35122): one large body classified last
    // would keep the view waiting on it alone while the other workers have finished. The results
    // are read back in the bodies' order.
    let order = mesh_lines::heaviest_first(firsts.iter().map(|(_, item)| item.body.body.face_count()));
    let jobs: Vec<(usize, &Placed)> = order.iter().filter_map(|&k| firsts.get(k).copied()).collect();
    let in_order = solidcraft_kernel::map_on_threads(&jobs, mesh_lines::every_core(), |(i, item)| {
        if cancel() {
            return None;
        }
        let (mut drawn, mut tangent) = edges(item);
        if let Some(omit) = shown.bodies.get(*i).and_then(|b| shown.section_edges.get(&b.index)) {
            omit.show_wall_edges(&mut drawn, &mut tangent);
            for edge in &omit.omitted {
                if let Some(slot) = drawn.get_mut(*edge) {
                    *slot = false;
                }
            }
        }
        Some((drawn, tangent))
    });
    let mut results: Vec<Option<Option<(Vec<bool>, Vec<bool>)>>> = (0..firsts.len()).map(|_| None).collect();
    for (k, result) in order.into_iter().zip(in_order) {
        if let Some(slot) = results.get_mut(k) {
            *slot = result;
        }
    }
    // A worker that panicked lost its body's edges (`None`): the body is read as one `hlr` can't draw,
    // and is not kept, since what it leaves out isn't known (a later view looks at it again).
    let mut classified: Vec<Option<(Vec<bool>, Vec<bool>)>> = Vec::with_capacity(firsts.len());
    for result in results {
        match result {
            Some(None) => return None,
            result => classified.push(result.flatten()),
        }
    }
    if cancel() {
        return None;
    }
    let mut groups = Vec::with_capacity(firsts.len());
    // Groups are numbered in the order of their first bodies.
    for (k, &(i, item)) in firsts.iter().enumerate() {
        let index = index_of(i);
        let Some((drawn, tangent)) = classified.get_mut(k).and_then(Option::take) else {
            groups.push(Err(Fallback::Unread));
            continue;
        };
        let body = &item.body.body;
        let known = match index.and_then(|index| prepared.bodies.get(&index)) {
            Some(known) => *known,
            None => {
                let made = if body.is_mesh() { Err(Fallback::MeshBody) } else { body.view().map(|_| ()).map_err(|_| Fallback::Unread) };
                if let Some(index) = index {
                    prepared.bodies.insert(index, made);
                }
                done();
                made
            }
        };
        groups.push(known.and_then(|()| {
            // The edges come in the body's edge order, as `hlr`'s are numbered back to; this view's
            // must be all of them.
            if drawn.len() != body.edge_count() {
                return Err(Fallback::Unread);
            }
            let left_out =
                if hides { tangent.iter().zip(&drawn).enumerate().filter(|(_, (t, d))| **t && !**d).map(|(e, _)| e).collect() } else { Vec::new() };
            Ok(Group { first: i, drawn, tangent, left_out })
        }));
    }
    Some(groups)
}

/// A body's box on the view: x and y across it, and its depth along the line of sight. `None` when
/// its bounds can't be read.
type ViewBox = Option<([f64; 3], [f64; 3])>;

/// `item`'s box on the view of `basis`, from its exact box (a mesh body's is its triangles').
fn view_box(item: &Placed, basis: &solidcraft_values::Plane) -> ViewBox {
    let b = item.body.body.exact_bounds().ok()?;
    let d = basis.y.cross(basis.x);
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for k in 0..8 {
        let c = Vec3::new(
            if k & 1 == 0 { b.min.x } else { b.max.x },
            if k & 2 == 0 { b.min.y } else { b.max.y },
            if k & 4 == 0 { b.min.z } else { b.max.z },
        );
        for (k, v) in [c.dot(basis.x), c.dot(basis.y), c.dot(d)].into_iter().enumerate() {
            lo[k] = lo[k].min(v);
            hi[k] = hi[k].max(v);
        }
    }
    lo.iter().chain(&hi).all(|v| v.is_finite()).then_some((lo, hi))
}

/// Whether the body boxed `other` may hide some of the body boxed `mine`: its box overlaps it on the
/// view and reaches nearer the eye somewhere. A box that can't be read could stand anywhere.
fn may_hide(other: ViewBox, mine: ViewBox) -> bool {
    match (mine, other) {
        (Some((lo, hi)), Some((olo, ohi))) => olo[0] < hi[0] && lo[0] < ohi[0] && olo[1] < hi[1] && lo[1] < ohi[1] && olo[2] < hi[2],
        _ => true,
    }
}

/// Sends to the mesh each body `drawn` still draws exact that a body drawn from the mesh may hide
/// ([`may_hide`], on `boxes`): any body hides a reference part, and one that isn't a reference part
/// (as `reference` says) hides the model, as reference parts do when they `hide_model`.
fn in_front(reference: &[bool], hide_model: bool, boxes: &[ViewBox], drawn: &mut [std::result::Result<Vec<ViewLine>, Fallback>]) {
    let outside: Vec<usize> = (0..drawn.len()).filter(|i| drawn.get(*i).is_some_and(Result::is_err)).collect();
    let is_reference = |i: usize| reference.get(i) == Some(&true);
    let box_of = |i: usize| boxes.get(i).copied().flatten();
    for (i, slot) in drawn.iter_mut().enumerate().filter(|(_, slot)| slot.is_ok()) {
        let hides = |j: &usize| is_reference(i) || hide_model || !is_reference(*j);
        if outside.iter().filter(|j| hides(j)).any(|j| may_hide(box_of(*j), box_of(i))) {
            *slot = Err(Fallback::InFront);
        }
    }
}

/// A piece's `geometry` (on the view's plane) on paper, as lines and arcs, with its accuracy there.
/// A conic that is a circular arc becomes that arc, and arcs of one circle join; a conic seen edge-on
/// (a shaft's end circle in a side view) is the line it covers ([`edge_on`], #29148); another conic (a
/// circle seen at an angle) is cut into chords within `chord` on paper, a proven bound. Anything else
/// is chords of its polyline, sampled, as is geometry already `chorded` by [`clipped`].
pub(super) fn on_paper(geometry: &[Seg2], accuracy: CurveAccuracy, frame: &ViewFrame, chord: f64, chorded: bool) -> (Vec<Seg2>, CurveAccuracy) {
    let mut path: Vec<Seg2> = Vec::with_capacity(geometry.len());
    let (mut flattened, mut proven) = (chorded, !chorded);
    for seg in geometry {
        match frame.seg_to_paper(seg) {
            seg @ Seg2::Line { .. } => joined(&mut path, seg),
            seg @ Seg2::Arc { .. } if paper_arc_fits(&seg) => joined(&mut path, seg),
            seg @ Seg2::Arc { .. } => {
                flattened = true;
                proven &= flatten_paper_arc(seg, chord, &mut path);
            }
            Seg2::Conic { a, apex, b, w } => {
                match circular(a, apex, b, w).filter(paper_arc_fits).map(|arc| vec![arc]).or_else(|| edge_on(a, apex, b, w)) {
                    Some(segs) => segs.into_iter().for_each(|seg| joined(&mut path, seg)),
                    None => {
                        flattened = true;
                        proven &= chords(Seg2::Conic { a, apex, b, w }, chord, 0, &mut path);
                    }
                }
            }
            other => {
                (flattened, proven) = (true, false);
                path.extend(other.polyline(chord).windows(2).filter_map(|w| Some(Seg2::Line { a: *w.first()?, b: *w.get(1)? })));
            }
        }
    }
    let accuracy = match (hlr::accuracy_on_paper(frame, accuracy), flattened, proven) {
        (on_paper, false, _) => on_paper,
        (CurveAccuracy::Analytic, true, true) => CurveAccuracy::Bounded { max_deviation_mm: chord },
        (CurveAccuracy::Bounded { max_deviation_mm }, true, true) => CurveAccuracy::Bounded { max_deviation_mm: max_deviation_mm + chord },
        (CurveAccuracy::Analytic, true, false) => CurveAccuracy::Sampled { max_sample_deviation_mm: chord },
        (CurveAccuracy::Bounded { max_deviation_mm: off } | CurveAccuracy::Sampled { max_sample_deviation_mm: off }, true, _) => {
            CurveAccuracy::Sampled { max_sample_deviation_mm: off + chord }
        }
    };
    (path, accuracy)
}

/// `seg` added to the end of `path`, joined to the arc before it when it goes on along its circle.
fn joined(path: &mut Vec<Seg2>, seg: Seg2) {
    if let (Some(Seg2::Arc { center, radius, start, sweep }), Seg2::Arc { center: c, radius: r, start: s, sweep: turn }) = (path.last_mut(), seg)
        && continues((*center, *radius, *start, *sweep), (c, r, s, turn))
        && let Some(whole) = joined_sweep(*sweep, turn)
    {
        *sweep = whole;
        return;
    }
    path.push(seg);
}

/// The conic from `a` round `apex` to `b` with weight `w` as the straight path it draws when the
/// view sees it edge-on (a shaft's end circle in a side view, #29148), or `None` for any other
/// conic. The kernel certifies the line and the interval it covers ([`linear_image`], with the
/// roundoff budget `conic_projection::classify_control` uses). The path runs from `a` to `b`, by
/// way of the interval's end when that lies beyond both (the arc turns back there), so the pieces
/// of one edge stay end to end.
///
/// [`linear_image`]: solidcraft_kernel::curves::linear_image
fn edge_on(a: Vec2, apex: Vec2, b: Vec2, w: f64) -> Option<Vec<Seg2>> {
    let scale = [a, apex, b].into_iter().fold(1.0_f64, |s, p| s.max(p.len()));
    let roundoff = 64.0 * f64::EPSILON * scale;
    let [low, high] = solidcraft_kernel::curves::linear_image(&[a, apex, b], 2, &[0., 0., 0., 1., 1., 1.], &[1., w, 1.], roundoff).ok()??;
    // The kernel pads each end of the interval by its accuracy, at most 8192 ε of the span (1e-10
    // at least): an end counts as a turn only when it lies past the segment a-b by more than that.
    let span = [apex, b].into_iter().fold(1.0_f64, |s, p| s.max(a.dist(p)));
    let tolerance = 4.0 * (8192.0 * f64::EPSILON * span).max(1e-10) + 2.0 * roundoff;
    if low.dist(high) <= tolerance {
        return None;
    }
    let beyond = |p: Vec2| a.dist(p) + p.dist(b) - a.dist(b);
    let turn = [low, high].into_iter().filter(|p| beyond(*p) > tolerance).max_by(|p, q| beyond(*p).total_cmp(&beyond(*q)));
    let ends = match turn {
        Some(turn) => vec![a, turn, b],
        None => vec![a, b],
    };
    let path: Vec<Seg2> =
        ends.windows(2).filter_map(|w| Some(Seg2::Line { a: *w.first()?, b: *w.get(1)? })).filter(|seg| seg.length() > tolerance).collect();
    (!path.is_empty()).then_some(path)
}

/// The circular arc the conic from `a` round `apex` to `b` with weight `w` is, or `None` when it
/// is another conic: its legs are equal, to 1e-9 of their length, and `w` is the cosine of the
/// angle each makes with the chord, that angle and `w`'s arccosine within 1e-9 of each other.
fn circular(a: Vec2, apex: Vec2, b: Vec2, w: f64) -> Option<Seg2> {
    let (leg, chord) = (apex - a, b - a);
    let (length, across) = (leg.len(), chord.len());
    if !(length > 0.0 && across > 0.0 && w > 0.0 && w < 1.0) || ((b - apex).len() - length).abs() > 1e-9 * length {
        return None;
    }
    // The angles themselves, not their cosines: a cosine is flat near 0, so on a conic that is nearly
    // straight every weight near 1 matched it, and a long flat ellipse passed for an arc of a circle
    // far off the sheet (#33502). Angles within 1e-9 have cosines within 1e-9 too.
    let (half, turn) = (w.det_acos(), leg.perp().dot(chord));
    if (turn.abs().det_atan2(leg.dot(chord)) - half).abs() > 1e-9 {
        return None;
    }
    // Half the turn is the angle between a leg and the chord, and the centre lies along the normal
    // to the leg at `a`, on the chord's side.
    let radius = length / half.det_tan();
    let side = if turn >= 0.0 { 1.0 } else { -1.0 };
    let center = a + leg.perp() * (side * radius / length);
    let arc = Seg2::Arc { center, radius, start: (a - center).angle(), sweep: side * 2.0 * half };
    (arc.end().dist(b) <= 1e-9 * (radius + across)).then_some(arc)
}

/// Deepest halving of a conic into chords: 4096 chords of one piece of at most a quarter turn.
const MAX_HALVINGS: u32 = 12;

/// Chords of the conic `seg` added to `path`, each within `chord` of it: a conic with positive weights
/// lies in its control triangle, so a chord is no further from it than the apex is from the chord.
/// Halves it (exactly) until that holds; false when it would take more than [`MAX_HALVINGS`].
fn chords(seg: Seg2, chord: f64, depth: u32, path: &mut Vec<Seg2>) -> bool {
    let Seg2::Conic { a, apex, b, .. } = seg else {
        path.push(seg);
        return true;
    };
    let along = b - a;
    let t = if along.len2() > 0.0 { ((apex - a).dot(along) / along.len2()).clamp(0.0, 1.0) } else { 0.0 };
    let off = apex.dist(a + along * t);
    if off <= chord || depth >= MAX_HALVINGS {
        path.push(Seg2::Line { a, b });
        return off <= chord;
    }
    let (first, second) = seg.split_half();
    let one = chords(first, chord, depth + 1, path);
    chords(second, chord, depth + 1, path) && one
}

#[cfg(test)]
mod tests {
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2};

    use super::*;

    /// A prepare cancelled before its body is known keeps nothing, so the next view looks at the body
    /// itself and draws it exact; a body known is lent by its index among the state's bodies.
    #[test]
    fn a_cancelled_prepare_keeps_nothing() {
        let mut s = crate::Session::default();
        s.execute("solid.box", &serde_json::json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"})).unwrap();
        let shown = crate::drawing_view::shown(&s).unwrap();
        let placed = mesh_lines::placed(&s, &shown.state, |_| true, "test").unwrap();
        let ask = mesh_lines::Ask { tangent_edges: false, sources: true, tangent_joins: true };
        let edges = |item: &Placed| mesh_lines::drawn_edges(&item.body.body, &item.body.mesh(), ask);
        let mut prepared = PreparedBodies::default();
        assert!(prepare(&placed, &shown, true, &edges, &|| true, &|| {}, &mut prepared).is_none());
        assert!(prepared.bodies.is_empty());
        let groups = prepare(&placed, &shown, true, &edges, &|| false, &|| {}, &mut prepared).unwrap();
        assert!(matches!(groups.as_slice(), [Ok(Group { first: 0, .. })]));
        assert_eq!((prepared.bodies.len(), prepared.bodies.get(&(shown.bodies[0].index, true))), (1, Some(&Ok(()))));
    }

    /// A body whose edges a view could not classify (the classifying worker panicked) is drawn from
    /// the mesh and not kept: what a view hiding tangent edges leaves out of it isn't known. The next
    /// view prepares it with its own edges, its round's two tangent edges left out, and keeps it.
    #[test]
    fn a_body_whose_edges_were_lost_is_not_kept() {
        let mut s = crate::Session::default();
        s.execute("solid.box", &serde_json::json!({"length": 40, "width": 30, "height": 20, "body_name": "Rounded"})).unwrap();
        s.execute("solid.fillet", &serde_json::json!({"edges": [[40, 15, 20]], "radius": 5, "body": "Rounded"})).unwrap();
        let shown = crate::drawing_view::shown(&s).unwrap();
        let placed = mesh_lines::placed(&s, &shown.state, |_| true, "test").unwrap();
        let lost = |_: &Placed| -> (Vec<bool>, Vec<bool>) { panic!("classifying lost") };
        let mut prepared = PreparedBodies::default();
        let groups = prepare(&placed, &shown, true, &lost, &|| false, &|| {}, &mut prepared).unwrap();
        assert!(matches!(groups.as_slice(), [Err(Fallback::Unread)]));
        assert!(prepared.bodies.is_empty());
        let ask = mesh_lines::Ask { tangent_edges: false, sources: true, tangent_joins: true };
        let edges = |item: &Placed| mesh_lines::drawn_edges(&item.body.body, &item.body.mesh(), ask);
        let groups = prepare(&placed, &shown, true, &edges, &|| false, &|| {}, &mut prepared).unwrap();
        let [Ok(group)] = groups.as_slice() else { panic!("{:?}", groups.iter().map(Result::is_ok).collect::<Vec<_>>()) };
        assert_eq!(group.tangent.iter().zip(&group.drawn).filter(|(t, d)| **t && !**d).count(), 2);
        assert_eq!(group.left_out.len(), 2);
        assert_eq!((prepared.bodies.len(), prepared.bodies.get(&(shown.bodies[0].index, true))), (1, Some(&Ok(()))));
    }

    /// A view's meshes are made once for the views of one state that ask for the same ones (#25781):
    /// the next view draws from them, a view at another chord makes its own, which are then the
    /// ones kept, and a view of another state makes its own and leaves the kept ones alone.
    #[test]
    fn views_asking_for_the_same_meshes_share_them() {
        let made = std::cell::Cell::new(0);
        let make = |_: &mut KeptMeshes| {
            made.set(made.get() + 1);
            let scene = Scene { meshes: Vec::new(), placements: Vec::new(), triangles: 0, bytes: 0, sources: true, reference_hides_model: true };
            let index = mesh_lines::index(&scene, &[]).map_err(|e| crate::EngineError::BadParams { cmd: "test".into(), msg: e.to_string() })?;
            Ok((scene, index))
        };
        let of = |chord: f64| MeshesOf {
            bodies: [0, 2]
                .map(|index| MeshPlacement { index, group: index, transform: solidcraft_doc::IDENTITY.map(|row| row.map(f64::to_bits)) })
                .into(),
            chord: chord.to_bits(),
            tangent_edges: true,
        };
        let (state, other) = (Arc::new(ModelState::default()), Arc::new(ModelState::default()));
        let mut prepared = PreparedBodies::default();
        let first = prepared.meshes(&state, of(0.05), make).unwrap().1;
        let again = prepared.meshes(&state, of(0.05), make).unwrap().1;
        assert!(made.get() == 1 && Arc::ptr_eq(&first, &again));
        prepared.meshes(&other, of(0.05), make).unwrap();
        assert!(made.get() == 2 && Arc::ptr_eq(&first, &prepared.meshes(&state, of(0.05), make).unwrap().1));
        prepared.meshes(&state, of(0.1), make).unwrap();
        prepared.meshes(&state, of(0.05), make).unwrap();
        assert_eq!(made.get(), 4);
    }

    /// Bodies are prepared side by side, each reporting as it finishes: a frame of many bodies
    /// reports every one (not one count for the whole), the groups keep the bodies' order, and a body an
    /// earlier view prepared is neither prepared nor reported again (#20484).
    #[test]
    fn many_bodies_are_prepared_side_by_side_and_each_reported() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        const COUNT: usize = 40;
        let mut s = crate::Session::default();
        for i in 0..COUNT {
            let name = format!("Box {i}");
            s.execute(
                "solid.box",
                &serde_json::json!({"length": 10 + i, "width": 5, "height": 5, "corner": [30 * i, 0, 0], "body_name": name, "operation": "new"}),
            )
            .unwrap();
        }
        let shown = crate::drawing_view::shown(&s).unwrap();
        let placed = mesh_lines::placed(&s, &shown.state, |_| true, "test").unwrap();
        let ask = mesh_lines::Ask { tangent_edges: false, sources: true, tangent_joins: true };
        let edges = |item: &Placed| mesh_lines::drawn_edges(&item.body.body, &item.body.mesh(), ask);
        let mut prepared = PreparedBodies::default();
        let reported = AtomicUsize::new(0);
        let groups = prepare(
            &placed,
            &shown,
            true,
            &edges,
            &|| false,
            &|| {
                reported.fetch_add(1, Ordering::Relaxed);
            },
            &mut prepared,
        )
        .unwrap();
        assert_eq!((groups.len(), reported.load(Ordering::Relaxed), prepared.bodies.len()), (COUNT, COUNT, COUNT));
        // Group i holds body i: the order is the bodies', not the order the workers finished in.
        let firsts: Vec<usize> = groups.iter().filter_map(|g| g.as_ref().ok().map(|g| g.first)).collect();
        assert_eq!(firsts, (0..COUNT).collect::<Vec<_>>());
        // Prepared again, nothing is made or reported.
        let again = prepare(
            &placed,
            &shown,
            true,
            &edges,
            &|| false,
            &|| {
                reported.fetch_add(1, Ordering::Relaxed);
            },
            &mut prepared,
        )
        .unwrap();
        assert_eq!((again.len(), reported.load(Ordering::Relaxed), prepared.bodies.len()), (COUNT, COUNT, COUNT));
    }

    /// A quarter of a circle of 5 round (1, 2), from 0 to 90 degrees, as a conic.
    fn quarter(clockwise: bool) -> (Vec2, Vec2, Vec2) {
        let c = Vec2::new(1.0, 2.0);
        let (a, b) = (c + Vec2::new(5.0, 0.0), c + Vec2::new(0.0, 5.0));
        if clockwise { (b, c + Vec2::new(5.0, 5.0), a) } else { (a, c + Vec2::new(5.0, 5.0), b) }
    }

    #[test]
    fn covered_picks_keep_both_quarters_of_a_circle_but_no_ellipse_or_sampled_path() {
        let (a, apex, b) = quarter(false);
        let w = FRAC_1_SQRT_2;
        let geometry = vec![Seg2::Conic { a, apex, b, w }, Seg2::Conic { a: b, apex: Vec2::new(-4.0, 7.0), b: Vec2::new(-4.0, 2.0), w }];
        let arcs: Vec<_> = covered_segments(&geometry, CurveAccuracy::Analytic).collect();
        assert_eq!(arcs.len(), 2);
        assert!(arcs[0].start().dist(a) < EPS && arcs[1].end().dist(Vec2::new(-4.0, 2.0)) < EPS);
        for arc in arcs {
            let Seg2::Arc { center, radius, sweep, .. } = arc else { panic!("expected an analytic arc") };
            assert!(center.dist(Vec2::new(1.0, 2.0)) < EPS && (radius - 5.0).abs() < EPS && (sweep - FRAC_PI_2).abs() < EPS);
        }
        let ellipse = [Seg2::Conic { a, apex, b: Vec2::new(1.0, 5.0), w }];
        assert!(covered_segments(&ellipse, CurveAccuracy::Analytic).next().is_none());
        let sampled = CurveAccuracy::Sampled { max_sample_deviation_mm: 0.01 };
        assert!(covered_segments(&[Seg2::Line { a, b }], sampled).next().is_none());
    }

    /// An uncertain span is drawn as a visible stroke and counted; a hidden span is drawn only when
    /// hidden lines are asked for. Tested here on the spans' values, because no body drawn exact can
    /// leave `hlr` uncertain through commands: only a budget run out does.
    #[test]
    fn an_uncertain_piece_is_drawn_visible_and_counted() {
        use hlr::Visibility as Seen;
        let mut uncertain = 0;
        let hidden_by = Seen::Hidden { body: 0, face: hlr::FaceId::from_raw(0) };
        let mut drawn = |visibility, hidden| shown_as(visibility, hidden, &mut uncertain);
        assert_eq!(drawn(Seen::Uncertain, false), Some(Visibility::Visible));
        assert_eq!(drawn(Seen::Uncertain, true), Some(Visibility::Visible));
        assert_eq!(drawn(hidden_by, true), Some(Visibility::Hidden));
        assert_eq!(drawn(hidden_by, false), None);
        assert_eq!(drawn(Seen::Visible, false), Some(Visibility::Visible));
        assert_eq!(uncertain, 2);
    }

    /// A quarter circle given as a conic is that arc, either way round; a quarter ellipse is not one,
    /// nor is a conic of the wrong weight.
    #[test]
    fn a_circular_conic_is_its_arc() {
        let (a, apex, b) = quarter(false);
        let Some(Seg2::Arc { center, radius, start, sweep }) = circular(a, apex, b, FRAC_1_SQRT_2) else { panic!() };
        assert!(center.dist(Vec2::new(1.0, 2.0)) < 1e-12 && (radius - 5.0).abs() < 1e-12, "{center:?} {radius}");
        assert!(start.abs() < 1e-12 && (sweep - FRAC_PI_2).abs() < 1e-12, "{start} {sweep}");
        let (a, apex, b) = quarter(true);
        let Some(Seg2::Arc { start, sweep, .. }) = circular(a, apex, b, FRAC_1_SQRT_2) else { panic!() };
        assert!((start - FRAC_PI_2).abs() < 1e-12 && (sweep + FRAC_PI_2).abs() < 1e-12, "{start} {sweep}");
        let squashed = |p: Vec2| Vec2::new(p.x, 2.0 + (p.y - 2.0) * 0.5);
        let (a, apex, b) = quarter(false);
        assert_eq!(circular(squashed(a), squashed(apex), squashed(b), FRAC_1_SQRT_2), None);
        assert_eq!(circular(a, apex, b, 0.8), None);
    }

    /// A piece of a long, flat ellipse 6 mm across, which bows 0.01 µm off its chord (the edge where a
    /// hole meets a wall leaning by 2.5 µm, #33502), is no arc: its weight's cosine matched the legs'
    /// to 1e-9 but not its angle, and the arc it made had a radius past the sheet's limit. It is drawn
    /// as its chord, which the sheet takes.
    #[test]
    fn a_flat_piece_of_ellipse_is_no_arc_of_a_huge_circle() {
        let (a, apex, b) = (Vec2::new(0.0, 0.0), Vec2::new(3.0, 1e-5), Vec2::new(6.0, 0.0));
        let w = 1.0 - 1e-10;
        let basis = solidcraft_geom::drawing_view::NamedView::Front.basis();
        let frame = ViewFrame::new(basis, "1:1".parse().unwrap(), Vec2::ZERO, Vec2::ZERO).unwrap();
        assert_eq!(circular(a, apex, b, w), None);
        let (path, _) = on_paper(&[Seg2::Conic { a, apex, b, w }], CurveAccuracy::Analytic, &frame, 0.01, false);
        assert!(solidcraft_geom::paper::check_path(&path, false).is_ok(), "{path:?}");
        let chord = frame.seg_to_paper(&Seg2::Line { a, b });
        assert!(path.first().is_some_and(|s| s.start().dist(chord.start()) < 1e-9), "{path:?}");
        assert!(path.last().is_some_and(|s| s.end().dist(chord.end()) < 1e-9), "{path:?}");
    }

    /// A genuine circular arc (or circular conic) whose paper centre or radius lies past the paper
    /// scene's coordinate limit (#34580) is drawn as chords so the sheet accepts it.
    #[test]
    fn a_huge_radius_arc_or_circular_conic_draws_as_chords_on_paper() {
        let basis = solidcraft_geom::drawing_view::NamedView::Front.basis();
        let frame = ViewFrame::new(basis, "1:1".parse().unwrap(), Vec2::ZERO, Vec2::ZERO).unwrap();
        let r = 200_000.0;
        let sweep = 20.0 / r;
        let arc = Seg2::Arc { center: Vec2::new(-r, 0.0), radius: r, start: -sweep / 2.0, sweep };
        let (path, _) = on_paper(&[arc], CurveAccuracy::Analytic, &frame, 0.01, false);
        assert!(solidcraft_geom::paper::check_path(&path, false).is_ok(), "{path:?}");
        assert!(path.iter().all(|s| matches!(s, Seg2::Line { .. })), "{path:?}");

        let half = sweep / 2.0;
        let a = arc.start();
        let b = arc.end();
        let apex = Vec2::new(r * (1.0 / half.det_cos() - 1.0), 0.0);
        let conic = Seg2::Conic { a, apex, b, w: half.det_cos() };
        let (cpath, _) = on_paper(&[conic], CurveAccuracy::Analytic, &frame, 0.01, false);
        assert!(solidcraft_geom::paper::check_path(&cpath, false).is_ok(), "{cpath:?}");
        assert!(cpath.iter().all(|s| matches!(s, Seg2::Line { .. })), "{cpath:?}");
    }

    /// A circle of radius 2 seen edge-on, cut into quarters 20 degrees out of phase with the view
    /// (#29148): each quarter is one line when it doesn't turn back and two, out to where it turns,
    /// when it does; the four run end to end and cover the whole diameter, -2 to 2, past every
    /// quarter's ends. A quarter seen face on is no edge-on conic.
    #[test]
    fn an_edge_on_circle_draws_end_to_end_over_its_whole_diameter() {
        let (r, phase, w) = (2.0, 20_f64.to_radians(), FRAC_1_SQRT_2);
        let on = |angle: f64| Vec2::new(3.0 + r * (angle - phase).det_cos(), 5.0);
        let mut path: Vec<Seg2> = Vec::new();
        let mut turned = 0;
        for k in 0..4 {
            let (from, to) = (f64::from(k) * FRAC_PI_2, f64::from(k + 1) * FRAC_PI_2);
            let apex = Vec2::new(3.0 + r * ((from + to) / 2.0 - phase).det_cos() / w, 5.0);
            let segs = edge_on(on(from), apex, on(to), w).unwrap();
            assert!(segs.iter().all(|seg| matches!(seg, Seg2::Line { .. })), "{segs:?}");
            if segs.len() == 2 {
                turned += 1;
            } else {
                assert_eq!(segs.len(), 1, "{segs:?}");
            }
            assert!(segs[0].start().dist(on(from)) < 1e-12 && segs.last().unwrap().end().dist(on(to)) < 1e-12, "{segs:?}");
            path.extend(segs);
        }
        assert_eq!(turned, 2, "the quarters holding 0 and 180 degrees of the view turn back: {path:?}");
        assert!(path.windows(2).all(|w| w[0].end().dist(w[1].start()) < 1e-12), "{path:?}");
        let xs = path.iter().flat_map(|seg| [seg.start().x, seg.end().x]);
        let (low, high) = xs.fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), x| (l.min(x), h.max(x)));
        assert!((low - 1.0).abs() < 1e-9 && (high - 5.0).abs() < 1e-9, "{low} {high}");
        assert!(path.iter().all(|seg| seg.start().y == 5.0 && seg.end().y == 5.0), "{path:?}");
        let (a, apex, b) = quarter(false);
        assert_eq!(edge_on(a, apex, b, w), None);
    }

    /// A quarter ellipse is cut into chords each within the bound, end to end from its start to its
    /// end; a bound it can't meet in 4096 chords is said.
    #[test]
    fn an_ellipse_is_cut_into_chords_within_the_bound() {
        let ellipse = Seg2::Conic { a: Vec2::new(30.0, 0.0), apex: Vec2::new(30.0, 10.0), b: Vec2::new(0.0, 10.0), w: FRAC_1_SQRT_2 };
        let mut path = Vec::new();
        assert!(chords(ellipse, 0.01, 0, &mut path));
        assert!(path.len() > 4 && path.iter().all(|s| matches!(s, Seg2::Line { .. })), "{path:?}");
        assert_eq!((path.first().map(Seg2::start), path.last().map(Seg2::end)), (Some(ellipse.start()), Some(ellipse.end())));
        for w in path.windows(2) {
            assert!(w[0].end().dist(w[1].start()) < 1e-12, "{w:?}");
        }
        // Each chord against the curve between its ends, found by the curve's own points.
        for i in 0..=400 {
            let p = ellipse.point_at(i as f64 / 400.0);
            let near = path.iter().map(|s| s.point_at(s.closest_param(p)).dist(p)).fold(f64::INFINITY, f64::min);
            assert!(near <= 0.01 + 1e-12, "{p:?} is {near} off");
        }
        assert!(!chords(ellipse, 1e-12, 0, &mut Vec::new()));
    }

    /// The quarters of one circle join into one arc, up to a whole turn; an arc of another circle,
    /// or one that doesn't go on from the last, starts again.
    #[test]
    fn arcs_of_one_circle_join() {
        let c = Vec2::new(0.0, 0.0);
        let q = |k: f64| Seg2::Arc { center: c, radius: 5.0, start: k * FRAC_PI_2, sweep: FRAC_PI_2 };
        let mut path = Vec::new();
        for k in 0..4 {
            joined(&mut path, q(k as f64));
        }
        assert_eq!(path.len(), 1);
        let Some(Seg2::Arc { sweep, .. }) = path.first() else { panic!() };
        assert!((sweep - std::f64::consts::TAU).abs() < 1e-12);
        joined(&mut path, q(0.0));
        assert_eq!(path.len(), 2, "past a whole turn");
        let mut path = vec![q(0.0)];
        joined(&mut path, Seg2::Arc { center: c, radius: 6.0, start: FRAC_PI_2, sweep: FRAC_PI_2 });
        joined(&mut path, q(3.0));
        assert_eq!(path.len(), 3);
    }

    /// Quarters whose rounded sweeps add up to a hair either side of a whole turn, as a hole's
    /// conics do (#212), join into one arc of exactly one turn: a circle, which a DXF writes as one.
    #[test]
    fn quarters_that_close_a_circle_join_into_exactly_one_turn() {
        let c = Vec2::new(0.0, 0.0);
        for (quarter, sense) in [(FRAC_PI_2.next_up(), 1.0), (FRAC_PI_2.next_down(), 1.0), (FRAC_PI_2.next_up(), -1.0), (FRAC_PI_2 - 1e-14, -1.0)] {
            let sweep = quarter * sense;
            let mut path = Vec::new();
            let mut start = 0.6131;
            for _ in 0..4 {
                joined(&mut path, Seg2::Arc { center: c, radius: 2.0, start, sweep });
                start += sweep;
            }
            let [Seg2::Arc { sweep: whole, .. }] = path.as_slice() else { panic!("{path:?}") };
            assert_eq!(*whole, std::f64::consts::TAU * sense, "quarters of {sweep}");
        }
    }

    /// A base view of a multi-body assembly (with foreground/background occlusion) produces the
    /// exact same lines each time it is drawn afresh, with the edges classified side by side (#20484).
    /// (`hlr` takes no thread count now, so the old serial run is a second fresh run.)
    #[test]
    fn base_view_lines_on_multi_body_assembly_match_serial_hlr() {
        use solidcraft_geom::drawing_view::NamedView;

        let mut s = crate::Session::default();
        for row in 0..2 {
            for col in 0..12 {
                let x = col as f64 * 16.0 + if row == 1 { 4.0 } else { 0.0 };
                let y = row as f64 * 25.0;
                s.execute(
                    "solid.box",
                    &serde_json::json!({
                        "length": 12,
                        "width": 10,
                        "height": 14 + (col % 3) * 4,
                        "corner": [x, y, 0],
                        "body_name": format!("Member {row}-{col}"),
                        "operation": "new",
                    }),
                )
                .unwrap();
            }
        }
        let shown = crate::drawing_view::shown(&s).unwrap();
        let basis = NamedView::Front.basis();
        let extents = crate::drawing_view::measure(&shown, &basis).unwrap();
        let frame = ViewFrame::new(basis, "1:2".parse().unwrap(), extents.model.center(), Vec2::new(210.0, 148.5)).unwrap();
        let request = LineRequest {
            shows: extents.model,
            hidden: true,
            reference_hidden: false,
            reference_hides_model: false,
            tangent_edges: false,
            chord_mm: super::super::CHORD_MM,
        };
        let placed = mesh_lines::placed(&s, &shown.state, |_| true, "test").unwrap();
        let ask = mesh_lines::Ask { tangent_edges: false, sources: true, tangent_joins: true };
        let edges = |item: &Placed| mesh_lines::drawn_edges(&item.body.body, &item.body.mesh(), ask);

        let parallel = super::lines(&placed, &shown, &frame, &request, WORK_BUDGET, &edges, &mut PreparedBodies::default()).unwrap();
        let serial = super::lines(&placed, &shown, &frame, &request, WORK_BUDGET, &edges, &mut PreparedBodies::default()).unwrap();

        assert_eq!(parallel.drawn.len(), 24);
        assert!(parallel.drawn.iter().all(Result::is_ok));
        assert_eq!(parallel.drawn, serial.drawn);
        assert_eq!(parallel.split, serial.split);
        assert_eq!(parallel.covered, serial.covered);
        assert_eq!(parallel.uncertain, serial.uncertain);
    }

    /// A quarter turn and the quarter back along the same circle do not join. They stay two arcs,
    /// not one arc of sweep 0.
    #[test]
    fn opposing_arcs_on_one_circle_do_not_join() {
        let c = Vec2::new(0.0, 0.0);
        let mut path = vec![Seg2::Arc { center: c, radius: 5.0, start: 0.0, sweep: FRAC_PI_2 }];
        joined(&mut path, Seg2::Arc { center: c, radius: 5.0, start: FRAC_PI_2, sweep: -FRAC_PI_2 });
        assert_eq!(
            path,
            vec![
                Seg2::Arc { center: c, radius: 5.0, start: 0.0, sweep: FRAC_PI_2 },
                Seg2::Arc { center: c, radius: 5.0, start: FRAC_PI_2, sweep: -FRAC_PI_2 },
            ]
        );
    }

    /// An opposing arc does not shorten the one it meets. Half a turn, then a quarter back on the
    /// same circle, stays two arcs and the first sweep is still half a turn.
    #[test]
    fn an_opposing_arc_does_not_shorten_the_first() {
        let c = Vec2::new(0.0, 0.0);
        let half = std::f64::consts::PI;
        let mut path = vec![Seg2::Arc { center: c, radius: 5.0, start: 0.0, sweep: half }];
        joined(&mut path, Seg2::Arc { center: c, radius: 5.0, start: half, sweep: -FRAC_PI_2 });
        assert_eq!(
            path,
            vec![Seg2::Arc { center: c, radius: 5.0, start: 0.0, sweep: half }, Seg2::Arc { center: c, radius: 5.0, start: half, sweep: -FRAC_PI_2 },]
        );
    }

    /// Sweeps of opposite sign do not continue each other, and a sweep of zero does not continue,
    /// even on one circle when the second arc starts where the first ends.
    #[test]
    fn opposing_sweeps_do_not_continue() {
        let c = Vec2::new(0.0, 0.0);
        let arc = |start: f64, sweep: f64| (c, 5.0, start, sweep);
        assert_eq!(
            [
                continues(arc(0.0, FRAC_PI_2), arc(FRAC_PI_2, -FRAC_PI_2)),
                continues(arc(0.0, std::f64::consts::PI), arc(std::f64::consts::PI, -FRAC_PI_2)),
                continues(arc(0.0, FRAC_PI_2), arc(FRAC_PI_2, 0.0)),
            ],
            [false, false, false]
        );
    }

    /// Joining a sweep to one of the opposite sign, or to a zero sweep, is refused: not sweep 0
    /// and not a shortened sweep.
    #[test]
    fn joined_sweep_of_opposing_or_zero_sweeps_is_none() {
        assert_eq!(
            [joined_sweep(FRAC_PI_2, -FRAC_PI_2), joined_sweep(std::f64::consts::PI, -FRAC_PI_2), joined_sweep(FRAC_PI_2, 0.0)],
            [None, None, None]
        );
    }

    /// Quarters of one sense still join. Two of sweep +pi/2 become one arc of sweep pi, and two of
    /// sweep -pi/2 become one arc of sweep -pi.
    #[test]
    fn same_direction_quarters_still_join_into_half_a_turn() {
        let c = Vec2::new(0.0, 0.0);
        let mut path = Vec::new();
        joined(&mut path, Seg2::Arc { center: c, radius: 5.0, start: 0.0, sweep: FRAC_PI_2 });
        joined(&mut path, Seg2::Arc { center: c, radius: 5.0, start: FRAC_PI_2, sweep: FRAC_PI_2 });
        assert_eq!(path, vec![Seg2::Arc { center: c, radius: 5.0, start: 0.0, sweep: std::f64::consts::PI }]);
        let mut path = Vec::new();
        joined(&mut path, Seg2::Arc { center: c, radius: 5.0, start: 0.0, sweep: -FRAC_PI_2 });
        joined(&mut path, Seg2::Arc { center: c, radius: 5.0, start: -FRAC_PI_2, sweep: -FRAC_PI_2 });
        assert_eq!(path, vec![Seg2::Arc { center: c, radius: 5.0, start: 0.0, sweep: -std::f64::consts::PI }]);
    }

    /// A sum within 1e-9 of one full turn, on either side and in either sense, is exactly +2pi or -2pi.
    /// In f64 both `|(TAU + 1e-9) - TAU|` and `|(TAU - 1e-9) - TAU|` are 1.000000082740371e-9,
    /// which is greater than 1e-9.
    #[test]
    fn a_sum_within_1e_9_of_one_turn_is_exactly_one_turn() {
        let tau = std::f64::consts::TAU;
        assert_eq!(
            [
                joined_sweep(tau / 2.0, tau / 2.0 - 1e-9),
                joined_sweep(tau / 2.0, tau / 2.0 + 1e-9),
                joined_sweep(-tau / 2.0, -tau / 2.0 + 1e-9),
                joined_sweep(-tau / 2.0, -tau / 2.0 - 1e-9),
            ],
            [Some(tau), Some(tau), Some(-tau), Some(-tau)]
        );
    }

    /// A sum clearly past one turn stays refused. A sum clearly short of the 1e-9 window is kept
    /// as that sum, not snapped to a full turn.
    #[test]
    fn a_sum_clearly_past_one_turn_is_refused_and_one_clearly_short_is_kept() {
        let tau = std::f64::consts::TAU;
        assert_eq!(joined_sweep(tau / 2.0, tau / 2.0 + 1e-8), None);
        let sum = tau / 2.0 + (tau / 2.0 - 1e-8);
        assert_eq!(joined_sweep(tau / 2.0, tau / 2.0 - 1e-8), Some(sum));
    }
}
