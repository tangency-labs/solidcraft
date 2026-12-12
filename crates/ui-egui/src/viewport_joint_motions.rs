//! A joint drag drawn by moving its bodies on the GPU (#6325).
//!
//! Each frame of a joint drag moves some occurrences (`Session::drag_preview`). Drawing that
//! frame from the world state placed every moved body's B-rep and mesh again, measured their
//! boxes, built the model scene and the highlight again and uploaded them all: most of each frame
//! on a large assembly. Instead the view keeps showing the world the drag began on, and each body
//! under an occurrence the drag moves is drawn moved by its slot of the renderer's motion table
//! (`crate::gpu::Motions`): a frame only works out each moved occurrence path's move and hands the
//! bodies' motions to the GPU. No body is placed, meshed, built or uploaded, at the drag's start
//! as little as in its frames, and whatever is drawn from a body's own triangles (a whole part's
//! highlight, its edges) moves with it. What lies under the bodies follows them: the ground
//! shadow is built again with the grid and the sketches, as it is when the view turns. The
//! design is placed exactly once, when the release
//! applies the drag; anything that needs the exact places meanwhile (a pick) still asks the
//! session for them.
//!
//! Whatever is worked out on the CPU from where the bodies are (a section's outlines, an
//! analysis, a preview, Wireframe's outlines, a face or an edge lit on a moving part, a sketch or
//! construction moving with the parts) leaves the frame to the world state, as before.
//!
//! A free part dragged in Assemble mode (#28543) runs `occurrence.drag` on the design at each
//! frame, so its frames are not shown ahead of the design: the design itself moves. It is drawn
//! the same way, from the last model scene built while the drag runs: as long as the design
//! differs from that scene's only in where its occurrences are, and the model's bodies are the
//! same, each body under a moved occurrence is moved on the GPU. Picks and the highlight read the
//! design's exact places, as they do without the drag.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use cad_values::Vec3;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::{Document, IDENTITY, Mat, ModelState, apply_point, mat_inverse, mat_mul};
use solidcraft_engine::geom::Aabb3;

use super::SolveApp;
use crate::gpu::{MotionRows, Motions, UNMOVED_SLOT};

/// An occurrence path the drag moves bodies by: down to the deepest occurrence it moves.
struct Carrier {
    /// Where it put its bodies when the drag began (in the world).
    start: Mat,
    path: Vec<u64>,
    /// From where the drag began to where this frame draws its bodies.
    delta: Mat,
}

/// A shown body the drag moves.
struct Moving {
    /// Its carrier, by place in [`DragMotions::carriers`].
    carrier: usize,
    /// Its slot in the motion table (`BodySlots::motion`).
    slot: u32,
    /// Its box where the drag began.
    bounds: Aabb3,
}

/// A joint drag drawn by moving its bodies on the GPU: the world it began on, and the bodies the
/// drag moves with the occurrence paths that carry them.
pub(crate) struct DragMotions {
    /// The design and world the drag began on, and the model the world was placed from.
    doc: Arc<Document>,
    world: Arc<ModelState>,
    model: Arc<ModelState>,
    /// A free drag whose frames run on the design ([`applied_on`]): the design this frame was
    /// checked for, which differs from `doc` only in where its occurrences are.
    applied: Option<Arc<Document>>,
    /// Each occurrence's transform in its parent when the drag began.
    transforms: HashMap<u64, Mat>,
    /// The occurrence path placing each body of `world`, and each body by name.
    paths: Vec<Vec<u64>>,
    by_name: HashMap<String, usize>,
    /// The occurrences the drag has moved so far: the bodies under them are the moving ones.
    moved: BTreeSet<u64>,
    carriers: Vec<Carrier>,
    /// For each body of `world`: the carrier that moves it, by place in `carriers`.
    carried: Vec<Option<usize>>,
    /// The shown bodies the drag moves.
    bodies: Vec<Moving>,
    /// What the view showed when the bodies were sorted ([`super::base_scene_key`]: which bodies,
    /// sketches and constructions are shown): `bodies`, the boxes and `stale` are for that.
    shown: u64,
    /// A shown sketch, construction or part's Origin moves with a carrier (drawn from the world,
    /// not moved).
    stale: bool,
    /// A shown moving body has no slot in the motion table (the table full, or its scene not
    /// built yet): it cannot be drawn moved, so the frame is the world's.
    slotless: bool,
    /// The model scene's key when the bodies were sorted: a slot comes only with a scene built
    /// again, so a drag without one sorts again only then.
    scene: u64,
    /// A shown moving body is see-through. Where the device blends see-through surfaces in the
    /// order they are sorted on the CPU, they are sorted where they were built, so the frame is
    /// the world's there.
    see_through: bool,
    /// The box round the still shown bodies, and each of their boxes (for the ground shadow).
    still_bounds: Aabb3,
    still_boxes: Vec<Aabb3>,
    /// This frame is drawn by moving the bodies.
    on: bool,
}

