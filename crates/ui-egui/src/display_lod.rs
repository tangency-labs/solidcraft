//! View-dependent display refinement (#1320): bodies seen up close are drawn from finer display
//! plans, so curved faces, their edges and silhouettes stay smooth as the view zooms in.
//!
//! Each frame the viewport works out every shown body's screen-space error: the chord tolerance
//! of the chosen display quality (Preferences ▸ Graphics) in physical pixels, where the body is
//! nearest the eye. [`refinement_for`] turns that into a refinement step (each halves the chord),
//! with hysteresis. A step not made yet is planned off the UI thread and swapped in when it is
//! ready; until then the body keeps the step it has. Nothing is chosen or swapped in while the
//! camera moves (each swap rebuilds and uploads the whole model scene), only once it has stood
//! still for a moment (`viewport::REFINE_STILL_MS`). Only bodies on screen and big enough get
//! refined, within a triangle budget (the bodies that need it most first) and a cache size.
//!
//! The model scene draws a refined body's faces from the refined plan (on the GPU, or its CPU
//! mesh), and its edges and highlights from that plan's mesh, so a highlight keeps lying on the
//! drawn triangles (#1064). Display only: the reference mesh the model reads, exports and the
//! B-rep never change.

use cad_geom::det::DetMath;
use solidcraft_engine::geom::SliceSort as _;
use solidcraft_engine::geom::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;

use cad_values::Vec3;
use solidcraft_engine::doc::ModelBody;
use solidcraft_engine::doc::display_quality::{DisplayQuality, MAX_REFINE, refinement_for};
use solidcraft_engine::geom::{Aabb3, Mesh};
use solidcraft_kernel::api::DisplayPlan as _;
use solidcraft_kernel::api::TessPlan;

/// Most triangles all refined bodies may draw together (on top of the rest of the model).
pub(crate) const TRIANGLE_BUDGET: usize = 6_000_000;
/// Most bytes the refined plans and meshes kept may take; the least recently drawn go first.
pub(crate) const CACHE_BYTES: usize = 768 << 20;
/// A body smaller than this on screen (its box's longer side, physical pixels) is not refined.
pub(crate) const MIN_PX: f64 = 32.0;
/// Refinements planned at once, off the UI thread.
#[cfg(not(target_arch = "wasm32"))]
const MAX_JOBS: usize = 2;

/// A refined plan and its CPU mesh (none: the body has no plan at that step).
pub(crate) type Refined = Option<(Arc<TessPlan>, Arc<Mesh>)>;

/// Whether the viewport refines at all: `SOLIDCRAFT_DISPLAY_REFINE=0` turns it off (to compare
/// pictures and frame times with and without it).
pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("SOLIDCRAFT_DISPLAY_REFINE").map_or(true, |v| v != "0"))
}

/// What keeps a body's identity ([`body_id`]) its own while the cache holds it.
pub(crate) type Holder = Arc<dyn std::any::Any + Send + Sync>;

/// A body's identity here: the address of its [`ModelBody::display_identity`], which is shared by
/// every copy of the same body across timeline snapshots and held by the cache so the address
/// stays its own. Taking it meshes nothing: a part placed many times is drawn without making its
/// moved copies.
pub(crate) fn body_id(b: &ModelBody) -> (usize, Holder) {
    let holder = b.display_identity();
    (Arc::as_ptr(&holder) as *const () as usize, holder)
}

/// What a body's refinements are kept by: the address of its
/// [`ModelBody::refinement_identity`]. A rigidly placed copy shares its definition's, so every
/// copy of a part, and every pose a motion study moves it to (a new body, of a new [`body_id`],
/// at each step), is drawn from one refinement made once. A body that is its own definition has
/// its [`body_id`].
pub(crate) fn source_id(b: &ModelBody) -> (usize, Holder) {
    let holder = b.refinement_identity();
    (Arc::as_ptr(&holder) as *const () as usize, holder)
}

