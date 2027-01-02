//! What the ground under the shown bodies needs while some of them move (#46160): a height that
//! stays, and each moving body's box where it is drawn.
//!
//! The ground lies under the lowest body. While a body is dragged, previewed or played through a
//! motion, its lowest point goes up and down, and a ground that followed it took the shadows of
//! the bodies that stay along. So the ground keeps the height it had until the motion is over.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use cad_geom::moved_bounds::{Farthest, PointBoxes};
use solidcraft_engine::doc::display_quality::DisplayQuality;
use solidcraft_engine::doc::{IDENTITY, Mat, ModelBody, apply_point, is_identity, mat_mul, warm_plan_meshes_in_place};
use solidcraft_engine::geom::{Aabb3, Mesh};
use solidcraft_engine::kernel;
use solidcraft_viewport::UpAxis;

use super::SolveApp;

/// A view's ground while bodies move.
#[derive(Default)]
pub(crate) struct Ground {
    /// The ground when nothing moved last.
    rest: std::sync::Mutex<Option<Rest>>,
    /// A manipulator (a triad's arrow or ring, a distance arrow) is being dragged.
    pub(super) dragging: bool,
    /// The model scene has the ground of a motion: once it is over, [`settled`] has the ground.
    moving_scene: bool,
    /// A thread makes the meshes a drag's bodies wait for ([`measure`]).
    meshing: Arc<AtomicBool>,
}

struct Rest {
    design: u64,
    up: UpAxis,
    follows_model: bool,
    height: f64,
}

/// Something the view shows is on the move: dragged by a joint, a triad or by itself, shown where
/// a dialog's preview puts it, or played through a motion.
pub(super) fn moving(app: &SolveApp) -> bool {
    app.viewport.ground.dragging
        || super::joint_motions::shows_frames(app)
        || app.preview.shadow_casts().is_some()
        || crate::occurrence_drag::active(app)
        || crate::occurrence_rotate::active(app)
}

/// The height of the ground under bodies with the box `bounds` (in the camera's Z-up frame): a
/// little under the lowest, or under the origin for raised ones unless the ground follows the
/// model. While something moves all of it stays as it was before, the little gap too, which grows
/// with the box round the bodies.
pub(super) fn height(app: &SolveApp, bounds: Aabb3) -> f64 {
    let follows_model = app.preferences.ground_shadow_follows_model;
    // Raised bodies cast onto the origin. Keep the plane below lower bodies, and
    // retain the former floating ground when requested.
    let level = if follows_model { bounds.min.z } else { bounds.min.z.min(0.0) };
    let height = level - 1e-3 * (1.0 + bounds.diagonal());
    let Ok(mut rest) = app.viewport.ground.rest.lock() else { return height };
    let (design, up) = (app.session.uid, app.cam.up);
    if moving(app) {
        let same = |r: &&Rest| r.design == design && r.up == up && r.follows_model == follows_model;
        return rest.as_ref().filter(same).map_or(height, |r| r.height);
    }
    *rest = height.is_finite().then_some(Rest { design, up, follows_model, height });
    height
}

/// The view shows no ground, so the height it had says nothing any more.
pub(super) fn forget(app: &SolveApp) {
    if let Ok(mut rest) = app.viewport.ground.rest.lock() {
        *rest = None;
    }
}

/// The model scene was built or put together again just now.
pub(super) fn scene_built(app: &mut SolveApp) {
    app.viewport.ground.moving_scene = moving(app);
}

/// The ground for the ambient occlusion when the model scene still has the one of a motion that is
/// over: letting go changes nothing else the scene is built from.
pub(super) fn settled(app: &SolveApp) -> Option<solidcraft_viewport_gpu::view::GroundAo> {
    if !app.viewport.ground.moving_scene || moving(app) {
        return None;
    }
    super::ground_ao(app, super::ground_bounds(app, &crate::open_meshing::shown_world(app)))
}

