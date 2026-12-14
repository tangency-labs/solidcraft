//! A drawing view's exact lines (W07 V8, #5866): the shown bodies that `hlr` can draw from their
//! records, with their visibility worked out on the exact curves and surfaces. The edges drawn,
//! and whether each is a tangent edge, come from the caller ([`Edges`]) by the view's one rule
//! ([`mesh_lines::drawn_edges`]), so a view draws the same edges either way; `hlr` decides only
//! where each is seen.
//!
//! A body is drawn exact unless one of [`Fallback`]'s reasons holds; the caller draws the rest from
//! the mesh projection, which tests them against every shown body, as before. An edge of a body
//! drawn exact that `hlr` doesn't draw (a split between two faces of one surface) comes from the
//! mesh projection alone ([`Exact::split`]). Reference parts follow
//! the mesh projection's rule: their lines are tested against everything, and the model's see
//! through them unless the view says they hide it. So their lines come from a second `hlr` call
//! with them in the scene.
//!
//! A view that hides tangent edges still closes an outline across one (#26614): a silhouette that
//! ends with no other silhouette to meet, on a tangent edge, goes on along the seen part of that
//! edge until it meets another silhouette's end or comes back round ([`carried`]), as a filleted
//! hole's rim or a filleted boss's base in a pictorial view. What it goes on along is drawn as
//! that silhouette, so the closed outline is one line role and one weight. Where those edges are
//! seen comes from a second `hlr` call with those bodies' tangent edges kept ([`Calls::carry`]);
//! every other tangent edge stays out.
//!
//! A sheet's views lend each other the bodies they prepare for `hlr` ([`PreparedBodies`], #13218):
//! preparing doesn't depend on the view, so each body is prepared once for the sheet, and both of a
//! view's `hlr` calls use it.

use cad_geom::det::DetMath;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use cad_values::{Seg2, Vec2, Vec3};
use solidcraft_doc::ModelState;
use solidcraft_geom::drawing_view::ViewFrame;
use solidcraft_geom::prelude::*;
use solidcraft_geom::section::CurveAccuracy;
use solidcraft_geom::{Aabb2, EPS, Similarity2};
use solidcraft_kernel::api::record::brep::Brep;
use solidcraft_kernel::hlr::{self, HlrError, Source, Visibility};

use super::lines::{LineRequest, Piece, ViewLine, continues, joined_sweep, on_arc, within};
use super::{SectionEdges, ShownSet};
use crate::mesh_lines::{self, Index, KeptMeshes, Placed, Scene, Stage};

/// The edges the view draws of a body, in its record's order, and which of them are tangent edges.
pub(super) type Edges<'a> = dyn Fn(&Placed) -> (Vec<bool>, Vec<bool>) + Sync + 'a;

/// Why a shown body's lines come from the mesh instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fallback {
    /// A mesh body: it has no record to draw from.
    MeshBody,
    /// A face `hlr` doesn't draw exactly: a freeform face, or a trim it can't classify.
    Unsupported,
    /// The body's record, or its edge numbers, couldn't be read for `hlr`.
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
    /// Pieces drawn by another piece, left out.
    pub covered: usize,
    /// Pieces whose visibility `hlr` couldn't tell, drawn as visible.
    pub uncertain: usize,
    /// Bodies this view prepared for `hlr`; an earlier view of the sheet lent it the rest.
    pub prepared: usize,
    /// Scenes this view had `hlr` draw; it took the rest as `hlr` drew them before.
    pub scenes: usize,
    pub prepare_ms: f64,
    pub projection_ms: f64,
    pub occlusion_ms: f64,
}

/// One placement group's prepared body, and the edges the view draws of it and their tangent flags.
#[derive(Clone)]
struct Group {
    def: Option<usize>,
    drawn: Arc<[bool]>,
    tangent: Arc<[bool]>,
}

impl Group {
    fn edge_bytes(&self) -> usize {
        self.drawn.len().saturating_add(self.tangent.len())
    }
}

/// The bodies one shown set's views have prepared for `hlr`, with [`options`]: each body is prepared
/// when the first view that shows it asks, and lent to the views after it that treat tangent edges
/// alike (a view hiding them leaves them out of the body, so none covers a line on it). A view of another model
/// state prepares its own and lends nothing. A cancelled prepare leaves nothing behind.
#[derive(Default)]
pub struct PreparedBodies {
    state: Option<Arc<ModelState>>,
    defs: Vec<hlr::Prepared>,
    /// Per body, by its index among the state's bodies and whether its views hide tangent edges: its
    /// edge flags and its optional index in `defs`, or why it can't be drawn exact.
    bodies: BTreeMap<(usize, bool), std::result::Result<Group, Fallback>>,
    /// The meshes the last view that drew bodies from the mesh drew them from, with what finds
    /// their lines whatever the view: a view that asks for the same ones draws from them.
    meshes: Option<(MeshesOf, Scene, Arc<Index>)>,
    /// The bodies' meshes, each kept on its own: a design change meshes only the bodies it changed.
    body_meshes: KeptMeshes,
    /// What `hlr` drew of scenes of these bodies, the latest last ([`FoundOf`]): a view that asks
    /// for a scene again, at another scale or in another style, draws from it.
    found: Vec<(FoundOf, Arc<hlr::Drawing>)>,
    /// Per body, by its index among the state's bodies, its index in `defs` prepared with no tangent
    /// edge left out, for a view hiding them to see where a silhouette goes on along one
    /// ([`with_tangent_edges`], #26614), or why it can't be drawn exact. Kept apart from `bodies`,
    /// whose edge flags are a view's that draws tangent edges.
    tangent_kept: BTreeMap<usize, std::result::Result<usize, Fallback>>,
}

/// What a sheet keeps between drawings, by kind, in the order it lets go of them when it keeps too
/// much ([`PreparedBodies::shrink`]): what is quickest to make again for the bytes it holds goes first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeptKind {
    /// What finds the lines of the bodies' meshes: welding and sorting them again is quick.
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
/// index among the state's bodies, the index of the body its geometry is prepared from, and where
/// it is from that one, in bits), prepared with their tangent edges left out or not, seen along the
/// view's axes (their bits), with `hlr`'s options (as they print). Neither the view's scale nor
/// what it shows of the lines comes into it.
#[derive(Clone, PartialEq, Eq)]
struct FoundOf {
    bodies: Vec<(usize, usize, Vec<u64>)>,
    hides: bool,
    kept: Vec<usize>,
    axes: [u64; 6],
    opts: String,
}

/// Which meshes a view's mesh projection draws from: the shown bodies, by their index among the
/// state's bodies and in the shown set's order, at a chord (model millimetres, its bits), with the
/// tangent edges drawn or not.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct MeshesOf {
    pub bodies: Vec<usize>,
    pub chord: u64,
    pub tangent_edges: bool,
}

impl PreparedBodies {
    /// The lines `hlr` drew that are kept at most, over all the scenes kept: the oldest scene goes first.
    pub(crate) const KEPT_LINES: usize = 400_000;
    /// The heap retained for prepared bodies and their edge flags once no view waits
    /// ([`Self::rest`]). [`hlr::Prepared::heap_bytes`] estimates the prepared bodies' heap. A face's trim is sampled
    /// whatever the face's size, so the faces alone don't say: a 2,244-body assembly whose faces were
    /// well under a count of 200,000 kept about 7.5 GB.
    pub(crate) const KEPT_BYTES: usize = 256 << 20;