/// The world shown while a drag is drawn by moving its bodies: the one it began on (only for the
/// design it began on, while it lasts).
pub(crate) fn world(app: &SolveApp) -> Option<Arc<ModelState>> {
    drawn(app).map(|l| l.world.clone())
}

/// The move this frame draws body `i` of [`world`] by (world coordinates, after its placement):
/// `None` for a body that stays, or when the frame is not drawn by moving the bodies.
pub(crate) fn moved_by(app: &SolveApp, i: usize) -> Option<Mat> {
    let l = drawn(app)?;
    let carrier = (*l.carried.get(i)?)?;
    l.carriers.get(carrier).map(|c| c.delta)
}

/// The bodies of [`world`] this frame draws moved (see [`moved_by`]); none when the frame is
/// not drawn by moving the bodies.
pub(crate) fn moved_bodies(app: &SolveApp) -> Vec<usize> {
    drawn(app).map_or_else(Vec::new, |l| l.carried.iter().enumerate().filter_map(|(i, c)| c.map(|_| i)).collect())
}

/// The design and model the world shown while a drag is drawn by moving its bodies was placed
/// from (the model scene built meanwhile is built from them).
pub(crate) fn drawn_from(app: &SolveApp) -> Option<(Arc<Document>, Arc<ModelState>)> {
    drawn(app).map(|l| (l.doc.clone(), l.model.clone()))
}

/// The world shown while a free drag whose frames run on the design is drawn by moving its
/// bodies ([`applied_on`]): the bodies of the design as it is are placed elsewhere.
pub(crate) fn applied_world(app: &SolveApp) -> Option<Arc<ModelState>> {
    drawn(app).filter(|l| l.applied.is_some()).map(|l| l.world.clone())
}

/// Follow the drag under way: whether this frame draws it by moving its bodies, and each
/// carrier's move.
pub(crate) fn follow(app: &mut SolveApp) {
    // A `motion.play` preview of a design since changed, or over moves since changed (an exploded
    // view shown, a free move), shows nothing any more: its frame and poses go, so they don't draw
    // over the new moves, and the next drag or study starts from the design.
    let s = &mut app.session;
    if let Some(shown) = s.play_preview.as_ref().filter(|p| !Arc::ptr_eq(&p.design, &s.doc) || p.pending != s.pending_moves) {
        if s.drag_preview.as_ref().is_some_and(|d| Arc::ptr_eq(&d.design, &shown.design)) {
            s.drag_preview = None;
        }
        if shown.poses {
            s.pending_poses = None;
        }
        s.play_preview = None;
    }
    let motions = app.viewport.joint_motions.take();
    app.viewport.joint_motions = next(app, motions);
}

/// The design, world and uncaptured moves the frames shown now began on: a joint drag's, a joint
/// handle drag's, the Motion Study dialog's steps or the steps `motion.play` previews.
fn began_on(app: &SolveApp) -> Option<(&Arc<Document>, &Arc<ModelState>, &BTreeMap<u64, Mat>)> {
    crate::joint_drag::began_on(app)
        .or_else(|| crate::joint_handles::began_on(app))
        .or_else(|| crate::dialogs_motion::began_on(app))
        // A step that shows poses is drawn from the placed world: the GPU moves only occurrences.
        .or_else(|| play_preview(app).filter(|p| !p.poses).map(|p| (&p.design, &p.world, &p.pending)))
}