/// How the camera maps millimetres to pixels.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lens {
    pub eye: Vec3,
    /// Unit direction from the target toward the eye.
    pub back: Vec3,
    /// Orthographic: pixels per millimetre everywhere. Perspective: pixels per millimetre at a
    /// depth of 1 mm (divided by the depth).
    pub scale: f64,
    pub perspective: bool,
    /// Nearest depth considered (mm), so a body around the eye does not ask for infinity.
    pub near: f64,
}

impl Lens {
    /// The view of `cam` in a viewport `height_px` physical pixels high.
    pub fn new(cam: &solidcraft_viewport::Camera, height_px: f64) -> Lens {
        let perspective = cam.fov > 0.0;
        let scale = if perspective { height_px / (2.0 * (cam.fov * 0.5).det_tan()) } else { height_px / (2.0 * cam.half_height()) };
        Lens { eye: cam.eye(), back: cam.back(), scale, perspective, near: (cam.distance * 1e-2).max(1e-3) }
    }

    /// Whether any of a box lies in front of the eye.
    pub fn in_front(&self, b: &Aabb3) -> bool {
        let toward = -self.back;
        let far_corner = Vec3::new(
            if toward.x > 0.0 { b.max.x } else { b.min.x },
            if toward.y > 0.0 { b.max.y } else { b.min.y },
            if toward.z > 0.0 { b.max.z } else { b.min.z },
        );
        !self.perspective || (far_corner - self.eye).dot(toward) > 0.0
    }

    /// Pixels per millimetre where a box comes nearest the eye.
    pub fn px_per_mm(&self, b: &Aabb3) -> f64 {
        if !self.perspective {
            return self.scale;
        }
        // The box's nearest depth along the view: its support point toward the eye.
        let toward = -self.back;
        let near_corner = Vec3::new(
            if toward.x > 0.0 { b.min.x } else { b.max.x },
            if toward.y > 0.0 { b.min.y } else { b.max.y },
            if toward.z > 0.0 { b.min.z } else { b.max.z },
        );
        let depth = (near_corner - self.eye).dot(toward);
        self.scale / depth.max(self.near)
    }
}

/// The screen-space error (physical pixels) of drawing a body of `size` at `q` and its box's
/// projected extent (`screen_px`, physical pixels; `None` when the box is not on screen).
pub(crate) fn error_px(q: DisplayQuality, size: f64, bounds: &Aabb3, screen_px: Option<f64>, lens: &Lens) -> f64 {
    match screen_px {
        Some(px) if px >= MIN_PX => q.chord(size) * lens.px_per_mm(bounds),
        _ => 0.0,
    }
}

/// One shown body as the refinement sees it this frame.
pub(crate) struct Candidate<'a> {
    pub body: &'a ModelBody,
    /// The chosen level's screen-space error ([`error_px`]).
    pub err_px: f64,
    /// Its id ([`body_id`]).
    pub id: usize,
    /// Triangles at the chosen level (an estimate of the step-0 count); `None`: its mesh's,
    /// counted only if it may be refined.
    pub triangles: Option<usize>,
}

struct Entry {
    /// Keeps the body's id address its own while the entry lives.
    _holder: Holder,
    refined: Refined,
    bytes: usize,
    used: u64,
}

#[cfg(not(target_arch = "wasm32"))]
struct Job {
    key: (usize, DisplayQuality, u8),
    holder: Holder,
    rx: std::sync::mpsc::Receiver<Refined>,
}

/// What the refinement holds now (`ui.inspect` → `display_lod`).
#[derive(Clone, Debug, Default, serde::Serialize)]
pub(crate) struct Stats {
    /// Bodies drawn finer than the chosen level.
    pub refined_bodies: usize,
    /// Triangles those bodies draw.
    pub refined_triangles: usize,
    /// Refined plans and meshes kept, and their bytes.
    pub cached: usize,
    pub cache_bytes: usize,
    /// Refinements being planned.
    pub planning: usize,
    /// Refinements planned so far, and the time they took (ms, off the UI thread).
    pub planned: usize,
    pub planning_ms: f64,
    /// Time the last choice of steps took on the UI thread (ms).
    pub choose_ms: f64,
    /// Bodies whose edges are drawn simplified ([`crate::edge_detail`]).
    pub simplified_edges: usize,
}