/// Measures the bodies a drag moves by their meshes ([`MovedBody::measure`]). Those without one wait
/// in one list for a thread of the view, which shares the list out over a few; until then, and where
/// no thread starts (the browser), their boxes are those of their outlines. The next drag's list
/// waits for the meshes already begun for the last one.
pub(super) fn measure<'a>(app: &SolveApp, bodies: impl Iterator<Item = &'a mut MovedBody>, trees: &mut MeshTrees) {
    let q = crate::prefs::drawn_quality(app);
    let mut waiting = Vec::new();
    for b in bodies.filter(|b| b.cold()) {
        b.measure(app, trees);
        if b.waits(q) {
            waiting.push(&b.body);
        }
    }
    let meshing = &app.viewport.ground.meshing;
    if cfg!(target_arch = "wasm32") || waiting.is_empty() || meshing.swap(true, Ordering::AcqRel) {
        return;
    }
    let (done, drag) = (Done(meshing.clone()), Arc::downgrade(&trees.drag));
    let waiting: Vec<ModelBody> = waiting.into_iter().cloned().collect();
    // (`done` goes with the work, also when its thread does not start: a later frame asks again)
    let make = move || {
        let _done = done;
        warm_plan_meshes_in_place(&waiting, q, || drag.strong_count() > 0);
    };
    if let Err(e) = kernel::kernel_thread("drag meshes").spawn(kernel::held_kernel::carrying(make)) {
        log::debug!("no thread for the meshes of a drag: {e}");
    }
}

/// A thread makes the meshes of a drag.
#[cfg(test)]
pub(super) fn meshing(app: &SolveApp) -> bool {
    app.viewport.ground.meshing.load(Ordering::Acquire)
}

/// Says that the thread making a drag's meshes is done when it is dropped.
struct Done(Arc<AtomicBool>);

impl Drop for Done {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// A body a drag moves, with what gives its box wherever it is moved to.
pub(super) struct MovedBody {
    body: ModelBody,
    /// Its box where the drag found it.
    found: Aabb3,
    points: Option<Points>,
}

/// A body's mesh and where it is placed, with the tree of its points, made when it first turns.
struct Points {
    mesh: Arc<Mesh>,
    placed: Mat,
    tree: Arc<OnceLock<PointBoxes>>,
    farthest: Farthest,
}

/// The trees of the meshes a drag moves, by address: placements of one part share theirs.
#[derive(Default)]
pub(super) struct MeshTrees {
    trees: HashMap<usize, (Arc<Mesh>, Arc<OnceLock<PointBoxes>>)>,
    /// Gone with the drag: no mesh is begun for it then.
    drag: Arc<()>,
}

impl MeshTrees {
    fn of(&mut self, mesh: &Arc<Mesh>) -> Arc<OnceLock<PointBoxes>> {
        self.trees.entry(Arc::as_ptr(mesh) as usize).or_insert_with(|| (mesh.clone(), Arc::default())).1.clone()
    }
}

impl MovedBody {
    /// `body`, whose box is `found`.
    pub(super) fn new(app: &SolveApp, body: &ModelBody, found: Aabb3, trees: &mut MeshTrees) -> MovedBody {
        let mut b = MovedBody { body: body.clone(), found, points: None };
        b.measure(app, trees);
        b
    }

    /// Its box is that of its outline, for want of a mesh at the quality it is drawn at.
    pub(super) fn cold(&self) -> bool {
        self.points.is_none()
    }

    /// It is [`MovedBody::cold`] and its mesh was not tried yet.
    pub(super) fn waits(&self, q: DisplayQuality) -> bool {
        self.cold() && !self.body.plan_mesh_in_place_made(q)
    }

    #[cfg(test)]
    pub(super) fn forget_mesh(&mut self) {
        self.points = None;
    }

    /// Takes its points from the mesh [`super::body_bounds`] measures it by, when that is made.
    fn measure(&mut self, app: &SolveApp, trees: &mut MeshTrees) {
        if self.points.is_some() {
            return;
        }
        let q = crate::prefs::drawn_quality(app);
        let made = if self.body.mesh_in_place_made() {
            Some(self.body.mesh_in_place())
        } else if self.body.plan_mesh_in_place_made(q) {
            self.body.plan_mesh_in_place_at(q)
        } else {
            None
        };
        self.points = made.map(|(mesh, placed)| Points { tree: trees.of(&mesh), mesh, placed, farthest: Farthest::default() });
    }

    /// The box round the body moved by `by` from where the drag found it.
    pub(super) fn moved(&mut self, by: &Mat) -> Aabb3 {
        if is_identity(by) || self.found.is_empty() {
            return self.found;
        }
        let only_shifted = is_identity(&[by[0], by[1], by[2], IDENTITY[3]]);
        match &mut self.points {
            Some(p) if !only_shifted => {
                let tree = p.tree.get_or_init(|| PointBoxes::new(&p.mesh.positions));
                tree.moved(&mat_mul(by, &p.placed), &mut p.farthest)
            }
            _ => self.found.image_bounds(|p| apply_point(by, p)),
        }
    }
}