    /// Whether these are, or can now become, the bodies of `state`.
    fn serves(&mut self, state: &Arc<ModelState>) -> bool {
        Arc::ptr_eq(self.state.get_or_insert_with(|| state.clone()), state)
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

    /// Lets go of what only a view still to draw is worth keeping for: the meshes as a scene (each
    /// body's stays, [`KeptMeshes`]), and the prepared bodies when they hold more than [`Self::KEPT_BYTES`]. What stays serves the next view of this model
    /// state without preparing a body again or asking `hlr` for a scene it drew: a view whose scale
    /// or style changes, or a view added to the sheet.
    pub fn rest(&mut self) {
        self.rest_within(Self::KEPT_BYTES);
    }

    /// [`PreparedBodies::rest`], keeping the prepared bodies while they hold at most `most` bytes.
    fn rest_within(&mut self, most: usize) {
        self.meshes = None;
        if self.retained_body_bytes() > most {
            self.defs = Vec::new();
            self.tangent_kept.retain(|_, def| def.is_err());
            // Edge flags can serve projections that outlive their expensive trim data.
            let mut left = most;
            self.bodies.retain(|_, body| match body {
                Ok(group) => {
                    group.def = None;
                    let Some(remaining) = left.checked_sub(group.edge_bytes()) else { return false };
                    left = remaining;
                    true
                }
                Err(_) => true,
            });
        }
    }

    fn retained_body_bytes(&self) -> usize {
        self.defs
            .iter()
            .map(hlr::Prepared::heap_bytes)
            .chain(self.bodies.values().filter_map(|body| body.as_ref().ok().map(Group::edge_bytes)))
            .fold(0usize, usize::saturating_add)
    }

    /// The heap what is kept of `kind` holds once these rest.
    pub(crate) fn kept_bytes(&self, kind: KeptKind) -> usize {
        match kind {
            KeptKind::Index => self.body_meshes.index.bytes(),
            KeptKind::Meshes => self.body_meshes.bytes(),
            KeptKind::Prepared => self.retained_body_bytes(),
            KeptKind::Found => self.found.iter().map(|(_, drawing)| found_bytes(drawing)).fold(0, usize::saturating_add),
        }
    }

    /// Lets go of what is kept of `kind` until it holds at most `most` bytes: the oldest meshes,
    /// indexes and scenes first, and the prepared bodies all at once (their edge flags stay while
    /// they fit, as [`PreparedBodies::rest`] keeps them).
    pub(crate) fn shrink(&mut self, kind: KeptKind, most: usize) {
        match kind {
            KeptKind::Index => self.body_meshes.index.trim(most),
            KeptKind::Meshes => self.body_meshes.trim(most),
            KeptKind::Prepared => self.rest_within(most),
            KeptKind::Found => {
                let mut bytes = self.kept_bytes(KeptKind::Found);
                while bytes > most && !self.found.is_empty() {
                    bytes = bytes.saturating_sub(found_bytes(&self.found.remove(0).1));
                }
            }
        }
    }

    /// Retained HLR work, counted across the section caches as well as within each one.
    pub(crate) fn retained_hlr(&self) -> (usize, usize) {
        let bytes = self.retained_body_bytes();
        let lines = self.found.iter().map(|(_, drawing)| drawing.lines.len()).fold(0, usize::saturating_add);
        (bytes, lines)
    }

    /// Keeps `drawing` as what `hlr` drew for `of`, within [`Self::KEPT_LINES`].
    fn keep_found(found: &mut Vec<(FoundOf, Arc<hlr::Drawing>)>, of: FoundOf, drawing: Arc<hlr::Drawing>) {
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
    /// stays prepared, or stays known as one `hlr` can't draw. A scene stays as `hlr` drew it when
    /// every body in it does. The meshes go as a scene, and so does what was prepared or meshed of
    /// bodies that changed.
    pub fn carry(&mut self, state: &Arc<ModelState>) {
        let Some(old) = self.state.clone().filter(|old| !Arc::ptr_eq(old, state)) else { return };
        self.meshes = None;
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
        let mut defs = Vec::new();
        let mut moved: BTreeMap<usize, usize> = BTreeMap::new();
        let mut taken: Vec<Option<hlr::Prepared>> = std::mem::take(&mut self.defs).into_iter().map(Some).collect();
        self.bodies = std::mem::take(&mut self.bodies)
            .into_iter()
            .filter_map(|((index, hides), def)| {
                let now = same(index)?;
                let def = match def {
                    Ok(mut group) => {
                        if let Some(def) = group.def {
                            let to = match moved.get(&def) {
                                Some(to) => *to,
                                None => {
                                    defs.push(taken.get_mut(def)?.take()?);
                                    moved.insert(def, defs.len() - 1);
                                    defs.len() - 1
                                }
                            };
                            group.def = Some(to);
                        }
                        Ok(group)
                    }
                    Err(why) => Err(why),
                };
                Some(((now, hides), def))
            })
            .collect();
        self.defs = defs;
        // Prepared again when a view asks: their indices in `defs` moved.
        self.tangent_kept.clear();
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

/// What a view asks of `hlr`: every edge it can draw (the view's rule picks which are kept), no
/// freeform faces (their bodies fall back), on the meshes' own worker cap, within `hlr`'s budgets.
pub(super) fn options() -> hlr::Options {
    hlr::Options { tangent_edges: true, freeform: false, threads: mesh_lines::WORKERS, ..hlr::Options::default() }
}

/// The exact lines of the bodies `placed` holds, one per shown body of `shown` and in its order, in
/// the view `frame` places on paper, as `request` asks, with `hlr`'s `opts` ([`options`]) and the
/// `edges` the view draws. Bodies come from `prepared` when an earlier view prepared them, and those
/// this view prepares are kept there. `None` when cancelled.
pub(super) fn lines(
    placed: &[Placed],
    shown: &ShownSet,
    frame: &ViewFrame,
    request: &LineRequest,
    opts: &hlr::Options,
    edges: &Edges,
    prepared: &mut PreparedBodies,
) -> Option<Exact> {
    let started = web_time::Instant::now();
    let stage = Stage::new("hidden_lines", placed.len());
    let cancel = || stage.check().is_err();
    let mut own = PreparedBodies::default();
    let prepared = if prepared.serves(&shown.state) { prepared } else { &mut own };
    // `replay`: draw only from what `hlr` drew before, unless every group still holds its body.
    let draw = |groups: &[std::result::Result<Group, Fallback>],
                prepared: &mut PreparedBodies,
                replay: bool,
                made|
     -> std::result::Result<Exact, DrawError> {
        let whole = !replay || groups.iter().all(|g| !matches!(g, Ok(Group { def: None, .. })));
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
                    solidcraft_kernel::map_on_threads(placed, mesh_lines::WORKERS, |item| view_box(item, &basis))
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
            covered: 0,
            uncertain: 0,
            prepared: made,
            scenes: 0,
            prepare_ms,
            projection_ms: 0.0,
            occlusion_ms: 0.0,
        };
        // `hlr` measures x and y from the world origin, the view's plane from the basis's origin.
        let Some(shift) = Similarity2::new(1.0, 0.0, Vec2::new(-basis.origin.dot(basis.x), -basis.origin.dot(basis.y))) else {
            refuse(&mut exact, |_| true);
            return Ok(exact);
        };
        let indices: Vec<usize> = shown.bodies.iter().map(|b| b.index).collect();
        // Groups are numbered in the order of their first bodies.
        let firsts: Vec<usize> = placed.iter().zip(&indices).filter(|(item, _)| item.first).map(|(_, index)| *index).collect();
        let calls = Calls {
            groups,
            placed,
            indices: &indices,
            firsts: &firsts,
            reference: &reference,
            frame,
            request,
            opts,
            view: hlr::View { x: basis.x, y: basis.y, d: basis.y.cross(basis.x) },
            shift,
            clip: reference.contains(&false).then_some(request.shows),
            model_chord: request.chord_mm / frame.scale().factor(),
        };
        // The model's lines, tested against the model, and against the reference parts when they hide it.
        let model: Vec<usize> = (0..placed.len()).filter(|i| !reference[*i] || request.reference_hides_model).collect();
        let mut carries = Vec::new();
        calls.draw(whole.then_some(prepared.defs.as_slice()), &mut prepared.found, &model, false, &cancel, &mut exact, &mut carries)?;
        // The reference parts' own lines, tested against everything: every reference part, first, so one
        // on a model line keeps all of it, then each model body that may hide one drawn exact.
        let drawn_exact: Vec<usize> = (0..placed.len()).filter(|i| reference[*i] && exact.drawn.get(*i).is_some_and(Result::is_ok)).collect();
        if !drawn_exact.is_empty() {
            let hides_one = |i: usize| drawn_exact.iter().any(|r| may_hide(boxes().get(i).copied().flatten(), boxes().get(*r).copied().flatten()));
            let (parts, others): (Vec<usize>, Vec<usize>) = (0..placed.len()).partition(|i| reference[*i]);
            let scene: Vec<usize> = parts.into_iter().chain(others.into_iter().filter(|i| hides_one(*i))).collect();
            calls.draw(whole.then_some(prepared.defs.as_slice()), &mut prepared.found, &scene, true, &cancel, &mut exact, &mut carries)?;
        }
        // Where a silhouette ends with no other silhouette to meet, it goes on along the seen part
        // of a tangent edge the view leaves out (#26614): `hlr` draws the scene again with those
        // bodies' tangent edges kept, only to see where those edges are seen.
        if !carries.is_empty() {
            // Per group with open ends, how many edges its body has.
            let wanted: BTreeMap<usize, usize> = carries
                .iter()
                .flat_map(|carry| carry.open.keys())
                .filter_map(|i| Some((placed.get(*i)?.group, calls.group(*i)?.drawn.len())))
                .collect();
            let at = web_time::Instant::now();
            let (kept, made) = with_tangent_edges(placed, shown, opts, &wanted, &cancel, prepared).ok_or(DrawError::Cancelled)?;
            exact.prepared += made;
            exact.prepare_ms += at.elapsed().as_secs_f64() * 1000.;
            for carry in &carries {
                calls.carry(whole.then_some(prepared.defs.as_slice()), &mut prepared.found, &kept, carry, &cancel, &mut exact)?;
            }
        }
        Ok(exact)
    };

    stage.check().ok()?;
    let hides = !request.tangent_edges;
    // Try the retained model-space projections before rebuilding any evicted trim data.
    if let Some(groups) = placed
        .iter()
        .enumerate()
        .filter(|(_, item)| item.first)
        .map(|(i, _)| prepared.bodies.get(&(shown.bodies.get(i)?.index, hides)).cloned())
        .collect::<Option<Vec<_>>>()
    {
        match draw(&groups, prepared, true, 0) {
            Ok(exact) => {
                stage.advance(placed.len()).ok()?;
                return Some(exact);
            }
            Err(DrawError::Cancelled) => return None,
            Err(DrawError::CacheMiss) => {}
        }
    }

    let made = prepared.defs.len();
    let groups = prepare(
        placed,
        shown,
        opts,
        hides,
        edges,
        &cancel,
        &|| {
            let _ = stage.advance(1);
        },
        prepared,
    )?;
    let made = prepared.defs.len() - made;
    let exact = draw(&groups, prepared, false, made).ok()?;
    stage.advance(placed.len()).ok()?;
    Some(exact)
}

enum DrawError {
    Cancelled,
    CacheMiss,
}

/// What a view's `hlr` calls share. The prepared bodies and what `hlr` drew before are lent to
/// each call, so that a view can prepare more between its calls ([`with_tangent_edges`]).
struct Calls<'a> {
    groups: &'a [std::result::Result<Group, Fallback>],
    placed: &'a [Placed<'a>],
    /// Per shown body, its index among the state's bodies.
    indices: &'a [usize],
    /// Per placement group, the index among the state's bodies of its first body, whose geometry
    /// the group shares.
    firsts: &'a [usize],
    /// Per shown body, whether it is a reference part.
    reference: &'a [bool],
    frame: &'a ViewFrame,
    request: &'a LineRequest,
    opts: &'a hlr::Options,
    view: hlr::View,
    /// From `hlr`'s screen millimetres to the view's plane.
    shift: Similarity2,
    /// What reference lines are cut to: what the view's boundary holds, when it shows model parts too
    /// (only then can they reach past it).
    clip: Option<Aabb2>,
    /// The view's chord in model millimetres.
    model_chord: f64,
}

impl Calls<'_> {
    /// The prepared group of shown body `i`, when `hlr` can draw it.
    fn group(&self, i: usize) -> Option<&Group> {
        self.placed.get(i).and_then(|item| self.groups.get(item.group)).and_then(|g| g.as_ref().ok())
    }