/// The steps `motion.play` previews, while one is shown on this design over the moves it began on.
fn play_preview(app: &SolveApp) -> Option<&solidcraft_engine::PlayPreview> {
    let s = &app.session;
    s.play_preview.as_ref().filter(|p| {
        Arc::ptr_eq(&p.design, &s.doc) && p.pending == s.pending_moves && s.drag_preview.as_ref().is_some_and(|d| Arc::ptr_eq(&d.design, &p.design))
    })
}

/// A study is being played as a preview (`motion.play` with `preview`): nothing under the pointer
/// lights up, as during a joint drag, so its steps pick nothing from the moving parts.
pub(crate) fn playing_preview(app: &SolveApp) -> bool {
    play_preview(app).is_some()
}

/// The motions for this frame of the drag under way (`motions`: the last frame's), its bodies
/// sorted again when the drag moves an occurrence it had not or the view shows other things;
/// none without a drag whose frames are shown, on another design, with other uncaptured moves, or
/// without a GPU.
fn next(app: &SolveApp, motions: Option<DragMotions>) -> Option<DragMotions> {
    let Some((doc, world, pending)) = began_on(app) else { return next_applied(app, motions) };
    if !Arc::ptr_eq(doc, &app.session.doc) || *pending != app.session.pending_moves || app.viewport.gpu.is_none() {
        return None;
    }
    let l = match motions {
        Some(l) if l.applied.is_none() && Arc::ptr_eq(&l.world, world) && Arc::ptr_eq(&l.doc, doc) => l,
        _ => DragMotions::new(doc.clone(), world.clone(), pending, app.session.model.state())?,
    };
    Some(follow_moves(app, l, app.session.drag_moves()))
}

/// The model scene a free drag whose frames run on the design is drawn from: the last one built,
/// while the drag runs and for the view as it is now (its see-through bodies, its edges).
fn applied_on(app: &SolveApp) -> Option<&super::drag_layer::SceneWorld> {
    if !crate::occurrence_drag::active(app) {
        return None;
    }
    let w = app.viewport.scene_world.as_ref()?;
    (w.base == super::base_scene_key(app, &w.world)).then_some(w)
}

/// [`next`] for a free drag whose frames run on the design ([`applied_on`]): the occurrences
/// moved are those the design places otherwise than the scene's design. None when the design
/// differs from it in anything else, or the model's bodies do.
fn next_applied(app: &SolveApp, motions: Option<DragMotions>) -> Option<DragMotions> {
    let w = applied_on(app)?;
    let s = &app.session;
    // A move not captured, or a pose shown, places the world otherwise than the design.
    if app.viewport.gpu.is_none() || !s.pending_moves.is_empty() || s.pending_poses.is_some() || s.drag_preview.is_some() {
        return None;
    }
    // A component active in its place authors its sketches at the placement it moves.
    if s.active_component != 0 && s.active_occurrence_path.is_some() {
        return None;
    }
    // Only the drag's own frames changed the design since.
    let ours = Arc::ptr_eq(&w.doc, &s.doc) || crate::occurrence_drag::left(app).is_some_and(|d| Arc::ptr_eq(d, &s.doc));
    if !ours || !placed_only(&w.doc, &s.doc) || !same_bodies(&w.model, &s.model.state()) {
        return None;
    }
    let mut l = match motions {
        Some(l) if l.applied.is_some() && Arc::ptr_eq(&l.world, &w.world) && Arc::ptr_eq(&l.doc, &w.doc) => l,
        _ => {
            let mut l = DragMotions::new(w.doc.clone(), w.world.clone(), &BTreeMap::new(), w.model.clone())?;
            l.applied = Some(w.doc.clone());
            l
        }
    };
    let moves = placement_moves(&l.doc, &s.doc);
    l.applied = Some(s.doc.clone());
    Some(follow_moves(app, l, &moves))
}

