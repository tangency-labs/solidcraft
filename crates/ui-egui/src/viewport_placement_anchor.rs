//! Where a label points at a placed part so that it points at the part itself: a spot of its faces
//! the view shows, not one that another body covers. The labels are painted flat over the scene, so
//! the GPU cannot hide a wrong one; this asks the drawn meshes, as the origin's dot does
//! ([`super::origin_hidden_by_body`]). Display only: nothing in the design is decided by it.
//!
//! The spots are kept on the model while nothing changes, and a moving view follows the kept ones
//! instead of casting rays in every frame.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use cad_values::Vec3;
use egui::{Pos2, Rect, vec2};
use solidcraft_engine::SectionPlane;
use solidcraft_engine::doc::{ModelState, mat_mul};

use super::{ActiveBodyNames, BodyBoxes, Proj, joint_motions};
use crate::SolveApp;
use crate::gpu::TriClass;

/// Spots tried along each side of the part of a placement's box the view shows.
const GRID: usize = 9;
/// The part is also looked for this far around a spot, in points, so that the dot painted there
/// does not lie across the edge of another body.
const CLEAR: f32 = 5.0;
/// The rays one placement may need: its preferred spot and the grid, each with four beside it.
const RAYS_EACH: usize = 5 * (GRID * GRID + 1);
/// The rays one frame casts at most; the placements left over wait for the next frame.
const RAYS_A_FRAME: usize = 2 * RAYS_EACH;

/// The spots found for one model state and view, by placement path. `None`: no spot was found.
#[derive(Default)]
pub(crate) struct Anchors(Mutex<Option<Kept>>);

struct Kept {
    state: Arc<ModelState>,
    key: u64,
    at: HashMap<Vec<u64>, Option<Vec3>>,
}

/// Finds the spots for the labels of one frame.
pub(crate) struct Finder<'a> {
    app: &'a SolveApp,
    proj: &'a Proj,
    ctx: &'a egui::Context,
    clip: Rect,
    navigating: bool,
    state: Arc<ModelState>,
    key: u64,
    rays_left: usize,
    scene: Option<Scene>,
}

/// What every ray of a frame reads, worked out for the first one.
struct Scene {
    bounds: BodyBoxes,
    section: Vec<SectionPlane>,
    active: Option<ActiveBodyNames>,
    step: f64,
    classes: HashMap<usize, Vec<TriClass>>,
}

/// What a ray meets first.
enum Seen {
    /// The part, at this point.
    Part(Vec3),
    /// Another body, or nothing.
    Other,
    /// A mesh on the way has no pick index yet.
    Waiting,
}

fn view_key(app: &SolveApp, proj: &Proj, clip: Rect) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    super::origin_hidden_key(app, proj).hash(&mut h);
    [clip.min.x, clip.min.y, clip.max.x, clip.max.y].map(f32::to_bits).hash(&mut h);
    app.session.revision.hash(&mut h);
    app.session.active_occurrence_path.hash(&mut h);
    super::display_opacity_key(app).hash(&mut h);
    app.preview.effective_replaced().hash(&mut h);
    std::mem::discriminant(&app.preferences.isolate_others).hash(&mut h);
    h.finish()
}

impl<'a> Finder<'a> {
    pub(crate) fn new(app: &'a SolveApp, proj: &'a Proj, ctx: &'a egui::Context, clip: Rect, navigating: bool) -> Self {
        let state = crate::open_meshing::shown_world(app);
        let key = view_key(app, proj, clip);
        Self { app, proj, ctx, clip, navigating, state, key, rays_left: RAYS_A_FRAME, scene: None }
    }