/// The refinement state of a viewport.
#[derive(Default)]
pub(crate) struct Lod {
    /// The step each body is drawn at, by [`body_id`] (absent: 0, the chosen level).
    shown: HashMap<usize, u8>,
    /// The display quality the steps in `shown` are steps of.
    shown_quality: Option<DisplayQuality>,
    /// The refinements made, by [`source_id`]: in the frame of a placed copy's definition.
    cache: HashMap<(usize, DisplayQuality, u8), Entry>,
    /// A placed copy's refinement moved into its place, by [`body_id`]: made the first time the
    /// scene asks for it ([`Lod::refined`]), kept while the copy is drawn at that step.
    moved: std::cell::RefCell<HashMap<(usize, DisplayQuality, u8), (Holder, Arc<TessPlan>, Arc<Mesh>)>>,
    #[cfg(not(target_arch = "wasm32"))]
    jobs: Vec<Job>,
    /// The web plans one refinement per frame: more are waiting.
    #[cfg(target_arch = "wasm32")]
    more: bool,
    /// The edge tolerance step each body's edges are drawn at, by [`body_id`] (absent: the edges
    /// as meshed). See [`crate::edge_detail`].
    edges: HashMap<usize, i8>,
    /// Bumped whenever a body's drawn step or edge step changes (part of the scene's key).
    pub generation: u64,
    clock: u64,
    pub stats: Stats,
}

impl Lod {
    /// The refined plan and mesh `b` is drawn from, when it is drawn finer than the chosen level.
    pub fn refined(&self, b: &ModelBody, q: DisplayQuality) -> Refined {
        let (id, holder) = body_id(b);
        let k = *self.shown.get(&id)?;
        let source = self.cache.get(&(source_id(b).0, q, k))?.refined.as_ref()?;
        if b.placed_definition().is_none() {
            return Some(source.clone());
        }
        let mut moved = self.moved.borrow_mut();
        let (_, plan, mesh) = moved.entry((id, q, k)).or_insert_with(|| {
            let (plan, mesh) = b.refined_in_place(source);
            (holder, plan, mesh)
        });
        Some((plan.clone(), mesh.clone()))
    }

    /// The tolerance (mm) `b`'s edges are simplified to, or 0 to draw them as meshed.
    pub fn edge_tolerance(&self, b: &ModelBody) -> f64 {
        self.edge_tolerance_of(body_id(b).0)
    }

    /// [`Self::edge_tolerance`] of the body whose [`body_id`] is `id`.
    pub fn edge_tolerance_of(&self, id: usize) -> f64 {
        self.edges.get(&id).map_or(0.0, |&step| crate::edge_detail::tolerance(step))
    }

    /// Choose each body's edge step from the most pixels per millimetre it can come to (`None`:
    /// as meshed) and the chord its edges were meshed to (mm), with
    /// [`crate::edge_detail::hysteresis`]. A body whose tolerance would be under half its chord
    /// keeps its edges as meshed: there is next to nothing to drop. Bodies left out keep no step.
    /// Choose each body's edge step, with the [`body_id`]s of the bodies whose step changed: the scene
    /// rebuilds just the blocks those bodies are in ([`super::viewport::patch_edge_steps`]), the
    /// per-block cache keeping every other block.
    pub fn update_edges_changed(&mut self, wanted: impl IntoIterator<Item = (usize, Option<f64>, f64)>) -> Vec<usize> {
        let mut next = HashMap::with_capacity(self.edges.len());
        for (id, ppm, chord) in wanted {
            let Some(step) = ppm.and_then(crate::edge_detail::step_for) else { continue };
            let step = crate::edge_detail::hysteresis(self.edges.get(&id).copied(), step);
            if crate::edge_detail::tolerance(step) >= chord * 0.5 {
                next.insert(id, step);
            }
        }
        let mut changed: std::collections::HashSet<usize> =
            self.edges.iter().filter(|(id, step)| next.get(id) != Some(step)).map(|(id, _)| *id).collect();
        changed.extend(next.iter().filter(|(id, step)| self.edges.get(id) != Some(step)).map(|(id, _)| *id));
        let changed: Vec<usize> = changed.into_iter().collect();
        self.edges = next;
        self.stats.simplified_edges = self.edges.len();
        if !changed.is_empty() {
            self.generation += 1;
        }
        changed
    }