    /// One `hidden_lines` call, its scene each of `members` that `hlr` can draw, in that order, of
    /// the bodies `defs` holds: the lines of the members still drawn exact that are reference parts,
    /// or not, as `of_reference` says. When the view hides tangent edges, a scene where a silhouette
    /// ends with no other to meet is added to `carries`, for [`Calls::carry`]. A replay with a
    /// missing projection asks the caller to prepare bodies and retry.
    #[allow(clippy::too_many_arguments)]
    fn draw(
        &self,
        defs: Option<&[hlr::Prepared]>,
        found: &mut Vec<(FoundOf, Arc<hlr::Drawing>)>,
        members: &[usize],
        of_reference: bool,
        cancel: &(dyn Fn() -> bool + Sync),
        exact: &mut Exact,
        carries: &mut Vec<Carry>,
    ) -> std::result::Result<(), DrawError> {
        let keep: Vec<bool> =
            (0..self.placed.len()).map(|i| self.reference.get(i) == Some(&of_reference) && exact.drawn.get(i).is_some_and(Result::is_ok)).collect();
        let shown_at: Vec<usize> = members.iter().copied().filter(|&i| self.group(i).is_some()).collect();
        if !shown_at.iter().any(|i| keep.get(*i) == Some(&true)) {
            return Ok(());
        }
        let Some(found) = self.hlr_drawing(defs, found, &shown_at, &BTreeMap::new(), cancel, exact)? else {
            refuse(exact, |i| keep.get(i) == Some(&true));
            return Ok(());
        };
        // A drawable edge without an HLR line goes to the mesh. This includes seams and curved
        // edges trimmed along a jog.
        let mut has_line: Vec<Vec<bool>> = shown_at.iter().map(|i| self.group(*i).map_or(Vec::new(), |g| vec![false; g.drawn.len()])).collect();
        for line in &found.lines {
            if let (Source::Edge { edge, .. }, Some(seen)) = (line.source, has_line.get_mut(line.placement))
                && let Some(slot) = seen.get_mut(edge)
            {
                *slot = true;
            }
        }
        for (at, i) in shown_at.iter().enumerate().filter(|(_, i)| keep.get(**i) == Some(&true)) {
            let (Some(g), Some(seen)) = (self.group(*i), has_line.get(at)) else { continue };
            let unseen = g.drawn.iter().zip(seen).enumerate().filter(|(_, (drawn, seen))| **drawn && !**seen);
            exact.split.extend(unseen.map(|(edge, _)| (*i, edge)));
        }
        let hidden = if of_reference { self.request.reference_hidden } else { self.request.hidden };
        let clip = self.clip.filter(|_| of_reference);
        for line in &found.lines {
            let Some(&i) = shown_at.get(line.placement).filter(|i| keep.get(**i) == Some(&true)) else { continue };
            let Some(g) = self.group(i) else { continue };
            let source = match line.source {
                Source::Edge { edge, .. } if g.drawn.get(edge) == Some(&true) => Source::Edge { edge, tangent: g.tangent.get(edge) == Some(&true) },
                Source::Edge { .. } => continue,
                silhouette @ Source::Silhouette { .. } => silhouette,
            };
            let Some(Ok(lines)) = exact.drawn.get_mut(i) else { continue };
            let mut pieces = Vec::with_capacity(line.pieces.len());
            for piece in &line.pieces {
                let Some(visibility) = shown_as(piece.visibility, piece.covered, hidden, &mut exact.covered, &mut exact.uncertain) else {
                    continue;
                };
                // An edge seen end on is a point on the lines that meet at its ends, so `hlr` gives it
                // as covered; a piece with no length left is dropped with the paper scene's strokes.
                self.pieces(&piece.geometry, piece.accuracy, visibility, clip, &mut pieces);
            }
            if !pieces.is_empty() {
                lines.push(ViewLine { shown: i, reference: of_reference, source, pieces });
            }
        }
        if !self.request.tangent_edges {
            let open = self.open(&found, &shown_at, &keep);
            if !open.is_empty() {
                carries.push(Carry { of_reference, shown_at, open });
            }
        }
        Ok(())
    }

    /// What `hlr` draws of the scene of `shown_at` (shown bodies it can draw, in that order): each
    /// placed with its group's body in `defs`, or with the body `kept` names for its group (prepared
    /// with its tangent edges kept). The scene is the same at any scale and whatever the view shows
    /// of its lines, so `hlr` draws it once for a model state: the view drawn again takes what it
    /// drew from `found` (#25781). `Ok(None)` when `hlr` refuses it; a replay that must draw it
    /// asks the caller to prepare bodies and retry.
    fn hlr_drawing(
        &self,
        defs: Option<&[hlr::Prepared]>,
        found: &mut Vec<(FoundOf, Arc<hlr::Drawing>)>,
        shown_at: &[usize],
        kept: &BTreeMap<usize, usize>,
        cancel: &(dyn Fn() -> bool + Sync),
        exact: &mut Exact,
    ) -> std::result::Result<Option<Arc<hlr::Drawing>>, DrawError> {
        let mut scene = Vec::with_capacity(shown_at.len());
        let mut bodies = Vec::with_capacity(shown_at.len());
        let mut tangents = Vec::new();
        for (at, &i) in shown_at.iter().enumerate() {
            let (Some(item), Some(g)) = (self.placed.get(i), self.group(i)) else { return Ok(None) };
            let (Some(index), Some(first)) = (self.indices.get(i), self.firsts.get(item.group)) else { return Ok(None) };
            let body = match kept.get(&item.group) {
                Some(def) => {
                    tangents.push(at);
                    Some(*def)
                }
                None => g.def,
            };
            let column = |c: usize| item.transform.get(c).map_or(Vec3::ZERO, |c| Vec3::new(c[0], c[1], c[2]));
            scene.push(body.map(|body| hlr::Placement { body, rotation: [column(0), column(1), column(2)], translation: column(3) }));
            bodies.push((*index, *first, item.transform.iter().flatten().map(|v| v.to_bits()).collect()));
        }
        let of = FoundOf {
            bodies,
            hides: !self.request.tangent_edges,
            kept: tangents,
            axes: [self.view.x, self.view.y].map(|v| [v.x, v.y, v.z].map(f64::to_bits)).concat().try_into().unwrap_or_default(),
            opts: format!("{:?}", self.opts),
        };
        if let Some(drawn) = found.iter().find(|(before, _)| *before == of).map(|(_, drawing)| drawing.clone()) {
            return Ok(Some(drawn));
        }
        let defs = defs.ok_or(DrawError::CacheMiss)?;
        let Some(scene) = scene.into_iter().collect::<Option<Vec<_>>>() else { return Ok(None) };
        let drawn = match hlr::hidden_lines(defs, &scene, &self.view, self.opts, cancel) {
            Ok(drawn) => Arc::new(drawn),
            Err(HlrError::Cancelled) => return Err(DrawError::Cancelled),
            Err(_) => return Ok(None),
        };
        let [traced, crossed, classified, covered] = drawn.stats.phase_ms;
        exact.projection_ms += traced + crossed;
        exact.occlusion_ms += classified + covered;
        exact.scenes += 1;
        PreparedBodies::keep_found(found, of, drawn.clone());
        Ok(Some(drawn))
    }