/// Whether `now` differs from `was` only in where its occurrences are.
fn placed_only(was: &Document, now: &Document) -> bool {
    if std::ptr::eq(was, now) {
        return true;
    }
    was.assembly.poses == now.assembly.poses
        && was.occurrences.len() == now.occurrences.len()
        && was.occurrences.iter().zip(&now.occurrences).all(|(a, b)| {
            let mut a = a.clone();
            (a.transform, a.base_transform) = (b.transform, b.base_transform);
            a == *b
        })
}

/// Whether model `now` has `was`'s bodies, sketches and constructions, as they were.
fn same_bodies(was: &Arc<ModelState>, now: &Arc<ModelState>) -> bool {
    Arc::ptr_eq(was, now)
        || (was.bodies.len() == now.bodies.len()
            && was.bodies.iter().zip(&now.bodies).all(|(a, b)| b.display_moved_from(a) == Some(IDENTITY))
            && was.sketches.len() == now.sketches.len()
            && was.sketches.iter().zip(&now.sketches).all(|(a, b)| Arc::ptr_eq(a, b))
            && was.construct == now.construct
            && was.threads.len() == now.threads.len())
}

/// The occurrences `now` places otherwise than `was`, and where (in their parents).
fn placement_moves(was: &Document, now: &Document) -> BTreeMap<u64, Mat> {
    was.occurrences.iter().zip(&now.occurrences).filter(|(a, b)| a.transform != b.transform).map(|(_, b)| (b.id, b.transform)).collect()
}

/// `l` following this frame's `moves`: its bodies sorted again when the drag moves an occurrence
/// it had not or the view shows other things, and each carrier's move.
fn follow_moves(app: &SolveApp, mut l: DragMotions, moves: &BTreeMap<u64, Mat>) -> DragMotions {
    // Sorted again too when what is shown changed (a body, sketch or construction hidden or shown
    // mid-drag), and when the scene a moving body waits for its slot in has been built again.
    let waits = l.slotless && l.scene != app.viewport.key;
    // The previous motion state is detached during follow(). Use the drag's starting world
    // for the edge mask so a scene key lookup cannot place the drag preview on the CPU.
    let shown = super::base_scene_key(app, &l.world);
    if moves.keys().any(|o| !l.moved.contains(o)) || waits || l.shown != shown {
        l.moved.extend(moves.keys().copied());
        l.sort(app, shown);
    }
    l.on = !l.bodies.is_empty() && !l.slotless && drawable(app, &l);
    if l.on {
        for c in &mut l.carriers {
            c.delta = delta(&c.path, &c.start, &l.transforms, moves);
        }
    }
    l
}

/// The move of the bodies occurrence path `path` placed at `start` when the drag began, to where
/// this frame's `moves` place them.
fn delta(path: &[u64], start: &Mat, transforms: &HashMap<u64, Mat>, moves: &BTreeMap<u64, Mat>) -> Mat {
    path_world(path, transforms, moves).and_then(|now| mat_inverse(start).map(|inv| mat_mul(&now, &inv))).unwrap_or(IDENTITY)
}

/// The world transform of occurrence path `path`: each occurrence's transform in its parent,
/// `moves` over `transforms`.
fn path_world(path: &[u64], transforms: &HashMap<u64, Mat>, moves: &BTreeMap<u64, Mat>) -> Option<Mat> {
    let mut w = IDENTITY;
    for o in path {
        w = mat_mul(&w, moves.get(o).or_else(|| transforms.get(o))?);
    }
    Some(w)
}