    /// The step `b` is drawn at.
    #[cfg(test)]
    pub fn step(&self, b: &ModelBody) -> u8 {
        self.shown.get(&body_id(b).0).copied().unwrap_or(0)
    }

    /// Choose each candidate's step, start planning the steps not made yet, and swap in those
    /// that are ready. `live` are the ids of every body in the model now (hidden ones too): the
    /// cache drops the others. Returns whether any body's drawn step changed.
    pub fn update(&mut self, q: DisplayQuality, candidates: Vec<Candidate<'_>>, live: &std::collections::HashSet<usize>) -> bool {
        self.clock += 1;
        self.collect();
        let mut changed = false;
        // A step of another quality is not a step of this one (#15989): kept, it would hold the
        // body at the new level's step 0, coarser than the level it was switched from.
        if self.shown_quality.replace(q) != Some(q) && !self.shown.is_empty() {
            self.shown.clear();
            changed = true;
        }
        // A body drawn as chosen that its error leaves there changes nothing (most of a large
        // assembly, and every body off screen): only the others are ranked.
        let candidates: Vec<Candidate<'_>> =
            candidates.into_iter().filter(|c| self.shown.contains_key(&c.id) || refinement_for(c.err_px, 0, MAX_REFINE) > 0).collect();
        // The bodies that need it most first, within the triangle budget.
        let mut order: Vec<usize> = (0..candidates.len()).collect();
        order.sort_by_erased(|&a, &b| candidates[b].err_px.total_cmp(&candidates[a].err_px));
        let mut remaining = TRIANGLE_BUDGET;
        let mut wanted: Vec<(usize, u8)> = Vec::new();
        let mut requests: Vec<(usize, u8)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let sources: Vec<usize> = candidates.iter().map(|c| source_id(c.body).0).collect();
        for i in order {
            let c = &candidates[i];
            let id = c.id;
            let source = sources[i];
            if !seen.insert(id) {
                continue;
            }
            let current = self.shown.get(&id).copied().unwrap_or(0);
            let mut k = refinement_for(c.err_px, current, MAX_REFINE);
            let triangles = std::cell::OnceCell::new();
            let base = || *triangles.get_or_init(|| c.triangles.unwrap_or_else(|| c.body.mesh_in_place().0.triangles.len()));
            let estimate =
                |k: u8| self.cache.get(&(source, q, k)).and_then(|e| e.refined.as_ref()).map_or_else(|| base() << k, |(_, m)| m.triangles.len());
            while k > 0 && estimate(k) > remaining {
                k -= 1;
            }
            if k > 0 {
                remaining -= estimate(k);
            }
            wanted.push((i, k));
        }
        for (i, k) in wanted {
            let id = candidates[i].id;
            let current = self.shown.get(&id).copied().unwrap_or(0);
            if k == current {
                continue;
            }
            if k == 0 {
                self.shown.remove(&id);
                changed = true;
                continue;
            }
            match self.cache.get(&(sources[i], q, k)) {
                Some(e) if e.refined.is_some() => {
                    self.shown.insert(id, k);
                    changed = true;
                }
                // The planner refused this step: keep what is drawn.
                Some(_) => {}
                None => requests.push((i, k)),
            }
        }
        self.start(q, &candidates, requests);
        // Keep the steps drawn now from being evicted.
        let shown_sources: HashMap<usize, usize> = candidates.iter().zip(&sources).map(|(c, s)| (c.id, *s)).collect();
        for (id, k) in &self.shown {
            if let Some(e) = shown_sources.get(id).and_then(|s| self.cache.get_mut(&(*s, q, *k))) {
                e.used = self.clock;
            }
        }
        self.shown.retain(|id, _| live.contains(id));
        let shown = &self.shown;
        self.moved.get_mut().retain(|(id, mq, k), _| *mq == q && shown.get(id) == Some(k));
        self.evict(live);
        self.refresh_stats(q);
        if changed {
            self.generation += 1;
        }
        changed
    }