    /// `geometry` (on `hlr`'s screen) added to `pieces` as the view draws it at `visibility`: on the
    /// view's plane, cut to what its boundary holds when `clip` says, and on paper ([`on_paper`]).
    fn pieces(&self, geometry: &[Seg2], accuracy: CurveAccuracy, visibility: Visibility, clip: Option<Aabb2>, pieces: &mut Vec<Piece>) {
        let geometry: Vec<Seg2> = geometry.iter().map(|seg| seg.similar(&self.shift)).collect();
        let runs = match clip {
            Some(area) => clipped(&geometry, &area, self.model_chord),
            None => vec![(geometry, false)],
        };
        for (run, chorded) in runs {
            let (path, accuracy) = on_paper(&run, accuracy, self.frame, self.request.chord_mm, chorded);
            pieces.push(Piece { visibility, path, accuracy });
        }
    }

    /// Per shown body of the scene `shown_at` that `keep` keeps and that has tangent edges the view
    /// leaves out, the ends of its silhouettes in `found` that no other meets ([`open_ends`]).
    fn open(&self, found: &hlr::Drawing, shown_at: &[usize], keep: &[bool]) -> BTreeMap<usize, Vec<End>> {
        let mut lines: Vec<Vec<&hlr::Line>> = vec![Vec::new(); shown_at.len()];
        for line in found.lines.iter().filter(|line| matches!(line.source, Source::Silhouette { .. })) {
            if let Some(of) = lines.get_mut(line.placement) {
                of.push(line);
            }
        }
        let mut open = BTreeMap::new();
        for (&i, of) in shown_at.iter().zip(&lines) {
            let Some(g) = self.group(i).filter(|_| keep.get(i) == Some(&true) && !of.is_empty()) else { continue };
            if !g.tangent.iter().zip(g.drawn.iter()).any(|(t, d)| *t && !*d) {
                continue;
            }
            let ends = open_ends(of, self.model_chord);
            if !ends.is_empty() {
                open.insert(i, ends);
            }
        }
        open
    }

    /// The tangent edges the view leaves out that `carry`'s open silhouette ends go on along
    /// ([`carried`]), added to the lines of their bodies, seen. `hlr` draws `carry`'s scene again
    /// with the bodies `kept` names for their groups (prepared with their tangent edges kept) in
    /// place of those bodies' groups, the rest as before: only those edges are read from it, where
    /// they are seen. `None` when cancelled.
    fn carry(
        &self,
        defs: Option<&[hlr::Prepared]>,
        found: &mut Vec<(FoundOf, Arc<hlr::Drawing>)>,
        kept: &BTreeMap<usize, usize>,
        carry: &Carry,
        cancel: &(dyn Fn() -> bool + Sync),
        exact: &mut Exact,
    ) -> std::result::Result<(), DrawError> {
        // Only the bodies with open ends are drawn with their tangent edges, each with all of its edges.
        let kept: BTreeMap<usize, usize> =
            carry.open.keys().filter_map(|i| self.placed.get(*i)).filter_map(|item| Some((item.group, *kept.get(&item.group)?))).collect();
        if kept.is_empty() {
            return Ok(());
        }
        let Some(found) = self.hlr_drawing(defs, found, &carry.shown_at, &kept, cancel, exact)? else { return Ok(()) };
        let mut lines: Vec<Vec<&hlr::Line>> = vec![Vec::new(); carry.shown_at.len()];
        for line in &found.lines {
            if let (Source::Edge { .. }, Some(of)) = (line.source, lines.get_mut(line.placement)) {
                of.push(line);
            }
        }
        let clip = self.clip.filter(|_| carry.of_reference);
        for (&i, of) in carry.shown_at.iter().zip(&lines) {
            let (Some(ends), Some(item), Some(g)) = (carry.open.get(&i), self.placed.get(i), self.group(i)) else { continue };
            if !kept.contains_key(&item.group) {
                continue;
            }
            let left_out = |edge: usize| g.tangent.get(edge) == Some(&true) && g.drawn.get(edge) != Some(&true);
            let rims: Vec<Rim> = of
                .iter()
                .filter_map(|line| match line.source {
                    Source::Edge { edge, .. } if left_out(edge) => Some(Rim::of(line)),
                    _ => None,
                })
                .collect();
            // What goes on from a silhouette is drawn as that silhouette, the face's outline, seen:
            // the same line role, so the same weight, layer and name on the sheet, in the
            // snapshot, the picks and every export, and the closed rim reads as one outline.
            let mut by_face: BTreeMap<usize, Vec<Piece>> = BTreeMap::new();
            for run in carried(&rims, ends, self.model_chord) {
                let Some(face) = ends.get(run.end).map(|end| end.face) else { continue };
                exact.uncertain += run.stretches.iter().filter(|stretch| stretch.uncertain).count();
                let accuracy = run.stretches.iter().map(|stretch| stretch.accuracy).fold(CurveAccuracy::Analytic, worse);
                let geometry: Vec<Seg2> = run.stretches.iter().map(|stretch| stretch.seg).collect();
                self.pieces(&geometry, accuracy, Visibility::Visible, clip, by_face.entry(face).or_default());
            }
            let Some(Ok(drawn)) = exact.drawn.get_mut(i) else { continue };
            for (face, pieces) in by_face {
                drawn.push(ViewLine { shown: i, reference: carry.of_reference, source: Source::Silhouette { face }, pieces });
            }
        }
        Ok(())
    }
}

/// A scene of a view hiding tangent edges where silhouettes end with no other to meet: whether
/// its lines are the reference parts', its shown bodies in its order, and per shown body (by its
/// index in the shown set) its silhouettes' open ends.
struct Carry {
    of_reference: bool,
    shown_at: Vec<usize>,
    open: BTreeMap<usize, Vec<End>>,
}

/// A silhouette's end that no other silhouette end of its body meets: where it is on `hlr`'s
/// screen, the way the silhouette leaves it (a unit vector), how far its piece may lie off the
/// true curve, and the face whose silhouette it is (what goes on from it is drawn as that
/// silhouette).
#[derive(Clone, Copy, Debug)]
struct End {
    at: Vec2,
    out: Vec2,
    off: f64,
    face: usize,
}

/// What one open end goes on along: the end's index, and the run's stretches (of one rim), end to
/// end the way it is gone along.
#[derive(Clone, Debug)]
struct Run {
    end: usize,
    stretches: Vec<Stretch>,
}

/// One segment of a tangent edge's line as `hlr` drew it with the edge kept: whether the view
/// would draw it seen (visible or uncertain, and not covered), whether it is uncertain, and its
/// piece's accuracy.
#[derive(Clone, Copy, Debug)]
struct Stretch {
    seg: Seg2,
    seen: bool,
    uncertain: bool,
    accuracy: CurveAccuracy,
}

/// A tangent edge the view leaves out: its line's stretches, end to end along it.
#[derive(Clone, Debug)]
struct Rim {
    stretches: Vec<Stretch>,
}

impl Rim {
    /// The edge's `line`.
    fn of(line: &hlr::Line) -> Rim {
        let stretches = line
            .pieces
            .iter()
            .flat_map(|piece| {
                let seen = !piece.covered && piece.visibility != Visibility::Hidden;
                let uncertain = seen && piece.visibility == Visibility::Uncertain;
                piece.geometry.iter().map(move |seg| Stretch { seg: *seg, seen, uncertain, accuracy: piece.accuracy })
            })
            .collect();
        Rim { stretches }
    }
}

/// How far a curve drawn at `accuracy` may lie off the true one: none for an analytic curve.
fn deviation(accuracy: CurveAccuracy) -> f64 {
    match accuracy {
        CurveAccuracy::Analytic => 0.0,
        CurveAccuracy::Bounded { max_deviation_mm } => max_deviation_mm,
        CurveAccuracy::Sampled { max_sample_deviation_mm } => max_sample_deviation_mm,
    }
}

/// The accuracy of a run of curves at `a` and `b`: the larger deviation, sampled when either is.
fn worse(a: CurveAccuracy, b: CurveAccuracy) -> CurveAccuracy {
    let off = deviation(a).max(deviation(b));
    match (a, b) {
        (CurveAccuracy::Analytic, CurveAccuracy::Analytic) => CurveAccuracy::Analytic,
        (CurveAccuracy::Sampled { .. }, _) | (_, CurveAccuracy::Sampled { .. }) => CurveAccuracy::Sampled { max_sample_deviation_mm: off },
        _ => CurveAccuracy::Bounded { max_deviation_mm: off },
    }
}