impl DragMotions {
    /// The motions of a drag that began on `doc` and `world` (placed from `model`) with the
    /// uncaptured moves `pending`, nothing sorted yet; none when the world's bodies are not the
    /// ones the design's placements walk gives, one path each.
    fn new(doc: Arc<Document>, world: Arc<ModelState>, pending: &BTreeMap<u64, Mat>, model: Arc<ModelState>) -> Option<DragMotions> {
        let paths = solidcraft_engine::doc::world_body_paths(&doc, &model);
        // The walk must be the world's own: one path per body, each placing the body's component.
        let placed: HashMap<u64, u64> = doc.occurrences.iter().map(|o| (o.id, o.component)).collect();
        let component = |path: &Vec<u64>| path.last().and_then(|o| placed.get(o)).copied().unwrap_or(0);
        if paths.len() != world.bodies.len() || world.bodies.iter().zip(&paths).any(|(b, p)| b.component != component(p)) {
            return None;
        }
        let transforms = doc.occurrences.iter().map(|o| (o.id, pending.get(&o.id).copied().unwrap_or(o.transform))).collect();
        let by_name = world.bodies.iter().enumerate().map(|(i, b)| (b.name.clone(), i)).collect();
        let carried = vec![None; world.bodies.len()];
        Some(DragMotions {
            doc,
            world,
            model,
            applied: None,
            transforms,
            paths,
            by_name,
            moved: BTreeSet::new(),
            carriers: Vec::new(),
            carried,
            bodies: Vec::new(),
            shown: 0,
            stale: false,
            slotless: false,
            scene: 0,
            see_through: false,
            still_bounds: Aabb3::EMPTY,
            still_boxes: Vec::new(),
            on: false,
        })
    }

    /// Sort the bodies into the still ones and those the moved occurrences carry: the bodies under
    /// each moved occurrence path, each with its slot in the motion table.
    fn sort(&mut self, app: &SolveApp, shown: u64) {
        let boxes = super::body_bounds(app, &self.world);
        let arena = app.viewport.palette.lock().unwrap_or_else(|e| e.into_inner());
        let mut carriers: Vec<Carrier> = Vec::new();
        // Each moved occurrence path once, with its carrier.
        let mut by_path: HashMap<Vec<u64>, Option<usize>> = HashMap::new();
        self.bodies.clear();
        self.slotless = false;
        self.see_through = false;
        self.still_bounds = Aabb3::EMPTY;
        self.still_boxes.clear();
        let applied = self.applied.is_some();
        let mut threads_move = false;
        for (i, path) in self.paths.iter().enumerate() {
            let prefix = path.iter().rposition(|o| self.moved.contains(o)).and_then(|k| path.get(..=k));
            let carrier = prefix.and_then(|prefix| {
                if let Some(at) = by_path.get(prefix) {
                    return *at;
                }
                let at = path_world(prefix, &self.transforms, &BTreeMap::new()).map(|start| {
                    carriers.push(Carrier { start, path: prefix.to_vec(), delta: IDENTITY });
                    carriers.len() - 1
                });
                by_path.insert(prefix.to_vec(), at);
                at
            });
            if let Some(slot) = self.carried.get_mut(i) {
                *slot = carrier;
            }
            let Some(body) = self.world.bodies.get(i) else { continue };
            let bounds = boxes.get(i).map_or(Aabb3::EMPTY, |(_, bb)| *bb);
            if !app.body_drawn(&body.name) || bounds.is_empty() {
                continue;
            }
            match carrier {
                Some(carrier) => {
                    let slot = arena.motion(&body.name);
                    self.slotless |= slot == UNMOVED_SLOT;
                    // A look of its own on a face may be see-through too; a painted face that is
                    // opaque is drawn as the body is.
                    self.see_through |= self.doc.model_body_opacity(body) * app.display_opacity(&body.name) < 0.999
                        || self.doc.face_colors(body).iter().any(|(_, l)| l.opacity < 0.999)
                        || super::assemble_ghosted(app, body);
                    // A free drag's cosmetic threads are lines of the scene, drawn where they are.
                    threads_move |= applied && app.preferences.cosmetic_threads && self.world.threads.iter().any(|t| t.body == body.name);
                    self.bodies.push(Moving { carrier, slot, bounds });
                }
                None => {
                    self.still_bounds = self.still_bounds.union(&bounds);
                    self.still_boxes.push(bounds);
                }
            }
        }
        drop(arena);
        // Sketches and constructions are drawn from the world where their component's first
        // placement puts them: one that moves with a carrier keeps the frame to the world.
        // A free drag's design shows a component's sketches at its other placements too.
        let moved_components: std::collections::HashSet<u64> = if applied {
            self.doc.placements().into_iter().filter(|(_, path, _)| path.iter().any(|o| self.moved.contains(o))).map(|(c, _, _)| c).collect()
        } else {
            Default::default()
        };
        let moves_with = |feature: u64| {
            let comp = self.doc.feature(feature).map_or(0, |f| f.component);
            first_path(&self.doc, comp).iter().any(|o| self.moved.contains(o)) || moved_components.contains(&comp)
        };
        let s = &app.session;
        // So is a moving part's shown Origin: drawn where its placement is.
        let origin_moves = s.visibility.shown_component_origins.iter().any(|path| path.iter().any(|o| self.moved.contains(o)));
        self.stale = origin_moves
            || threads_move
            || self.world.sketches.iter().any(|sk| solidcraft_engine::view::sketch_shown(s, sk.feature) && moves_with(sk.feature))
            || self.world.construct.iter().any(|c| s.construction_visible(&c.name) && moves_with(c.feature));
        self.carriers = carriers;
        self.shown = shown;
        self.scene = app.viewport.key;
    }