    /// Whether refinements are still being planned (the viewport repaints to collect them).
    pub fn busy(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            !self.jobs.is_empty()
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.more
        }
    }

    fn insert(&mut self, key: (usize, DisplayQuality, u8), holder: Holder, refined: Refined) {
        let bytes = refined.as_ref().map_or(0, |(plan, mesh)| mesh_bytes(mesh) + plan.vertex_count() * 48 + mesh.triangles.len() * 12);
        self.cache.insert(key, Entry { _holder: holder, refined, bytes, used: self.clock });
    }

    /// Collect finished refinements; whether any finished. They are swapped in by the next
    /// choice of steps ([`Lod::update`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn collect(&mut self) -> bool {
        let mut done = Vec::new();
        self.jobs.retain(|j| match j.rx.try_recv() {
            Ok(r) => {
                done.push((j.key, j.holder.clone(), r));
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                done.push((j.key, j.holder.clone(), None));
                false
            }
        });
        let any = !done.is_empty();
        for (key, holder, r) in done {
            self.insert(key, holder, r);
        }
        any
    }

    #[cfg(target_arch = "wasm32")]
    pub fn collect(&mut self) -> bool {
        self.more
    }

    /// Plan the requested steps: off the UI thread, a few at a time, the most needed first (the
    /// web has no threads: one per frame, right away).
    fn start(&mut self, q: DisplayQuality, candidates: &[Candidate<'_>], mut requests: Vec<(usize, u8)>) {
        requests.sort_by_erased(|a, b| candidates[b.0].err_px.total_cmp(&candidates[a.0].err_px));
        #[cfg(not(target_arch = "wasm32"))]
        for (i, k) in requests {
            if self.jobs.len() >= MAX_JOBS {
                break;
            }
            let body = candidates[i].body.clone();
            let (id, holder) = source_id(&body);
            let key = (id, q, k);
            if self.jobs.iter().any(|j| j.key.0 == id) {
                continue;
            }
            let (tx, rx) = std::sync::mpsc::channel();
            let spawned = std::thread::Builder::new().name("display-refine".into()).spawn(move || {
                let t0 = std::time::Instant::now();
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| body.refined_source(q, k))).ok().flatten();
                log::debug!("refined {} {k} steps in {:.1} ms", body.name, t0.elapsed().as_secs_f64() * 1e3);
                PLANNING_US.fetch_add(t0.elapsed().as_micros() as u64, std::sync::atomic::Ordering::Relaxed);
                let _ = tx.send(r);
            });
            match spawned {
                Ok(_) => self.jobs.push(Job { key, holder, rx }),
                Err(e) => {
                    log::warn!("display refinement: {e}");
                    break;
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.more = requests.len() > 1;
        }
        #[cfg(target_arch = "wasm32")]
        if let Some((i, k)) = requests.into_iter().next() {
            let body = candidates[i].body;
            let (id, holder) = source_id(body);
            let r = body.refined_source(q, k);
            self.insert((id, q, k), holder, r);
        }
    }

    /// Drop what belongs to bodies no longer in the model, then the least recently drawn steps
    /// until the cache fits its budget.
    fn evict(&mut self, live: &std::collections::HashSet<usize>) {
        self.cache.retain(|(id, _, _), _| live.contains(id));
        let mut total: usize = self.cache.values().map(|e| e.bytes).sum();
        if total <= CACHE_BYTES {
            return;
        }
        let mut by_age: Vec<((usize, DisplayQuality, u8), u64, usize)> = self.cache.iter().map(|(k, e)| (*k, e.used, e.bytes)).collect();
        by_age.sort_by_key_erased(|(_, used, _)| *used);
        for (key, used, bytes) in by_age {
            if total <= CACHE_BYTES || used == self.clock {
                break;
            }
            self.cache.remove(&key);
            total -= bytes;
        }
    }

    fn refresh_stats(&mut self, q: DisplayQuality) {
        let drawn: Vec<&Entry> = self.shown.iter().filter_map(|(id, k)| self.cache.get(&(*id, q, *k))).collect();
        self.stats.refined_bodies = drawn.len();
        self.stats.refined_triangles = drawn.iter().filter_map(|e| e.refined.as_ref()).map(|(_, m)| m.triangles.len()).sum();
        self.stats.cached = self.cache.len();
        self.stats.cache_bytes = self.cache.values().map(|e| e.bytes).sum();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.stats.planning = self.jobs.len();
        }
        self.stats.planning_ms = PLANNING_US.load(std::sync::atomic::Ordering::Relaxed) as f64 / 1e3;
        self.stats.planned = self.cache.len();
    }

    /// Plan a step right away and draw `b` at it (tests).
    #[cfg(test)]
    pub fn force(&mut self, b: &ModelBody, q: DisplayQuality, k: u8) -> bool {
        let (source, holder) = source_id(b);
        let r = b.refined_source(q, k);
        let ok = r.is_some();
        self.insert((source, q, k), holder, r);
        if ok {
            self.shown.insert(body_id(b).0, k);
            self.generation += 1;
        }
        ok
    }
}