/// The ends of the silhouettes among `lines` (one body's) that no other end of them meets: two
/// meet within `chord` (the view's, in model millimetres) and their pieces' deviations. An end
/// counts when its piece would be drawn seen (it isn't hidden) and is longer than `chord`, so a
/// silhouette's hidden end, or a sliver left where its visibility turns, closes nothing. A closed
/// silhouette's two ends meet each other.
fn open_ends(lines: &[&hlr::Line], chord: f64) -> Vec<End> {
    let counts = |piece: &hlr::Piece| piece.visibility != Visibility::Hidden && piece.geometry.iter().map(Seg2::length).sum::<f64>() > chord;
    let mut ends = Vec::new();
    for line in lines {
        let Source::Silhouette { face } = line.source else { continue };
        if let Some(first) = line.pieces.first().filter(|&piece| counts(piece))
            && let (Some(seg), Some(going)) = (first.geometry.first(), first.geometry.iter().find(|seg| seg.length() > 0.0))
        {
            ends.push(End { at: seg.start(), out: going.start_tangent() * -1.0, off: deviation(first.accuracy), face });
        }
        if let Some(last) = line.pieces.last().filter(|&piece| counts(piece))
            && let (Some(seg), Some(going)) = (last.geometry.last(), last.geometry.iter().rev().find(|seg| seg.length() > 0.0))
        {
            ends.push(End { at: seg.end(), out: going.end_tangent(), off: deviation(last.accuracy), face });
        }
    }
    let meets = |a: &End, b: &End| a.at.dist(b.at) <= chord + a.off + b.off;
    ends.iter().enumerate().filter(|(k, end)| !ends.iter().enumerate().any(|(j, other)| j != *k && meets(end, other))).map(|(_, end)| *end).collect()
}

/// Where along a rim a point is: its stretch, and the parameter on that stretch's segment.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pos {
    k: usize,
    s: f64,
}

/// Whether `a` comes before `b` along a rim, by more than rounding.
fn before(a: Pos, b: Pos) -> bool {
    a.k < b.k || (a.k == b.k && a.s < b.s - 1e-12)
}

/// Where an open end lies on a rim: the end's index, the rim's, and where along it.
#[derive(Clone, Copy, Debug)]
struct Touch {
    end: usize,
    rim: usize,
    at: Pos,
}

/// The cosine below which two directions are not one way: a silhouette and the tangent edge it
/// ends on are tangent on the screen (both lie in the tangent plane there, which holds the line of
/// sight), so they go on one way or turn back, within a sampled curve's chords.
const ONE_WAY: f64 = 0.5;

/// The stretches of `rims` (one body's tangent edges the view leaves out) that its open silhouette
/// `ends` go on along (#26614), each run end to end the way it is gone along, with the end it goes
/// on from.
/// An end goes on from the nearest rim it lies on (within `chord` and both curves' deviations),
/// the way its silhouette leaves it, along the rim's seen stretches and on along any rim that goes
/// on from where one ends (the same rim, when it closes), until it meets another end or comes back
/// round to its own: the loop is closed. It stops where the rim is no longer seen; a stretch not
/// seen right at its start (where the silhouette hides it, within the same reach) is passed over.
/// The run between two ends is drawn once, from whichever end goes along it first. A rim no end
/// lies on is not drawn, nor is one an end lies on but leaves the other way, as where the
/// silhouette lies along the rim itself.
fn carried(rims: &[Rim], ends: &[End], chord: f64) -> Vec<Run> {
    let boxes: Vec<Vec<Aabb2>> = rims.iter().map(|rim| rim.stretches.iter().map(|stretch| stretch.seg.bounds()).collect()).collect();
    let mut touches: Vec<Touch> = Vec::new();
    for (e, end) in ends.iter().enumerate() {
        let mut nearest: Option<(f64, Touch)> = None;
        for (r, rim) in rims.iter().enumerate() {
            for (k, stretch) in rim.stretches.iter().enumerate() {
                let reach = chord + end.off + deviation(stretch.accuracy);
                let near_box = boxes.get(r).and_then(|b| b.get(k)).is_some_and(|b| {
                    end.at.x >= b.min.x - reach && end.at.x <= b.max.x + reach && end.at.y >= b.min.y - reach && end.at.y <= b.max.y + reach
                });
                if !near_box {
                    continue;
                }
                let s = stretch.seg.closest_param(end.at);
                let off = stretch.seg.point_at(s).dist(end.at);
                if off <= reach && nearest.is_none_or(|(least, _)| off < least) {
                    nearest = Some((off, Touch { end: e, rim: r, at: Pos { k, s } }));
                }
            }
        }
        touches.extend(nearest.map(|(_, touch)| touch));
    }
    let mut out = Vec::new();
    let mut gone: BTreeSet<(usize, usize)> = BTreeSet::new();
    for touch in &touches {
        let Some((met, runs)) = walk(rims, &touches, touch, ends, chord) else { continue };
        if let Some(other) = met
            && !gone.insert((touch.end.min(other), touch.end.max(other)))
        {
            continue;
        }
        out.extend(runs.into_iter().map(|(_, stretches)| Run { end: touch.end, stretches }));
    }
    out
}