    /// The body `i` of the world the drag began on stays where it is.
    fn still(&self, i: usize) -> bool {
        self.carried.get(i).is_some_and(Option::is_none)
    }

    /// The corners of each shown body's box where this frame draws it: the still bodies' where
    /// the drag began, each moving body's moved by its carrier's move.
    fn drawn_corners(&self) -> impl Iterator<Item = [Vec3; 8]> + '_ {
        let still = self.still_boxes.iter().map(super::box_corners);
        let moved = self.bodies.iter().map(|b| {
            let delta = self.carriers.get(b.carrier).map_or(IDENTITY, |c| c.delta);
            super::box_corners(&b.bounds).map(|p| apply_point(&delta, p))
        });
        still.chain(moved)
    }
}

/// The occurrence path of a component's first placement (where its sketches are drawn).
fn first_path(doc: &Document, comp: u64) -> Vec<u64> {
    let mut path = Vec::new();
    let mut c = comp;
    for _ in 0..solidcraft_engine::doc::MAX_PLACEMENT_DEPTH {
        if c == 0 {
            break;
        }
        let Some(o) = doc.occurrence_of(c) else { break };
        path.insert(0, o.id);
        c = o.parent;
    }
    path
}

/// The frame can be drawn by moving the bodies: nothing it shows besides them is worked out on
/// the CPU from where they are (a section's outlines, an analysis's colours, a preview, an open
/// dialog's feedback, kept print faces, a face or an edge lit on a moving part, a sketch or
/// construction moving with one, the picture while a design opens, Wireframe's outlines on
/// curved surfaces, #12789, see-through moving bodies where their order is sorted on the CPU).
fn drawable(app: &SolveApp, l: &DragMotions) -> bool {
    // See-through surfaces blended without sorting need nothing from the CPU.
    let sorted_on_the_cpu = !app.viewport.gpu.is_some_and(|g| g.oit);
    // A free drag's highlight is built where the design has its bodies ([`applied_world`]).
    let applied = l.applied.is_some();
    !l.stale
        && !(l.see_through && sorted_on_the_cpu)
        && app.ui.visual_style != 2
        // A dialog draws what it previews or picks where the world shown has it.
        // The Motion Study dialog shows its steps only as these moves (`dialogs_motion::began_on`).
        && (app.dialog.is_none() || crate::dialogs_motion::began_on(app).is_some())
        && !crate::print_face_ui::shown(app)
        && app.session.section.is_empty()
        && super::section_planes(app).is_empty()
        && app.session.active_sketch.is_none()
        && app.session.analysis.is_none()
        && app.session.continuity.is_empty()
        && app.session.isocurves.is_empty()
        && app.session.control_nets.is_empty()
        && !app.preview.active
        && app.preview.effective_replaced().is_empty()
        && !crate::open_meshing::active(app)
        && app.edit_in_place.active.is_none()
        && !crate::render_workspace::active(app)
        && (applied || app.viewport.hover.is_none())
        && app.viewport.hover_feature.is_none()
        && app.viewport.hover_bodies.is_empty()
        && app.viewport.hover_plane.is_none()
        && (applied || app.highlighted().iter().all(|s| lit_moves(l, s)))
}