    /// Where the view shows the placement at `path`, whose bodies are `own` (indices into the shown
    /// world): `prefer` when the part is seen there, else the nearest spot to it in `shown`, the
    /// part of its box in view. A spot with the part all around it goes before a nearer one at an
    /// edge. `None` when no spot was found, or not yet.
    pub(crate) fn spot(&mut self, path: &[u64], own: &[usize], prefer: Pos2, shown: Rect) -> Option<Pos2> {
        // Wireframe draws no faces, so nothing covers the part.
        if self.app.ui.visual_style == 2 {
            return None;
        }
        if let Some(kept) = self.kept(path) {
            return kept.and_then(|at| self.proj.to_screen(at)).filter(|at| self.clip.contains(*at));
        }
        if self.navigating {
            return None;
        }
        if self.rays_left < RAYS_EACH {
            self.ctx.request_repaint();
            return None;
        }
        let mut spots = vec![prefer];
        if shown.is_positive() {
            let cell = shown.size() / GRID as f32;
            spots.extend((0..GRID * GRID).map(|i| shown.min + cell * vec2((i % GRID) as f32 + 0.5, (i / GRID) as f32 + 0.5)));
        }
        spots.sort_by(|a, b| a.distance_sq(prefer).total_cmp(&b.distance_sq(prefer)));
        let mut found = None;
        'spots: for spot in spots {
            let mut at = None;
            for beside in [vec2(0.0, 0.0), vec2(CLEAR, 0.0), vec2(-CLEAR, 0.0), vec2(0.0, CLEAR), vec2(0.0, -CLEAR)] {
                self.rays_left -= 1;
                match self.look(own, spot + beside) {
                    Seen::Part(point) => at = at.or(Some(point)),
                    Seen::Other => {
                        // The nearest spot at an edge is taken when none is clear of one.
                        found = found.or(at.map(|at| (spot, at)));
                        continue 'spots;
                    }
                    Seen::Waiting => {
                        self.ctx.request_repaint_after(std::time::Duration::from_millis(32));
                        return None;
                    }
                }
            }
            found = at.map(|at| (spot, at));
            break;
        }
        self.keep(path, found.map(|(_, at)| at));
        found.map(|(spot, _)| spot)
    }

    /// The spot kept for `path`: this view's, or while the view moves the one it had before.
    fn kept(&self, path: &[u64]) -> Option<Option<Vec3>> {
        let cache = self.app.viewport.placement_anchors.0.lock().ok()?;
        let kept = cache.as_ref().filter(|kept| Arc::ptr_eq(&kept.state, &self.state) && (self.navigating || kept.key == self.key))?;
        kept.at.get(path).copied()
    }

    fn keep(&self, path: &[u64], at: Option<Vec3>) {
        let Ok(mut cache) = self.app.viewport.placement_anchors.0.lock() else { return };
        match cache.as_mut().filter(|kept| Arc::ptr_eq(&kept.state, &self.state) && kept.key == self.key) {
            Some(kept) => {
                kept.at.insert(path.to_vec(), at);
            }
            None => *cache = Some(Kept { state: self.state.clone(), key: self.key, at: HashMap::from([(path.to_vec(), at)]) }),
        }
    }

    /// What the view shows at `spot`. A see-through body covers nothing, but the part itself is
    /// found also when it is drawn see-through.
    fn look(&mut self, own: &[usize], spot: Pos2) -> Seen {
        let app = self.app;
        let scene = self.scene.get_or_insert_with(|| Scene {
            bounds: super::body_bounds(app, &self.state),
            section: super::section_planes(app),
            active: super::active_body_names(app),
            step: 1e-6 * (1.0 + super::scene_radius(app)),
            classes: HashMap::new(),
        });
        let (o, d) = self.proj.ray(spot);
        let touches =
            |bb: &solidcraft_engine::geom::Aabb3| super::ray_box_span(o, d, bb, bb.diagonal() * 1e-6 + 1e-9).is_some_and(|(_, last)| last >= 0.0);
        let mut near = super::body_tree(app, &scene.bounds).candidates(&scene.bounds, touches);
        // The bodies a joint drag moves are looked at where the frame draws them.
        near.extend(joint_motions::moved_bodies(app));
        near.sort_unstable();
        near.dedup();
        let replaced = app.preview.effective_replaced();
        let mut first: Option<(f64, bool)> = None;
        for i in near {
            let Some(b) = self.state.bodies.get(i) else { continue };
            let is_own = own.contains(&i);
            if !app.body_drawn(&b.name) || replaced.contains(&b.name) || (!is_own && super::isolate_ghost(app, &b.name).is_some()) {
                continue;
            }
            let classes = scene.classes.entry(i).or_insert_with(|| super::face_classes(app, b, &scene.active));
            if !is_own && !classes.is_empty() && !classes.contains(&TriClass::Opaque) {
                continue;
            }
            let (mesh, place) = b.mesh_in_place();
            let place = joint_motions::moved_by(app, i).map_or(place, |delta| mat_mul(&delta, &place));
            // Many rays are cast, so none scans a mesh whose index is still being made.
            let Some(index) = app.viewport.pick_index.of(&mesh) else { return Seen::Waiting };
            let limit = first.map_or(f64::INFINITY, |(t, _)| t);
            let hit = super::first_kept_mesh_face(&mesh, Some(&index), &place, (o, d), limit, scene.step, |t, ti| {
                let class = mesh.tri_face.get(ti).and_then(|face| classes.get(*face as usize)).copied().unwrap_or(TriClass::Opaque);
                (is_own || class == TriClass::Opaque) && crate::view_pick::section_keeps(&scene.section, o + d * t)
            });
            if let Some((t, _)) = hit {
                first = Some((t, is_own));
            }
        }
        match first {
            Some((t, true)) => Seen::Part(o + d * t),
            _ => Seen::Other,
        }
    }
}