/// The runs one open end goes on along from `from` ([`carried`]), and the end it meets, if any.
/// `None` when it leaves the rim neither way.
fn walk(rims: &[Rim], touches: &[Touch], from: &Touch, ends: &[End], chord: f64) -> Option<(Option<usize>, Vec<(usize, Vec<Stretch>)>)> {
    let end = ends.get(from.end)?;
    let along = rims.get(from.rim)?.stretches.get(from.at.k)?.seg.derivative(from.at.s).normalized()?;
    let turn = along.dot(end.out);
    let mut forward = if turn > ONE_WAY {
        true
    } else if turn < -ONE_WAY {
        false
    } else {
        return None;
    };
    let (mut r, mut at) = (from.rim, from.at);
    let mut runs: Vec<(usize, Vec<Stretch>)> = Vec::new();
    let mut started = false;
    // Each step goes along one rim: at most every rim once, and the first again to close the loop.
    for _ in 0..=rims.len() {
        let rim = rims.get(r)?;
        let ahead = |t: &&Touch| t.rim == r && if forward { before(at, t.at) } else { before(t.at, at) };
        let nearest = |a: &&Touch, b: &&Touch| {
            let order = a.at.k.cmp(&b.at.k).then(a.at.s.total_cmp(&b.at.s));
            if forward { order } else { order.reverse() }
        };
        let stop = touches.iter().filter(ahead).min_by(nearest).copied();
        let mut run = Vec::new();
        let mut k = at.k;
        while let Some(stretch) = rim.stretches.get(k) {
            let stops_here = stop.filter(|t| t.at.k == k);
            let (lo, hi) = if forward {
                (if k == at.k { at.s } else { 0.0 }, stops_here.map_or(1.0, |t| t.at.s))
            } else {
                (stops_here.map_or(0.0, |t| t.at.s), if k == at.k { at.s } else { 1.0 })
            };
            let (lo, hi) = (lo.clamp(0.0, 1.0), hi.clamp(0.0, 1.0));
            if hi - lo > 1e-12 {
                let part = if lo <= 0.0 && hi >= 1.0 { stretch.seg } else { stretch.seg.part(lo, hi) };
                let part = if forward { part } else { part.reversed() };
                if stretch.seen {
                    run.push(Stretch { seg: part, ..*stretch });
                    started = true;
                } else if stops_here.is_some() && part.length() <= chord + end.off + deviation(stretch.accuracy) {
                    // A sliver of a hidden stretch just before the end it meets: where the rim's
                    // visibility turns at that end, as a sliver at the start is, not a hidden
                    // stretch in the way. The walk meets that end.
                } else if started || part.end().dist(end.at) > chord + end.off + deviation(stretch.accuracy) {
                    if !run.is_empty() {
                        runs.push((r, run));
                    }
                    return Some((None, runs));
                }
            }
            if let Some(met) = stops_here {
                if !run.is_empty() {
                    runs.push((r, run));
                }
                return Some((Some(met.end), runs));
            }
            if forward {
                if k + 1 >= rim.stretches.len() {
                    break;
                }
                k += 1;
            } else {
                if k == 0 {
                    break;
                }
                k -= 1;
            }
        }
        if !run.is_empty() {
            runs.push((r, run));
        }
        // At the rim's end: on along the rim that starts or ends there going most nearly the same
        // way (the same rim first, when it closes), not one that only crosses there, as a seam does.
        let (point, way) = if forward {
            let last = rim.stretches.last()?;
            (last.seg.end(), last.seg.end_tangent())
        } else {
            let first = rim.stretches.first()?;
            (first.seg.start(), first.seg.start_tangent() * -1.0)
        };
        let goes_on = |q: usize| -> Option<(f64, usize, bool, Pos)> {
            let other = rims.get(q)?;
            let (first, last) = (other.stretches.first()?, other.stretches.last()?);
            let near = |p: Vec2, stretch: &Stretch| p.dist(point) <= chord + end.off + deviation(stretch.accuracy);
            let (on, back) = (first.seg.start_tangent().dot(way), (last.seg.end_tangent() * -1.0).dot(way));
            if near(first.seg.start(), first) && on > ONE_WAY && !(near(last.seg.end(), last) && back > on) {
                Some((on, q, true, Pos { k: 0, s: 0.0 }))
            } else if near(last.seg.end(), last) && back > ONE_WAY {
                Some((back, q, false, Pos { k: other.stretches.len() - 1, s: 1.0 }))
            } else {
                None
            }
        };
        let next = std::iter::once(r)
            .chain(0..rims.len())
            .filter_map(goes_on)
            .fold(None, |best: Option<(f64, usize, bool, Pos)>, this| if best.is_some_and(|best| best.0 >= this.0) { best } else { Some(this) });
        let Some((_, q, way_forward, pos)) = next else { return Some((None, runs)) };
        (r, forward, at) = (q, way_forward, pos);
    }
    Some((None, runs))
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

/// How the view draws a piece `hlr` sees at `visibility`, or `None` when it doesn't: a `covered`
/// piece is drawn by another (counted in `covered_count`), a hidden one only when `hidden` lines are
/// asked for, and an uncertain one as visible (counted in `uncertain`).
fn shown_as(visibility: Visibility, covered: bool, hidden: bool, covered_count: &mut usize, uncertain: &mut usize) -> Option<Visibility> {
    if covered {
        *covered_count += 1;
        return None;
    }
    match visibility {
        Visibility::Hidden if !hidden => None,
        Visibility::Uncertain => {
            *uncertain += 1;
            Some(Visibility::Visible)
        }
        v => Some(v),
    }
}

/// The heap a scene `hlr` drew holds: its lines, each line's pieces, each piece's geometry, and the
/// faces it left out. Each is counted at its capacity and its element's size.
fn found_bytes(drawing: &hlr::Drawing) -> usize {
    fn buffer<T>(items: &Vec<T>) -> usize {
        items.capacity().saturating_mul(std::mem::size_of::<T>())
    }
    drawing
        .lines
        .iter()
        .map(|line| line.pieces.iter().map(|piece| buffer(&piece.geometry)).fold(buffer(&line.pieces), usize::saturating_add))
        .fold(buffer(&drawing.lines), usize::saturating_add)
        .saturating_add(buffer(&drawing.unsupported))
}

/// Every body still drawn exact that `which` names sent to the mesh: `hlr` couldn't draw them.
fn refuse(exact: &mut Exact, which: impl Fn(usize) -> bool) {
    for (_, d) in exact.drawn.iter_mut().enumerate().filter(|(i, d)| d.is_ok() && which(*i)) {
        *d = Err(Fallback::Refused);
    }
}

enum GroupInput {
    Known(std::result::Result<Group, Fallback>),
    Edges { drawn: Arc<[bool]>, tangent: Arc<[bool]> },
}

/// Per placement group, its first body as `prepared` holds it, prepared for `hlr` with `opts` when no
/// earlier view that `hides` tangent edges alike has, or why it can't be drawn exact; with the
/// `edges` this view draws of it. When it `hides` them, the tangent edges it leaves out are left out
/// of the prepared body too, so none covers a line it lies on (a round's silhouette seen along the
/// flat face the round meets, #24560). Each body is known by its index among the shown set's
/// state's bodies. The bodies still to prepare are prepared side by side, on the meshes' own worker
/// cap, because each takes milliseconds and a frame of a thousand tubes has a thousand of them
/// (#20484); `done` is called as each finishes. `None` when cancelled, keeping only the bodies
/// prepared whole.
fn prepare(
    placed: &[Placed],
    shown: &ShownSet,
    opts: &hlr::Options,
    hides: bool,
    edges: &Edges,
    cancel: &(dyn Fn() -> bool + Sync),
    done: &(dyn Fn() + Sync),
    prepared: &mut PreparedBodies,
) -> Option<Vec<std::result::Result<Group, Fallback>>> {
    let firsts: Vec<(usize, &Placed)> = placed.iter().enumerate().filter(|(_, item)| item.first).collect();
    let index_of = |i: usize| shown.bodies.get(i).map(|b| (b.index, hides));
    let ready = |i| index_of(i).and_then(|index| prepared.bodies.get(&index)).filter(|body| !matches!(body, Ok(Group { def: None, .. })));
    // Classify drawn and tangent edges side by side: on a many-body assembly with cold display
    // meshes, calling `edges(item)` serially tessellates every unique body on one thread (#20484).
    let results = solidcraft_kernel::map_on_threads(&firsts, mesh_lines::WORKERS, |(i, item)| {
        if cancel() {
            return None;
        }
        if let Some(body) = ready(*i) {
            return Some(GroupInput::Known(body.clone()));
        }
        let (drawn, tangent) = match index_of(*i).and_then(|index| prepared.bodies.get(&index)) {
            Some(Ok(group)) => (group.drawn.clone(), group.tangent.clone()),
            _ => {
                let (mut drawn, mut tangent) = edges(item);
                if let Some(omit) = shown.bodies.get(*i).and_then(|b| shown.section_edges.get(&b.index)) {
                    omit.show_wall_edges(&mut drawn, &mut tangent);
                    for edge in &omit.omitted {
                        if let Some(slot) = drawn.get_mut(*edge) {
                            *slot = false;
                        }
                    }
                }
                (Arc::from(drawn), Arc::from(tangent))
            }
        };
        Some(GroupInput::Edges { drawn, tangent })
    });
    let mut classified = Vec::with_capacity(firsts.len());
    for result in results {
        match result {
            Some(None) => return None,
            result => classified.push(result.flatten()),
        }
    }
    // The records of the classified bodies still to prepare, in order (`None` for a mesh body),
    // with the section's edges and the tangent edges left out.
    let wanted: Vec<_> = firsts
        .iter()
        .zip(&classified)
        .filter_map(|((i, item), entry)| {
            let GroupInput::Edges { drawn, tangent } = entry.as_ref()? else { return None };
            let omit = shown.bodies.get(*i).and_then(|b| shown.section_edges.get(&b.index));
            let left_out = if hides {
                tangent.iter().zip(drawn.iter()).enumerate().filter(|(_, (t, d))| **t && !**d).map(|(e, _)| e).collect()
            } else {
                Vec::new()
            };
            Some(((!item.body.body.is_mesh()).then(|| item.body.body.record()), omit, left_out))
        })
        .collect();
    let mut made = solidcraft_kernel::map_on_threads(&wanted, mesh_lines::WORKERS, |(record, omit, left_out)| {
        // A body not started by the time of a cancel is not prepared at all: the workers take
        // every queued body, and preparing one reads and copies it before the kernel looks.
        if cancel() {
            return None;
        }
        let made = prepare_body(*record, opts, cancel, *omit, left_out);
        // Only a finished body moves the count; a cancelled one is told by the next check.
        if made.is_some() {
            done();
        }
        made
    })
    .into_iter();
    let mut cancelled = false;
    let mut groups = Vec::with_capacity(firsts.len());
    // Groups are numbered in the order of their first bodies.
    for ((i, _), entry) in firsts.into_iter().zip(classified) {
        let (drawn, tangent) = match entry {
            Some(GroupInput::Known(known)) => {
                groups.push(known);
                continue;
            }
            Some(GroupInput::Edges { drawn, tangent }) => (drawn, tangent),
            // A worker that panicked lost its body's edges, so the fallback is not kept.
            None => {
                groups.push(Err(Fallback::Unread));
                continue;
            }
        };
        let group = match made.next().flatten() {
            Some(Some(Made::Def(def))) if def.report.edges == drawn.len() => {
                prepared.defs.push(*def);
                Ok(Group { def: Some(prepared.defs.len() - 1), drawn, tangent })
            }
            Some(Some(Made::Fallback(why))) => Err(why),
            Some(None) => {
                cancelled = true;
                continue;
            }
            Some(Some(Made::Def(_))) | None => {
                groups.push(Err(Fallback::Unread));
                continue;
            }
        };
        if let Some(index) = index_of(i) {
            prepared.bodies.insert(index, group.clone());
        }
        groups.push(group);
    }
    if cancelled {
        return None;
    }
    Some(groups)
}

/// A body prepared for `hlr`, or why it can't be drawn exact whatever the view.
enum Made {
    Def(Box<hlr::Prepared>),
    Fallback(Fallback),
}

/// `record` (`None` for a mesh body) prepared for `hlr` with `opts`. `None` when cancelled.
///  `omit` is the section's edges that draw differently ([`SectionEdges`]), `left_out` the tangent
/// edges a view hiding them leaves out.
fn prepare_body(
    record: Option<&Brep>,
    opts: &hlr::Options,
    cancel: &(dyn Fn() -> bool + Sync),
    omit: Option<&SectionEdges>,
    left_out: &[usize],
) -> Option<Made> {
    let Some(record) = record else { return Some(Made::Fallback(Fallback::MeshBody)) };
    Some(match hlr::prepare_unless_freeform(record, opts, cancel) {
        Err(HlrError::Cancelled) => return None,
        Err(_) => Made::Fallback(Fallback::Unread),
        Ok(None) => Made::Fallback(Fallback::Unsupported),
        Ok(Some(def)) if !(def.report.freeform_faces.is_empty() && def.report.unsupported_trims.is_empty()) => Made::Fallback(Fallback::Unsupported),
        Ok(Some(mut def)) => {
            def.omit_edges(left_out.iter().copied());
            if let Some(omit) = omit {
                def.omit_edges(omit.omitted.iter().copied());
                hlr::clip_silhouettes(&mut def, &omit.silhouettes);
                for (&edge, clip) in &omit.partial {
                    // An edge still marked drawable but absent from HLR is drawn by the mesh.
                    // A curve can change height nonlinearly; clip its displayed segments there.
                    if !clip.line_ranges().is_some_and(|ranges| def.restrict_line_edge(edge, &ranges)) {
                        def.omit_edges([edge]);
                    }
                }
            }
            Made::Def(Box::new(def))
        }
    })
}

/// Per placement group in `wanted` (with how many edges its body has), the index in `prepared`'s
/// defs of its first body prepared with `opts` and no tangent edge left out (the section's edges
/// still are, as [`prepare`] leaves them out): as an earlier view prepared it (one that draws tangent
/// edges, say), or prepared now, side by side, and kept there for the next. A group whose body can't
/// be drawn exact is left out. With how many bodies were prepared now; `None` when cancelled.
fn with_tangent_edges(
    placed: &[Placed],
    shown: &ShownSet,
    opts: &hlr::Options,
    wanted: &BTreeMap<usize, usize>,
    cancel: &(dyn Fn() -> bool + Sync),
    prepared: &mut PreparedBodies,
) -> Option<(BTreeMap<usize, usize>, usize)> {
    // Each wanted group's first body, with its index among the state's bodies.
    let firsts: Vec<(usize, usize, &Placed)> = placed
        .iter()
        .enumerate()
        .filter(|(_, item)| item.first && wanted.contains_key(&item.group))
        .filter_map(|(i, item)| Some((item.group, shown.bodies.get(i)?.index, item)))
        .collect();
    // A body a view drawing tangent edges prepared has them all.
    let known = |prepared: &PreparedBodies, index: usize| match prepared.bodies.get(&(index, false)) {
        Some(Ok(Group { def: Some(def), .. })) => Some(Ok(*def)),
        Some(Err(why)) => Some(Err(*why)),
        _ => prepared.tangent_kept.get(&index).copied(),
    };
    let todo: Vec<(Option<&Brep>, Option<&SectionEdges>)> = firsts
        .iter()
        .filter(|(_, index, _)| known(prepared, *index).is_none())
        .map(|(_, index, item)| ((!item.body.body.is_mesh()).then(|| item.body.body.record()), shown.section_edges.get(index)))
        .collect();
    let mut made = solidcraft_kernel::map_on_threads(&todo, mesh_lines::WORKERS, |(record, omit)| {
        if cancel() {
            return None;
        }
        prepare_body(*record, opts, cancel, *omit, &[])
    })
    .into_iter();
    let (mut kept, mut count) = (BTreeMap::new(), 0);
    for (group, index, _) in &firsts {
        let def = match known(prepared, *index) {
            Some(known) => known,
            None => {
                // A worker that panicked lost its body: it is read as one `hlr` can't draw.
                let def = match made.next().flatten() {
                    Some(Some(Made::Def(def))) => {
                        prepared.defs.push(*def);
                        count += 1;
                        Ok(prepared.defs.len() - 1)
                    }
                    Some(Some(Made::Fallback(why))) => Err(why),
                    Some(None) => return None,
                    None => Err(Fallback::Unread),
                };
                prepared.tangent_kept.insert(*index, def);
                def
            }
        };
        let edges = wanted.get(group).copied();
        if let Ok(def) = def
            && prepared.defs.get(def).is_some_and(|d| Some(d.report.edges) == edges)
        {
            kept.insert(*group, def);
        }
    }
    Some((kept, count))
}

/// A body's box on the view: x and y across it, and its depth along the line of sight. `None` when
/// its bounds can't be read.
type ViewBox = Option<([f64; 3], [f64; 3])>;

/// `item`'s box on the view of `basis`, from its exact box (a mesh body's is its triangles').
fn view_box(item: &Placed, basis: &cad_values::Plane) -> ViewBox {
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
fn on_paper(geometry: &[Seg2], accuracy: CurveAccuracy, frame: &ViewFrame, chord: f64, chorded: bool) -> (Vec<Seg2>, CurveAccuracy) {
    let mut path: Vec<Seg2> = Vec::with_capacity(geometry.len());
    let (mut flattened, mut proven) = (chorded, !chorded);
    for seg in geometry {
        match frame.seg_to_paper(seg) {
            seg @ (Seg2::Line { .. } | Seg2::Arc { .. }) => joined(&mut path, seg),
            Seg2::Conic { a, apex, b, w } => match circular(a, apex, b, w).map(|arc| vec![arc]).or_else(|| edge_on(a, apex, b, w)) {
                Some(segs) => segs.into_iter().for_each(|seg| joined(&mut path, seg)),
                None => {
                    flattened = true;
                    proven &= chords(Seg2::Conic { a, apex, b, w }, chord, 0, &mut path);
                }
            },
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
/// is another conic: its legs are equal, and `w` is the cosine of the angle each makes with the
/// chord, both to 1e-9.
fn circular(a: Vec2, apex: Vec2, b: Vec2, w: f64) -> Option<Seg2> {
    let (leg, chord) = (apex - a, b - a);
    let (length, across) = (leg.len(), chord.len());
    if !(length > 0.0 && across > 0.0 && w > 0.0 && w < 1.0) || ((b - apex).len() - length).abs() > 1e-9 * length {
        return None;
    }
    if (leg.dot(chord) / (length * across) - w).abs() > 1e-9 {
        return None;
    }
    // Half the turn is the angle between a leg and the chord, and the centre lies along the normal
    // to the leg at `a`, on the chord's side.
    let half = w.det_acos();
    let radius = length / half.det_tan();
    let side = if leg.perp().dot(chord) >= 0.0 { 1.0 } else { -1.0 };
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

    /// A kept scene counts every buffer it holds, at its capacity: its lines, their pieces, each
    /// piece's geometry and the faces it left out (#27018's review). An empty one holds none.
    #[test]
    fn a_kept_scene_counts_its_pieces_geometry() {
        use std::mem::size_of;
        assert_eq!(found_bytes(&hlr::Drawing::default()), 0);
        let piece = |n: usize| hlr::Piece {
            t: [0., 1.],
            visibility: Visibility::Visible,
            covered: false,
            geometry: Vec::with_capacity(n),
            accuracy: CurveAccuracy::Sampled { max_sample_deviation_mm: 0.0 },
        };
        let line = hlr::Line { placement: 0, source: Source::Edge { edge: 0, tangent: false }, pieces: vec![piece(3), piece(5)] };
        let drawing = hlr::Drawing { lines: vec![line], ..hlr::Drawing::default() };
        let geometry = drawing.lines[0].pieces.iter().map(|p| p.geometry.capacity()).sum::<usize>();
        // A segment holds two points at least.
        let at_least = size_of::<hlr::Line>() + 2 * size_of::<hlr::Piece>() + geometry * 2 * size_of::<[f64; 2]>();
        assert!(found_bytes(&drawing) >= at_least, "{} against {at_least}", found_bytes(&drawing));
    }

    /// A prepare cancelled before its body is whole keeps nothing, so the next view prepares the body
    /// itself and draws it exact; a body prepared is lent by its index among the state's bodies.
    #[test]
    fn a_cancelled_prepare_keeps_nothing() {
        let mut s = crate::Session::default();
        s.execute("solid.box", &serde_json::json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"})).unwrap();
        let shown = crate::drawing_view::shown(&s).unwrap();
        let placed = mesh_lines::placed(&s, &shown.state, |_| true, "test").unwrap();
        let ask = mesh_lines::Ask { tangent_edges: false, sources: true, tangent_joins: true };
        let edges = |item: &Placed| mesh_lines::drawn_edges(&item.body.body, &item.body.mesh(), ask);
        let mut prepared = PreparedBodies::default();
        assert!(prepare(&placed, &shown, &options(), true, &edges, &|| true, &|| {}, &mut prepared).is_none());
        assert!(prepared.defs.is_empty() && prepared.bodies.is_empty());
        let groups = prepare(&placed, &shown, &options(), true, &edges, &|| false, &|| {}, &mut prepared).unwrap();
        assert!(matches!(groups.as_slice(), [Ok(Group { def: Some(0), .. })]));
        assert_eq!(prepared.defs.len(), 1);
        assert!(matches!(prepared.bodies.get(&(shown.bodies[0].index, true)), Some(Ok(Group { def: Some(0), .. }))));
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
        let groups = prepare(&placed, &shown, &options(), true, &lost, &|| false, &|| {}, &mut prepared).unwrap();
        assert!(matches!(groups.as_slice(), [Err(Fallback::Unread)]));
        assert!(prepared.defs.is_empty() && prepared.bodies.is_empty());
        let ask = mesh_lines::Ask { tangent_edges: false, sources: true, tangent_joins: true };
        let edges = |item: &Placed| mesh_lines::drawn_edges(&item.body.body, &item.body.mesh(), ask);
        let groups = prepare(&placed, &shown, &options(), true, &edges, &|| false, &|| {}, &mut prepared).unwrap();
        let [Ok(group)] = groups.as_slice() else { panic!("{:?}", groups.iter().map(Result::is_ok).collect::<Vec<_>>()) };
        assert_eq!(group.tangent.iter().zip(group.drawn.iter()).filter(|(t, d)| **t && !**d).count(), 2);
        assert_eq!(prepared.defs.len(), 1);
        assert!(matches!(prepared.bodies.get(&(shown.bodies[0].index, true)), Some(Ok(Group { def: Some(0), .. }))));
    }

    /// Once no view waits, the prepared bodies stay only while what they hold is small (#25781): a
    /// block holds a few kilobytes and stays, and past the bytes allowed every prepared body goes,
    /// while a body `hlr` can't draw stays known as one.
    #[test]
    fn prepared_bodies_stay_only_while_they_are_small() {
        let mut s = crate::Session::default();
        s.execute("solid.box", &serde_json::json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"})).unwrap();
        let shown = crate::drawing_view::shown(&s).unwrap();
        let placed = mesh_lines::placed(&s, &shown.state, |_| true, "test").unwrap();
        let ask = mesh_lines::Ask { tangent_edges: false, sources: true, tangent_joins: true };
        let edges = |item: &Placed| mesh_lines::drawn_edges(&item.body.body, &item.body.mesh(), ask);
        let prepare_once = || {
            let mut prepared = PreparedBodies::default();
            prepare(&placed, &shown, &options(), false, &edges, &|| false, &|| {}, &mut prepared).unwrap();
            prepared.bodies.insert((usize::MAX, false), Err(Fallback::MeshBody));
            prepared
        };
        let mut small = prepare_once();
        let bytes = small.defs.iter().map(hlr::Prepared::heap_bytes).sum::<usize>();
        assert!(bytes > 0 && bytes < PreparedBodies::KEPT_BYTES, "{bytes}");
        small.rest();
        assert_eq!((small.defs.len(), small.bodies.len()), (1, 2));
        let mut past = prepare_once();
        past.rest_within(bytes - 1);
        assert!(past.defs.is_empty());
        assert!(matches!(past.bodies.into_values().collect::<Vec<_>>().as_slice(), [Ok(Group { def: None, .. }), Err(Fallback::MeshBody)]));
    }

    #[test]
    fn scaling_a_view_reuses_hlr_after_its_prepared_bodies_are_evicted() {
        use solidcraft_geom::drawing_view::NamedView;

        let mut s = crate::Session::default();
        s.execute("solid.box", &serde_json::json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"})).unwrap();
        let shown = crate::drawing_view::shown(&s).unwrap();
        let placed = mesh_lines::placed(&s, &shown.state, |_| true, "test").unwrap();
        let ask = mesh_lines::Ask { tangent_edges: false, sources: true, tangent_joins: true };
        let edges = |item: &Placed| mesh_lines::drawn_edges(&item.body.body, &item.body.mesh(), ask);
        let draw = |view: NamedView, scale: &str, prepared: &mut PreparedBodies| {
            let basis = view.basis();
            let extents = crate::drawing_view::measure(&shown, &basis).unwrap();
            let frame = ViewFrame::new(basis, scale.parse().unwrap(), extents.model.center(), Vec2::ZERO).unwrap();
            let request = LineRequest {
                shows: extents.model,
                hidden: true,
                reference_hidden: false,
                reference_hides_model: false,
                tangent_edges: false,
                chord_mm: super::super::CHORD_MM,
            };
            super::lines(&placed, &shown, &frame, &request, &options(), &edges, prepared).unwrap()
        };

        let mut prepared = PreparedBodies::default();
        let first = draw(NamedView::IsoFrontRight, "1:1", &mut prepared);
        assert_eq!((first.prepared, first.scenes), (1, 1));
        // Use a small retention budget to exercise the same eviction as a large imported body.
        prepared.rest_within(64);
        assert!(prepared.defs.is_empty());
        let scaled = draw(NamedView::IsoFrontRight, "1:2", &mut prepared);
        assert_eq!((scaled.prepared, scaled.scenes), (0, 0), "scaling should do no HLR preparation or solve");
        let fresh = draw(NamedView::IsoFrontRight, "1:2", &mut PreparedBodies::default());
        assert_eq!(scaled.drawn, fresh.drawn);
        assert_eq!((scaled.split, scaled.covered, scaled.uncertain), (fresh.split, fresh.covered, fresh.uncertain));

        // A different projection still needs the evicted definition and a fresh solve.
        let top = draw(NamedView::Top, "1:2", &mut prepared);
        assert_eq!((top.prepared, top.scenes), (1, 1));
        assert_eq!(top.drawn, draw(NamedView::Top, "1:2", &mut PreparedBodies::default()).drawn);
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
        let of = |chord: f64| MeshesOf { bodies: vec![0, 2], chord: chord.to_bits(), tangent_edges: true };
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
            &options(),
            true,
            &edges,
            &|| false,
            &|| {
                reported.fetch_add(1, Ordering::Relaxed);
            },
            &mut prepared,
        )
        .unwrap();
        assert_eq!((groups.len(), reported.load(Ordering::Relaxed), prepared.defs.len()), (COUNT, COUNT, COUNT));
        // Group i holds the def made for body i: the order is the bodies', not the order the workers finished in.
        let defs: Vec<usize> = groups.iter().filter_map(|g| g.as_ref().ok().and_then(|g| g.def)).collect();
        assert_eq!(defs, (0..COUNT).collect::<Vec<_>>());
        // Prepared again, nothing is made or reported.
        let again = prepare(
            &placed,
            &shown,
            &options(),
            true,
            &edges,
            &|| false,
            &|| {
                reported.fetch_add(1, Ordering::Relaxed);
            },
            &mut prepared,
        )
        .unwrap();
        assert_eq!((again.len(), reported.load(Ordering::Relaxed), prepared.defs.len()), (COUNT, COUNT, COUNT));
    }

    /// A quarter of a circle of 5 round (1, 2), from 0 to 90 degrees, as a conic.
    fn quarter(clockwise: bool) -> (Vec2, Vec2, Vec2) {
        let c = Vec2::new(1.0, 2.0);
        let (a, b) = (c + Vec2::new(5.0, 0.0), c + Vec2::new(0.0, 5.0));
        if clockwise { (b, c + Vec2::new(5.0, 5.0), a) } else { (a, c + Vec2::new(5.0, 5.0), b) }
    }

    /// An uncertain piece is drawn as a visible stroke and counted; a covered piece is left out and
    /// counted; a hidden piece is drawn only when hidden lines are asked for. Tested here on the
    /// pieces' values, because no body drawn exact can leave `hlr` uncertain through commands: a
    /// freeform face, the one cause, sends its body to the mesh first.
    #[test]
    fn an_uncertain_piece_is_drawn_visible_and_counted() {
        use Visibility::{Hidden, Uncertain, Visible};
        let (mut covered, mut uncertain) = (0, 0);
        let mut drawn = |visibility, is_covered, hidden| shown_as(visibility, is_covered, hidden, &mut covered, &mut uncertain);
        assert_eq!(drawn(Uncertain, false, false), Some(Visible));
        assert_eq!(drawn(Uncertain, false, true), Some(Visible));
        assert_eq!(drawn(Hidden, false, true), Some(Hidden));
        assert_eq!(drawn(Hidden, false, false), None);
        assert_eq!(drawn(Visible, false, false), Some(Visible));
        assert_eq!(drawn(Visible, true, true), None);
        assert_eq!((covered, uncertain), (1, 2));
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
    /// exact same lines under parallel prepare, parallel edge classification and parallel HLR as
    /// under single-threaded HLR (#20484).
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

        let parallel = super::lines(&placed, &shown, &frame, &request, &options(), &edges, &mut PreparedBodies::default()).unwrap();
        let serial_opts = hlr::Options { threads: 1, ..options() };
        let serial = super::lines(&placed, &shown, &frame, &request, &serial_opts, &edges, &mut PreparedBodies::default()).unwrap();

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