/// Highlighting `s` draws nothing the motions leave behind. A whole body or occurrence is lit by
/// drawing the model's own triangles again, which move with their body. A face or an edge is
/// geometry of its own, built where the world shown has it: fine on a body that stays.
fn lit_moves(l: &DragMotions, s: &Sel) -> bool {
    match s {
        Sel::Body { .. } | Sel::Occurrence { .. } => true,
        Sel::Face { body: name, .. } | Sel::Edge { body: name, .. } => l.by_name.get(name).is_some_and(|i| l.still(*i)),
        _ => false,
    }
}

/// The drag's motions while this frame is drawn by moving the bodies, for the design the drag
/// began on (a drag that ended, or another design's tab, has none).
fn drawn(app: &SolveApp) -> Option<&DragMotions> {
    let l = app.viewport.joint_motions.as_ref().filter(|l| l.on)?;
    if let Some(now) = &l.applied {
        return (crate::occurrence_drag::active(app) && Arc::ptr_eq(now, &app.session.doc)).then_some(l);
    }
    let (doc, _, _) = began_on(app)?;
    (Arc::ptr_eq(doc, &app.session.doc) && Arc::ptr_eq(&l.doc, doc)).then_some(l)
}

/// This frame's motions: each moving body's slot with its carrier's move; none when the frame is
/// not drawn by moving the bodies.
pub(crate) fn motions(app: &SolveApp) -> Motions {
    let Some(l) = drawn(app) else { return Motions::default() };
    let rows: Vec<MotionRows> = l.carriers.iter().map(|c| rows(&c.delta)).collect();
    Motions::new(l.bodies.iter().filter_map(|b| Some((b.slot, *rows.get(b.carrier)?))))
}

/// Names where this frame draws the moving bodies (0: not moved): what is built from their
/// places (the ground shadow) is built again when it changes.
pub(crate) fn key(app: &SolveApp) -> u64 {
    let Some(l) = drawn(app) else { return 0 };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for c in &l.carriers {
        c.delta.iter().flatten().for_each(|v| v.to_bits().hash(&mut h));
    }
    (l.carriers.len(), l.bodies.len(), l.shown).hash(&mut h);
    h.finish() | 1
}

/// Each shown body's box in the camera's Z-up frame where this frame draws it, for the ground
/// shadow; none when the frame is not drawn by moving the bodies.
pub(crate) fn ground_boxes(app: &SolveApp) -> Option<Vec<Aabb3>> {
    let l = drawn(app)?;
    Some(l.drawn_corners().map(|corners| super::frame_bounds(app, corners.into_iter())).collect())
}

/// The ground the ambient occlusion darkens under the bodies where this frame draws them; none
/// when the frame is not drawn by moving the bodies (the model scene's own then).
pub(crate) fn ground(app: &SolveApp) -> Option<solidcraft_viewport_gpu::view::GroundAo> {
    let l = drawn(app)?;
    super::ground_ao(app, super::frame_bounds(app, l.drawn_corners().flatten()))
}

/// The box round the shown bodies where a frame drawn by moving them shows them.
pub(crate) fn bodies_bounds(app: &SolveApp) -> Option<Aabb3> {
    let l = drawn(app)?;
    let mut b = l.still_bounds;
    for p in l.bodies.iter().flat_map(|m| {
        let delta = l.carriers.get(m.carrier).map_or(IDENTITY, |c| c.delta);
        super::box_corners(&m.bounds).map(move |p| apply_point(&delta, p))
    }) {
        b.add(p);
    }
    Some(b)
}

/// `m` as the motion table takes a move: its three rows, single precision.
fn rows(m: &Mat) -> MotionRows {
    std::array::from_fn(|r| std::array::from_fn(|c| m[c][r] as f32))
}