/// Microseconds spent planning refinements (all threads).
static PLANNING_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn mesh_bytes(m: &Mesh) -> usize {
    m.positions.len() * 24
        + m.normals.len() * 24
        + m.triangles.len() * 12
        + m.tri_face.len() * 4
        + m.edges.iter().map(|e| e.len() * 24).sum::<usize>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_viewport::Camera;

    fn cylinder() -> ModelBody {
        let body = solidcraft_engine::kernel::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        ModelBody::new("Body1".into(), body, 1)
    }

    /// Zooming in raises the error with the pixels per millimetre, perspective or not, and a
    /// box nearer the eye counts more.
    #[test]
    fn the_error_follows_the_zoom() {
        let b = Aabb3 { min: Vec3::new(-10.0, -10.0, 0.0), max: Vec3::new(10.0, 10.0, 20.0) };
        let q = DisplayQuality::Normal;
        for fov in [0.0, 0.6] {
            let mut cam = Camera { distance: 200.0, fov, ..Camera::default() };
            let far = error_px(q, 30.0, &b, Some(300.0), &Lens::new(&cam, 1000.0));
            cam.distance = 50.0;
            let near = error_px(q, 30.0, &b, Some(1200.0), &Lens::new(&cam, 1000.0));
            assert!(near > far * 3.0, "fov {fov}: {far} -> {near}");
            assert_eq!(error_px(q, 30.0, &b, None, &Lens::new(&cam, 1000.0)), 0.0, "off screen");
            assert_eq!(error_px(q, 30.0, &b, Some(MIN_PX / 2.0), &Lens::new(&cam, 1000.0)), 0.0, "too small");
        }
        // Orthographic: chord × pixels per mm.
        let cam = Camera { distance: 100.0, fov: 0.0, ..Camera::default() };
        let e = error_px(q, 30.0, &b, Some(500.0), &Lens::new(&cam, 800.0));
        assert!((e - q.chord(30.0) * 800.0 / (2.0 * cam.half_height())).abs() < 1e-12);
    }

    /// A close-up refines the body (planned off the thread, then swapped in), a step finer has
    /// more triangles and stays within its chord, and zooming back out returns to the chosen level.
    #[test]
    fn a_close_up_refines_and_zooming_out_returns() {
        let b = cylinder();
        let q = DisplayQuality::Normal;
        let live: std::collections::HashSet<usize> = [body_id(&b).0].into();
        let base = b.plan_mesh_at(q).unwrap().triangles.len();
        let mut lod = Lod::default();
        let cand = |err: f64| vec![Candidate { body: &b, id: body_id(&b).0, err_px: err, triangles: Some(base) }];
        assert!(!lod.update(q, cand(0.5), &live));
        assert_eq!(lod.step(&b), 0);
        // 6 px of error: three steps.
        let mut swapped = false;
        for _ in 0..2000 {
            swapped |= lod.update(q, cand(6.0), &live);
            if lod.step(&b) == 3 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(swapped && lod.step(&b) == 3, "refined to step {}", lod.step(&b));
        let (_, mesh) = lod.refined(&b, q).unwrap();
        assert!(mesh.triangles.len() > base * 2, "{} vs {base}", mesh.triangles.len());
        let r = |v: Vec3| (v.x * v.x + v.y * v.y).sqrt();
        let sag = mesh
            .triangles
            .iter()
            .zip(&mesh.tri_face)
            // The side wall's own triangles: the flat caps have corners on the rim too.
            .filter(|(_, f)| {
                matches!(
                    solidcraft_engine::kernel::face_surface(&b.body, **f as usize),
                    Some(solidcraft_engine::kernel::FaceSurface::Cylinder { .. })
                )
            })
            .map(|(t, _)| t.map(|i| mesh.positions[i as usize]))
            .filter(|t| t.iter().all(|p| (r(*p) - 10.0).abs() < 1e-9))
            .map(|[a, b, c]| 10.0 - r((a + b + c) * (1.0 / 3.0)))
            .fold(0.0, f64::max);
        assert!(sag <= q.refined_chord(b.body.size(), 3) * 1.01, "sag {sag}");
        // Refining never makes (or replaces) the reference mesh.
        assert!(b.cached_mesh().is_none());
        // Zoomed out a little: kept; far out: the chosen level.
        assert!(!lod.update(q, cand(3.0), &live));
        assert_eq!(lod.step(&b), 3);
        assert!(lod.update(q, cand(0.1), &live));
        assert_eq!(lod.step(&b), 0);
        assert!(lod.refined(&b, q).is_none());
        // Back in: swapped from the cache at once.
        assert!(lod.update(q, cand(6.0), &live));
        assert_eq!(lod.step(&b), 3);
        // A finer quality chosen while zoomed in (#15989): refined at its own steps, never left at
        // its step 0, coarser than the refined Normal it replaces.
        let fine = DisplayQuality::Fine;
        let fine_err = 6.0 * fine.chord_fraction() / q.chord_fraction();
        for _ in 0..2000 {
            lod.update(fine, vec![Candidate { body: &b, id: body_id(&b).0, err_px: fine_err, triangles: Some(base) }], &live);
            if lod.refined(&b, fine).is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(lod.step(&b), 2, "1.8 px of error at Fine: two steps");
        assert!(lod.refined(&b, fine).is_some());
        // The body leaves the model: dropped.
        lod.update(q, Vec::new(), &Default::default());
        assert_eq!(lod.stats.cached, 0);
        assert_eq!(lod.step(&b), 0);
    }

    /// A part a motion study turns is a new body at each step (another [`body_id`]), a placed copy
    /// of the same definition. Its refinement is made once: the next pose is drawn at the step
    /// at once, from the refinement moved into its place, and nothing is planned again. Before,
    /// each pose planned its own, which the next step dropped unused: a long thin part, refined
    /// as soon as it was on screen, kept two threads planning through the whole study.
    #[test]
    fn a_part_turned_by_a_motion_study_is_refined_once() {
        use serde_json::json;
        let mut s = solidcraft_engine_app::session();
        let run = |s: &mut solidcraft_engine::Session, id: &str, p: serde_json::Value| s.execute(id, &p).unwrap();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, -20], "body_name": "Base", "name": "Base"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"diameter": 6, "height": 600, "base": [0, 0, 0], "axis": [1, 0, 0], "body_name": "Lead", "name": "Lead"}),
        );
        for (name, grounded, feature) in [("Static", true, "Base"), ("Rotor", false, "Lead")] {
            run(&mut s, "component.create", json!({"name": name, "parent": "root", "activate": false, "grounded": grounded}));
            run(&mut s, "component.move_features", json!({"features": [feature], "component": name}));
        }
        run(
            &mut s,
            "joint.as_built",
            json!({"type": "revolute", "a": "Static", "b": "Rotor", "at": {"point": [0, 0, 0], "z": [0, 0, 1]}, "name": "J"}),
        );
        run(&mut s, "motion.study", json!({"name": "Spin", "steps": 10, "keys": [{"joint": "J", "points": [[0, 0], [10, 90]]}]}));
        let pose = |s: &mut solidcraft_engine::Session, step: u32| {
            run(s, "motion.play", json!({"study": "Spin", "step": step}));
            s.world_state().unwrap().bodies.iter().find(|b| b.name == "Lead").unwrap().clone()
        };
        let (a, b) = (pose(&mut s, 1), pose(&mut s, 2));
        assert_ne!(body_id(&a).0, body_id(&b).0, "each step is a new body");
        assert_eq!(source_id(&a).0, source_id(&b).0, "of one definition");
        let q = DisplayQuality::Normal;
        let live = |b: &ModelBody| -> std::collections::HashSet<usize> { [body_id(b).0, source_id(b).0].into() };
        fn cand(b: &ModelBody) -> Vec<Candidate<'_>> {
            vec![Candidate { body: b, id: body_id(b).0, err_px: 6.0, triangles: None }]
        }
        let mut lod = Lod::default();
        for _ in 0..2000 {
            lod.update(q, cand(&a), &live(&a));
            if lod.step(&a) == 3 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(lod.step(&a), 3);
        let (plan_a, mesh_a) = lod.refined(&a, q).unwrap();
        // The next pose: drawn at the step in the same choice, planning nothing.
        assert!(lod.update(q, cand(&b), &live(&b)), "swapped in at once");
        assert_eq!(lod.step(&b), 3);
        assert_eq!(lod.stats.planning, 0, "nothing planned again");
        assert_eq!(lod.stats.cached, 1, "one refinement for both poses");
        let (plan_b, mesh_b) = lod.refined(&b, q).unwrap();
        assert_eq!(plan_b.vertex_count(), plan_a.vertex_count());
        assert_eq!(mesh_b.triangles, mesh_a.triangles);
        // In the pose's own place: within the refined chord of the body's surface there.
        let bounds = b.outline_bounds();
        for p in &mesh_b.positions {
            assert!(
                p.x >= bounds.min.x - 1e-6 && p.x <= bounds.max.x + 1e-6 && p.y >= bounds.min.y - 1e-6 && p.y <= bounds.max.y + 1e-6,
                "{p:?} outside {bounds:?}"
            );
        }
        assert_ne!(mesh_b.positions, mesh_a.positions, "moved, not the first pose's");
        // The moved copy is made once while it is drawn.
        assert!(Arc::ptr_eq(&lod.refined(&b, q).unwrap().1, &mesh_b));
    }

    /// The budget refines the bodies that need it most and leaves the rest at the chosen level.
    #[test]
    fn the_budget_goes_to_the_largest_errors() {
        let (a, b) = (cylinder(), cylinder());
        let q = DisplayQuality::Normal;
        let live: std::collections::HashSet<usize> = [body_id(&a).0, body_id(&b).0].into();
        let mut lod = Lod::default();
        // Each would want four steps at 3M triangles a step-0 count: only the first fits.
        let cands = vec![
            Candidate { body: &a, id: body_id(&a).0, err_px: 2.0, triangles: Some(TRIANGLE_BUDGET / 3) },
            Candidate { body: &b, id: body_id(&b).0, err_px: 12.0, triangles: Some(TRIANGLE_BUDGET / 3) },
        ];
        // Distinct bodies (two ModelBody::new calls), so distinct ids.
        assert_ne!(body_id(&a).0, body_id(&b).0);
        lod.update(q, cands, &live);
        assert_eq!(lod.stats.planning, 1, "one refinement fits the budget");
        #[cfg(not(target_arch = "wasm32"))]
        assert_eq!(lod.jobs[0].key.0, body_id(&b).0, "the larger error first");
    }
}
