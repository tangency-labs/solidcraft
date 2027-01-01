//! View-dependent display refinement (#1320): bodies seen up close are drawn from finer display
//! plans, so curved faces, their edges and silhouettes stay smooth as the view zooms in.
//!
//! Each frame the viewport works out every shown body's screen-space error: the chord tolerance
//! of the chosen display quality (Preferences ▸ Graphics) in physical pixels, where the body is
//! nearest the eye. [`refinement_for`] turns that into a refinement step (each halves the chord),
//! with hysteresis. A step not made yet is planned off the UI thread and swapped in when it is
//! ready; until then the body keeps the step it has. The web app has no threads: there a step is
//! planned in the frame that asks for it, one a frame, and the window waits for it. Nothing is chosen or swapped in while the
//! camera moves (each swap rebuilds and uploads the whole model scene), only once it has stood
//! still for a moment (`viewport::REFINE_STILL_MS`). Only bodies on screen and big enough get
//! refined, within a triangle budget (the bodies that need it most first) and a cache size.
//!
//! Of a heavy body ([`WHOLE_TRIANGLES`]) much longer or wider than the picture only the part seen is
//! refined ([`seen`]): its plan is made finer inside a box round that part, and no finer than
//! [`REST`] elsewhere, still one closed mesh. An 800 mm ball screw zoomed in on three turns was planned finer
//! over all of its 148 turns, which took seconds and ran into the mesher's limits, so the thread
//! seen came out coarse (#7961). The box has a margin and lies on a grid ([`GridBox`]): a small pan
//! keeps the plan, and a larger one draws what is there until the next plan is ready. Not in the web
//! app ([`PARTS`]), where every such pan would hold the window up: a body is refined whole there, once
//! for each zoom step, and panning over it plans nothing.
//!
//! The model scene draws a refined body's faces from the refined plan (on the GPU, or its CPU
//! mesh), and its edges and highlights from that plan's mesh, so a highlight keeps lying on the
//! drawn triangles (#1064). Display only: the reference mesh the model reads, exports and the
//! B-rep never change.

use cad_geom::det::DetMath;
use cad_geom::view_part::{GridBox, ViewVolume, surface_share};
use solidcraft_engine::geom::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;

use cad_values::Vec3;
use solidcraft_engine::doc::ModelBody;
use solidcraft_engine::doc::display_quality::{COARSEN_PX, DisplayQuality, MAX_REFINE, refinement_for};
use solidcraft_engine::geom::{Aabb3, Mesh};
use solidcraft_kernel::api::DisplayPlan as _;
use solidcraft_kernel::api::TessPlan;

/// Most triangles all refined bodies may draw together (on top of the rest of the model).
pub(crate) const TRIANGLE_BUDGET: usize = 6_000_000;
/// Most bytes the refined plans and meshes kept may take; the least recently drawn go first.
pub(crate) const CACHE_BYTES: usize = 768 << 20;
/// What every kept step counts for against [`CACHE_BYTES`], beside its plan and mesh. A step the
/// planner refused has neither: a pan over a body it refuses keeps one more for each box asked for,
/// and these have a bound too (pinned by `refused_steps_are_dropped_with_age_too`).
const ENTRY_BYTES: usize = 16 * 1024;
/// A body smaller than this on screen (its box's longer side, physical pixels) is not refined.
pub(crate) const MIN_PX: f64 = 32.0;
/// Error (physical pixels) of the chosen level under which nothing is refined, and a body refined
/// once steps back to it ([`refinement_for`] at step 1): what is seen only from so far off needs
/// no finer mesh.
const FAR_PX: f64 = 2.0 * COARSEN_PX;
/// Most of a body's surface ([`surface_share`]) that is refined on its own. A body seen over more
/// of itself is refined whole: planning the rest again for the next view would cost more than it
/// saves.
const MOST_SEEN: f64 = 0.5;
/// The level outside the part seen, where the chosen one is finer (#7961). The rest of the body is
/// not in the picture, but it is most of what such a plan costs: a close view of an 800 mm ball
/// screw at Fine, four steps finer, was planned in 2.35 s with the rest at Fine and in 0.61 s with
/// it at Normal. Not a coarser one still: a view that moves off the box shows the rest until it
/// stands still.
const REST: DisplayQuality = DisplayQuality::Normal;
/// A body refined whole to at most this many triangles always is: it is planned in a moment, once
/// for every view of it, where the part a view shows would be planned again as the view moves.
const WHOLE_TRIANGLES: usize = 50_000;
/// Whether the part seen of a heavy body is refined on its own: where its next part can be planned
/// off the UI thread.
const PARTS: bool = cfg!(not(target_arch = "wasm32"));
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
        self.px_per_mm_at((near_corner - self.eye).dot(toward))
    }

    /// Pixels per millimetre at a depth from the eye.
    fn px_per_mm_at(&self, depth: f64) -> f64 {
        if self.perspective { self.scale / depth.max(self.near) } else { self.scale }
    }

    /// The space `cam`'s view shows in a viewport `aspect` times as wide as it is high.
    pub fn volume(cam: &solidcraft_viewport::Camera, aspect: f64) -> ViewVolume {
        let (right, up, back) = cam.basis();
        let half_height = if cam.fov > 0.0 { None } else { Some(cam.half_height()) };
        // A picture moved in the lens plane shows more to one side; the volume stays in the middle.
        let [x, y] = cam.shift.map(|share| 2.0 * share.abs());
        ViewVolume::of_picture(cam.eye(), [right, up, back], cam.fov, half_height, aspect).widened([1.0 + x / aspect, 1.0 + y])
    }

    /// The space a picture painted over `paint` shows of `cam`'s view framed in `frame`, which it may
    /// run past to any side (the focused view of a tiled window). The view stays in the middle of the
    /// volume, so where the picture runs past one side only, the volume holds as much on the other too.
    pub fn volume_painted(cam: &solidcraft_viewport::Camera, frame: egui::Rect, paint: egui::Rect) -> ViewVolume {
        let (w, h) = (f64::from(frame.width().max(1.0)), f64::from(frame.height().max(1.0)));
        let past = |before: f32, after: f32| f64::from(before.max(after).max(0.0));
        let x = past(frame.left() - paint.left(), paint.right() - frame.right());
        let y = past(frame.top() - paint.top(), paint.bottom() - frame.bottom());
        Lens::volume(cam, w / h).widened([1.0 + 2.0 * x / w, 1.0 + 2.0 * y / h])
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

/// The part a view shows of a body much longer or wider than the picture ([`seen`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Near {
    /// The box round it, in the frame the body's refinements are made in ([`source_id`]).
    pub part: Aabb3,
    /// The box a plan made for it is finer in.
    pub focus: GridBox,
    /// About how much of the body's surface lies in that box.
    pub share: f64,
    /// The level the rest of the body is planned at.
    pub rest: DisplayQuality,
}

/// What a view asks of a body with the box `bounds`, whose chosen level is `err_px` off at the box's
/// nearest corner ([`error_px`]): the error to refine it for, and the part to refine when that is
/// a small part of the body.
///
/// The part is what `view` shows of the box, as far off as the chosen level's error still counts
/// ([`FAR_PX`]). When it is small beside the body, the error is taken where the part comes nearest
/// the eye: the box's own nearest corner may be far outside the picture. A body seen over most of
/// itself keeps its error and is refined whole, as is one whose part cannot be told.
///
/// The rest of it is planned at [`REST`] where that is coarser than `q`. The part then reaches as far
/// off as the error of that level counts, so nothing in the picture is drawn coarser than before by
/// more than [`FAR_PX`]; where the part grows past [`MOST_SEEN`] by that, the rest stays at `q`.
pub(crate) fn seen(b: &ModelBody, bounds: &Aabb3, q: DisplayQuality, err_px: f64, lens: &Lens, view: &ViewVolume) -> (f64, Option<Near>) {
    if err_px <= FAR_PX {
        return (err_px, None);
    }
    let chord = q.chord(b.body.size());
    // A placed copy is refined in its definition's frame, which every copy shares: the view goes there.
    let (view, whole) = match b.placed_mesh_transform() {
        None => (*view, *bounds),
        Some((_, place)) => {
            let Some(back) = solidcraft_engine::doc::mat_inverse(&place) else { return (err_px, None) };
            let (point, direction) = (solidcraft_engine::doc::apply_point, solidcraft_engine::doc::apply_vector);
            (view.moved(|p| point(&back, p), |v| direction(&back, v)), b.reference_bounds())
        }
    };
    // What the picture shows of it as far off as the error of `level` counts.
    let shown = |level: DisplayQuality| {
        let deepest = if view.perspective { lens.scale * level.chord(b.body.size()) / FAR_PX } else { f64::INFINITY };
        ViewVolume { depth: [view.depth[0], deepest], ..view }.part_of(&whole)
    };
    let near = |rest: DisplayQuality| {
        let part = shown(rest)?.bounds;
        let focus = GridBox::around(&part)?;
        let share = surface_share(&focus.bounds(), &whole);
        (share <= MOST_SEEN).then_some(Near { part, focus, share, rest })
    };
    let Some(nearest) = shown(q).map(|s| s.nearest) else {
        // Nothing of it is in the picture near enough for its error to count.
        return (0.0, None);
    };
    match rest_of(q).and_then(near).or_else(|| near(q)) {
        Some(near) => (chord * lens.px_per_mm_at(nearest), Some(near)),
        None => (err_px, None),
    }
}

/// [`REST`], where it is coarser than the chosen level `q`.
fn rest_of(q: DisplayQuality) -> Option<DisplayQuality> {
    (REST.chord_fraction() > q.chord_fraction()).then_some(REST)
}

/// Where a plan made for a part is finer, and the level it has elsewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Part {
    focus: GridBox,
    rest: DisplayQuality,
}

impl Part {
    /// Whether all that `near` shows is as fine as it asks: its part lies in the box, told for a rest
    /// no finer than this one's.
    fn shows(&self, near: Option<Near>) -> bool {
        near.is_some_and(|n| self.rest.chord_fraction() <= n.rest.chord_fraction() && self.focus.holds(&n.part))
    }
}

/// How finely a body is drawn: the steps past the chosen level, and the part they hold in (`None`:
/// everywhere).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Step {
    k: u8,
    near: Option<Part>,
}

impl Step {
    /// The refinement of `b` at this step, in the frame of [`source_id`].
    fn refine(self, b: &ModelBody, q: DisplayQuality) -> Refined {
        match self.near {
            None => b.refined_source(q, self.k),
            Some(near) => b.refined_source_near(q, self.k, near.rest, &near.focus.bounds()),
        }
    }

    /// Whether it draws something `near` shows coarser than the chosen level `q` would: it was made
    /// for another part, with the rest at a coarser level.
    fn too_coarse(self, near: Option<Near>, q: DisplayQuality) -> bool {
        self.near.is_some_and(|p| p.rest != q && !p.shows(near))
    }
}

/// One shown body as the refinement sees it this frame.
pub(crate) struct Candidate<'a> {
    pub body: &'a ModelBody,
    /// The chosen level's screen-space error ([`error_px`]).
    pub err_px: f64,
    /// What the view shows of it ([`seen`]): the error there, and the part to refine when it is a
    /// small part of the body. `(err_px, None)` for a body wholly in the picture.
    pub seen: (f64, Option<Near>),
    /// Its id ([`body_id`]).
    pub id: usize,
    /// Triangles at the chosen level (an estimate of the step-0 count); `None`: its mesh's,
    /// counted only if it may be refined.
    pub triangles: Option<usize>,
}

impl Candidate<'_> {
    /// The error it is refined for and the part refined (`None`: all of it), when it is drawn `k`
    /// steps past the chosen level now: what the view shows of it, for a body that would have more
    /// than [`WHOLE_TRIANGLES`] refined whole, from the `base` it has at the chosen level. Without
    /// `parts` ([`PARTS`]) all of it always.
    fn asked(&self, parts: bool, k: u8, base: impl Fn(&Self) -> usize) -> (f64, Option<Near>) {
        let whole = (self.err_px, None);
        // Told apart before its triangles are counted, which may have to mesh it.
        if !parts || self.seen.1.is_none() && self.seen.0 >= self.err_px {
            return whole;
        }
        let k = refinement_for(self.err_px, k, MAX_REFINE);
        if k > 0 && base(self) << k > WHOLE_TRIANGLES { self.seen } else { whole }
    }
}

/// How a body is drawn `k` steps past the chosen level where the view shows `near` of it (`None`: it
/// is refined whole), when it is drawn at `current` now. A plan made for a part stays while its box
/// holds what is seen, and one made for the whole body while the step does: both are at hand, and as
/// fine as needed.
fn step_for(k: u8, near: Option<Near>, current: Option<Step>) -> Step {
    let holds = |s: &Step| s.near.is_none_or(|p| p.shows(near));
    current.filter(|s| s.k == k && holds(s)).unwrap_or(Step { k, near: near.map(|n| Part { focus: n.focus, rest: n.rest }) })
}

/// About how many triangles a body has at a step not made yet, from its `base` at the chosen level:
/// each step doubles them, over the part `near` refined.
fn estimate(step: Step, near: Option<Near>, base: usize) -> usize {
    match (step.near, near) {
        (Some(_), Some(n)) => base + ((base << step.k) as f64 * n.share) as usize,
        _ => base << step.k,
    }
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
    key: (usize, DisplayQuality, Step),
    holder: Holder,
    rx: std::sync::mpsc::Receiver<Refined>,
}

/// What the refinement holds now (`ui.inspect` → `display_lod`).
#[derive(Clone, Debug, Default, serde::Serialize)]
pub(crate) struct Stats {
    /// Bodies drawn finer than the chosen level.
    pub refined_bodies: usize,
    /// Those of them drawn finer only round the part seen.
    pub refined_in_part: usize,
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
    /// The step each body is drawn at, by [`body_id`] (absent: the chosen level).
    shown: HashMap<usize, Step>,
    /// The display quality the steps in `shown` are steps of.
    shown_quality: Option<DisplayQuality>,
    /// The refinements made, by [`source_id`]: in the frame of a placed copy's definition.
    cache: HashMap<(usize, DisplayQuality, Step), Entry>,
    /// A placed copy's refinement moved into its place, by [`body_id`]: made the first time the
    /// scene asks for it ([`Lod::refined`]), kept while the copy is drawn at that step.
    moved: std::cell::RefCell<HashMap<(usize, DisplayQuality, Step), (Holder, Arc<TessPlan>, Arc<Mesh>)>>,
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
        let step = *self.shown.get(&id)?;
        let source = self.cache.get(&(source_id(b).0, q, step))?.refined.as_ref()?;
        if b.placed_definition().is_none() {
            return Some(source.clone());
        }
        let mut moved = self.moved.borrow_mut();
        let (_, plan, mesh) = moved.entry((id, q, step)).or_insert_with(|| {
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

    /// The [`body_id`]s of the bodies drawn with a rest coarser than the chosen level `q`.
    pub fn coarser_rests(&self, q: DisplayQuality) -> std::collections::HashSet<usize> {
        self.shown.iter().filter(|(_, s)| s.near.is_some_and(|p| p.rest != q)).map(|(id, _)| *id).collect()
    }

    /// Draws at the chosen level `q` again each body of which the view shows something its step has
    /// coarser than that; `views` are bodies and what the view shows of them now. Plans nothing, so it
    /// is for every frame of a moving camera. Returns whether any changed.
    pub fn leave_coarser_rests(&mut self, q: DisplayQuality, views: &[(usize, Option<Near>)]) -> bool {
        let before = self.shown.len();
        for (id, near) in views {
            if self.shown.get(id).is_some_and(|s| s.too_coarse(*near, q)) {
                self.shown.remove(id);
            }
        }
        let changed = self.shown.len() != before;
        if changed {
            self.generation += 1;
            self.refresh_stats(q);
        }
        changed
    }

    /// The step `b` is drawn at.
    #[cfg(test)]
    pub fn step(&self, b: &ModelBody) -> u8 {
        self.shown.get(&body_id(b).0).map_or(0, |s| s.k)
    }

    /// The box `b` is drawn finer in, when that is not all of it.
    #[cfg(test)]
    pub fn focus(&self, b: &ModelBody) -> Option<GridBox> {
        self.shown.get(&body_id(b).0).and_then(|s| s.near).map(|p| p.focus)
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
        let base = |c: &Candidate<'_>| c.triangles.unwrap_or_else(|| c.body.mesh_in_place().0.triangles.len());
        let asked: Vec<(f64, Option<Near>)> = candidates.iter().map(|c| c.asked(PARTS, self.shown.get(&c.id).map_or(0, |s| s.k), base)).collect();
        // The bodies that need it most first, within the triangle budget.
        let mut order: Vec<usize> = (0..candidates.len()).collect();
        order.sort_by(|&a, &b| asked[b].0.total_cmp(&asked[a].0));
        let mut remaining = TRIANGLE_BUDGET;
        let mut wanted: Vec<(usize, Option<Step>)> = Vec::new();
        let mut requests: Vec<(usize, Step)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let sources: Vec<usize> = candidates.iter().map(|c| source_id(c.body).0).collect();
        for i in order {
            let c = &candidates[i];
            let id = c.id;
            let source = sources[i];
            if !seen.insert(id) {
                continue;
            }
            let current = self.shown.get(&id).copied();
            let (err_px, near) = asked[i];
            let k = refinement_for(err_px, current.map_or(0, |s| s.k), MAX_REFINE);
            let count = |s: Step| {
                self.cache
                    .get(&(source, q, s))
                    .and_then(|e| e.refined.as_ref())
                    .map_or_else(|| estimate(s, near, base(c)), |(_, m)| m.triangles.len())
            };
            // Until a step is planned, the body goes on being drawn at the one it has: the larger of
            // the two is what it takes meanwhile.
            let drawn = |s: Step| {
                let ready = self.cache.get(&(source, q, s)).is_some_and(|e| e.refined.is_some());
                let until = current.filter(|_| !ready).map_or(0, count);
                count(s).max(until)
            };
            // The finest step up to `k` that fits what is left of the budget.
            let step = (1..=k).rev().map(|k| step_for(k, near, current)).find(|&s| drawn(s) <= remaining);
            if let Some(s) = step {
                remaining -= drawn(s);
            }
            wanted.push((i, step));
        }
        for (i, step) in wanted {
            let id = candidates[i].id;
            if step == self.shown.get(&id).copied() {
                continue;
            }
            let Some(step) = step else {
                self.shown.remove(&id);
                changed = true;
                continue;
            };
            match self.cache.get(&(sources[i], q, step)) {
                Some(e) if e.refined.is_some() => {
                    self.shown.insert(id, step);
                    changed = true;
                }
                // The planner refused this step, or has yet to make it: keep what is drawn, unless
                // what is seen now was left coarser there than the chosen level.
                made => {
                    if self.shown.get(&id).is_some_and(|s| s.too_coarse(asked[i].1, q)) {
                        self.shown.remove(&id);
                        changed = true;
                    }
                    if made.is_none() {
                        requests.push((i, step));
                    }
                }
            }
        }
        self.start(q, &candidates, requests);
        // Keep the steps drawn now from being evicted.
        let shown_sources: HashMap<usize, usize> = candidates.iter().zip(&sources).map(|(c, s)| (c.id, *s)).collect();
        for (id, step) in &self.shown {
            if let Some(e) = shown_sources.get(id).and_then(|s| self.cache.get_mut(&(*s, q, *step))) {
                e.used = self.clock;
            }
        }
        self.shown.retain(|id, _| live.contains(id));
        let shown = &self.shown;
        self.moved.get_mut().retain(|(id, mq, step), _| *mq == q && shown.get(id) == Some(step));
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

    fn insert(&mut self, key: (usize, DisplayQuality, Step), holder: Holder, refined: Refined) {
        let bytes = ENTRY_BYTES + refined.as_ref().map_or(0, |(plan, mesh)| mesh_bytes(mesh) + plan.vertex_count() * 48 + mesh.triangles.len() * 12);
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

    /// Plan the requested steps, given the most needed first: off the UI thread, a few at a time (the
    /// web has no threads: one per frame, right away).
    fn start(&mut self, q: DisplayQuality, candidates: &[Candidate<'_>], requests: Vec<(usize, Step)>) {
        #[cfg(not(target_arch = "wasm32"))]
        for (i, step) in requests {
            if self.jobs.len() >= MAX_JOBS {
                break;
            }
            let body = candidates[i].body.clone();
            let (id, holder) = source_id(&body);
            let key = (id, q, step);
            if self.jobs.iter().any(|j| j.key.0 == id) {
                continue;
            }
            let (tx, rx) = std::sync::mpsc::channel();
            let spawned = solidcraft_engine::kernel::kernel_thread("display-refine").spawn(move || {
                let t0 = std::time::Instant::now();
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| step.refine(&body, q))).ok().flatten();
                log::debug!(
                    "refined {} {} steps{} in {:.1} ms",
                    body.name,
                    step.k,
                    if step.near.is_some() { " where it is seen" } else { "" },
                    t0.elapsed().as_secs_f64() * 1e3
                );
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
        // Also after the last one: the next frame swaps it in, though nothing in the view moved.
        #[cfg(target_arch = "wasm32")]
        {
            self.more = !requests.is_empty();
        }
        #[cfg(target_arch = "wasm32")]
        if let Some((i, step)) = requests.into_iter().next() {
            let body = candidates[i].body;
            let (id, holder) = source_id(body);
            let r = step.refine(body, q);
            self.insert((id, q, step), holder, r);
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
        let mut by_age: Vec<((usize, DisplayQuality, Step), u64, usize)> = self.cache.iter().map(|(k, e)| (*k, e.used, e.bytes)).collect();
        by_age.sort_by_key(|(_, used, _)| *used);
        for (key, used, bytes) in by_age {
            if total <= CACHE_BYTES || used == self.clock {
                break;
            }
            self.cache.remove(&key);
            total -= bytes;
        }
    }

    fn refresh_stats(&mut self, q: DisplayQuality) {
        let drawn: Vec<&Entry> = self.shown.iter().filter_map(|(id, step)| self.cache.get(&(*id, q, *step))).collect();
        self.stats.refined_bodies = drawn.len();
        self.stats.refined_in_part = self.shown.values().filter(|s| s.near.is_some()).count();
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
        let step = Step { k, near: None };
        let r = step.refine(b, q);
        let ok = r.is_some();
        self.insert((source, q, step), holder, r);
        if ok {
            self.shown.insert(body_id(b).0, step);
            self.generation += 1;
        }
        ok
    }

    /// Draw `b` as if a plan finer in the box round `part` alone, with a Normal rest, had been made.
    #[cfg(test)]
    pub fn force_part(&mut self, b: &ModelBody, part: &Aabb3) {
        let near = GridBox::around(part).map(|focus| Part { focus, rest: DisplayQuality::Normal });
        self.shown.insert(body_id(b).0, Step { k: 1, near });
        self.generation += 1;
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

    /// Finer round `seen`, and the rest of the body at Normal.
    fn at_normal(seen: &Aabb3) -> Option<Part> {
        GridBox::around(seen).map(|focus| Part { focus, rest: DisplayQuality::Normal })
    }

    /// #7961: a refused step holds no mesh, and still counts: of more boxes asked for than the cache
    /// has room for, the oldest go, and the one asked for last stays.
    #[test]
    fn refused_steps_are_dropped_with_age_too() {
        let (id, holder) = source_id(&cylinder());
        let mut lod = Lod::default();
        let room = CACHE_BYTES / ENTRY_BYTES;
        let mut last = None;
        for i in 0..room + 100 {
            let x = 100.0 * i as f64;
            let near = at_normal(&Aabb3 { min: Vec3::new(x, 0.0, 0.0), max: Vec3::new(x + 10.0, 10.0, 10.0) });
            let key = (id, DisplayQuality::Normal, Step { k: 1, near });
            lod.clock += 1;
            lod.insert(key, holder.clone(), None);
            last = Some(key);
        }
        assert_eq!(lod.cache.len(), room + 100, "every box its own step");
        lod.clock += 1;
        lod.evict(&std::collections::HashSet::from([id]));
        assert_eq!(lod.cache.len(), room);
        assert!(last.is_some_and(|key| lod.cache.contains_key(&key)));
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
        let cand = |err: f64| vec![Candidate { body: &b, id: body_id(&b).0, err_px: err, seen: (err, None), triangles: Some(base) }];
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
            lod.update(fine, vec![Candidate { body: &b, id: body_id(&b).0, err_px: fine_err, seen: (fine_err, None), triangles: Some(base) }], &live);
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
            vec![Candidate { body: b, id: body_id(b).0, err_px: 6.0, seen: (6.0, None), triangles: None }]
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
            Candidate { body: &a, id: body_id(&a).0, err_px: 2.0, seen: (2.0, None), triangles: Some(TRIANGLE_BUDGET / 3) },
            Candidate { body: &b, id: body_id(&b).0, err_px: 12.0, seen: (12.0, None), triangles: Some(TRIANGLE_BUDGET / 3) },
        ];
        // Distinct bodies (two ModelBody::new calls), so distinct ids.
        assert_ne!(body_id(&a).0, body_id(&b).0);
        lod.update(q, cands, &live);
        assert_eq!(lod.stats.planning, 1, "one refinement fits the budget");
        #[cfg(not(target_arch = "wasm32"))]
        assert_eq!(lod.jobs[0].key.0, body_id(&b).0, "the larger error first");
    }

    /// #37864 review: a body being planned at another step goes on being drawn at the one it has, so
    /// that one counts against the budget until the new one is ready. Here the first body is drawn at
    /// three steps (all of the budget, 8 times an eighth) and wants two (half of it): the second,
    /// which wants one (a quarter), waits. Not drawn refined before, the first wants one too, and both
    /// are planned.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn what_is_still_drawn_counts_until_its_new_step_is_ready() {
        let (a, b) = (cylinder(), cylinder());
        let q = DisplayQuality::Normal;
        let live: std::collections::HashSet<usize> = [body_id(&a).0, body_id(&b).0].into();
        let planned = |drawn: Option<Step>| {
            let mut lod = Lod { shown_quality: Some(q), ..Lod::default() };
            lod.shown.extend(drawn.map(|s| (body_id(&a).0, s)));
            let (first, second) = (1.3, 1.2);
            assert_eq!(
                (refinement_for(first, drawn.map_or(0, |s| s.k), MAX_REFINE), refinement_for(second, 0, MAX_REFINE)),
                (if drawn.is_some() { 2 } else { 1 }, 1)
            );
            let of = |body, err_px| Candidate { body, id: body_id(body).0, err_px, seen: (err_px, None), triangles: Some(TRIANGLE_BUDGET / 8) };
            lod.update(q, vec![of(&a, first), of(&b, second)], &live);
            lod.jobs.iter().map(|j| j.key.0).collect::<Vec<_>>()
        };
        assert_eq!(planned(None), [source_id(&a).0, source_id(&b).0]);
        assert_eq!(planned(Some(Step { k: 3, near: None })), [source_id(&a).0]);
    }

    /// A rod 800 mm long along z.
    fn rod() -> ModelBody {
        let body = solidcraft_engine::kernel::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 800.0).unwrap();
        ModelBody::new("Rod".into(), body, 1)
    }

    const ROD: Aabb3 = Aabb3 { min: Vec3::new(-10.0, -10.0, 0.0), max: Vec3::new(10.0, 10.0, 800.0) };

    /// A camera `distance` mm from the point of the rod's front at height `z`, looking along y.
    fn at_the_rod(z: f64, distance: f64, fov: f64) -> Camera {
        Camera { target: Vec3::new(0.0, -10.0, z), distance, yaw: 0.0, pitch: 0.0, fov, ..Camera::default() }
    }

    /// What [`seen`] says of `b` in the box `bounds`, in a viewport 1500 x 1000 pixels.
    fn look(b: &ModelBody, bounds: &Aabb3, cam: &Camera) -> (f64, Option<Near>) {
        let q = DisplayQuality::Normal;
        let lens = Lens::new(cam, 1000.0);
        seen(b, bounds, q, error_px(q, b.body.size(), bounds, Some(5000.0), &lens), &lens, &Lens::volume(cam, 1.5))
    }

    /// Zoomed in on a long rod, the part to refine is what the picture shows of it, with its error
    /// taken where the rod comes nearest the eye. Seen whole, or over most of its length, the rod is
    /// refined whole as before, and one out of the picture not at all. Values worked out by hand.
    #[test]
    fn a_long_body_is_asked_for_where_it_is_seen() {
        let (b, q) = (rod(), DisplayQuality::Normal);
        let chord = q.chord(b.body.size());
        // Orthographic: half the picture's height is 0.4 of the distance, 40 mm.
        let cam = at_the_rod(300.0, 100.0, 0.0);
        let (err, near) = look(&b, &ROD, &cam);
        let near = near.unwrap();
        assert!((near.part.min.z - 260.0).abs() < 1e-6 && (near.part.max.z - 340.0).abs() < 1e-6, "{near:?}");
        assert!((near.part.min.x + 10.0).abs() < 1e-6 && (near.part.max.y - 10.0).abs() < 1e-6, "all of its thickness: {near:?}");
        assert!((err - chord * 1000.0 / 80.0).abs() < 1e-9, "{err}");
        assert!(near.focus.holds(&near.part) && near.share < 0.35, "{near:?}");
        // Perspective, half the height 0.3 of the depth: the front is 100 mm from the eye.
        let cam = at_the_rod(300.0, 100.0, 2.0 * 0.3_f64.det_atan());
        let (err, near) = look(&b, &ROD, &cam);
        let near = near.unwrap();
        // The back of the rod, 120 mm from the eye, shows 36 mm either way.
        assert!((near.part.min.z - 264.0).abs() < 1e-6 && (near.part.max.z - 336.0).abs() < 1e-6, "{near:?}");
        assert!((err - chord * 1000.0 / 60.0).abs() < 1e-9, "{err}");
        // From far enough to see most of it: refined whole, with the error it had.
        let cam = at_the_rod(400.0, 900.0, 0.0);
        let lens = Lens::new(&cam, 1000.0);
        let (err, near) = look(&b, &ROD, &cam);
        assert!(near.is_none() && err == error_px(q, b.body.size(), &ROD, Some(5000.0), &lens) && err > 1.0, "{err} {near:?}");
        // Looking past its end.
        assert!(matches!(look(&b, &ROD, &at_the_rod(-300.0, 100.0, 0.0)), (0.0, None)));
        // A short body fills the picture: as before.
        let small = Aabb3 { min: Vec3::new(-10.0, -10.0, 290.0), max: Vec3::new(10.0, 10.0, 310.0) };
        assert!(look(&b, &small, &at_the_rod(300.0, 100.0, 0.0)).1.is_none());
        // So far off that the chosen level is under a third of a pixel out: nothing to refine.
        let cam = at_the_rod(300.0, 100.0 * chord * 1000.0 / 80.0 / 0.3, 0.0);
        assert!(look(&b, &ROD, &cam).1.is_none() && look(&b, &ROD, &cam).0 < FAR_PX);
    }

    /// A placed copy is looked at in its definition's own place, where its refinements are made and
    /// its box is tight: of a rod patterned round an axis, each copy at its own slant, the part asked
    /// for is a short length of the rod round the point looked at, brought back by the placement.
    #[test]
    fn a_placed_copy_is_asked_for_in_its_definitions_frame() {
        use serde_json::json;
        let mut s = solidcraft_engine_app::session();
        let rod = json!({"diameter": 20, "height": 800, "base": [0, 0, 0], "axis": [0, 0, 1], "body_name": "Rod", "name": "Rod"});
        s.execute("solid.cylinder", &rod).unwrap();
        s.execute("solid.pattern.circular", &json!({"bodies": ["Rod"], "axis": {"origin": [0, 0, -100], "dir": [1, 0, 0]}, "count": 6})).unwrap();
        let st = s.world_state().unwrap();
        let copies: Vec<&ModelBody> = st.bodies.iter().filter(|b| b.placed_definition().is_some()).collect();
        assert!(copies.len() >= 5, "{} placed copies", copies.len());
        for b in copies {
            let (_, place) = b.placed_mesh_transform().unwrap();
            // Along x, square to every copy, at the point of the rod's axis 250 mm up: the picture
            // is 72 x 48 mm, so it shows at most 43.3 mm of the rod to either side.
            let target = solidcraft_engine::doc::apply_point(&place, Vec3::new(0.0, 0.0, 250.0));
            let cam = Camera { target, distance: 60.0, yaw: std::f64::consts::FRAC_PI_2, pitch: 0.0, fov: 0.0, ..Camera::default() };
            let near = look(b, &b.outline_bounds(), &cam).1.expect("a small part of it");
            let (lo, hi) = (near.part.min, near.part.max);
            assert!(lo.z > 206.0 && lo.z < 227.0 && hi.z > 273.0 && hi.z < 294.0, "{near:?}");
            // Its triangles are not made yet: the box holds the control points of its round edges, up to
            // the corners of the square round each.
            let thick = |r: f64| (10.0 - 1e-6..10.0 * std::f64::consts::SQRT_2 + 1e-6).contains(&r);
            assert!(thick(-lo.x) && thick(hi.y), "all of its thickness: {near:?}");
            assert!(near.focus.holds(&near.part) && near.share < 0.4, "{near:?}");
        }
    }

    /// The top of a dome reaches past the edges round it. A view of that top alone, on a placed copy
    /// whose triangles are made, still asks for what it shows: the copy's own box was that of its
    /// edges, so nothing of it seemed to be in the picture. From the side the picture runs across the
    /// whole dome, which is refined whole; from above it shows a small part of it.
    #[test]
    fn the_middle_of_a_placed_dome_is_asked_for() {
        use serde_json::json;
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.sphere", &json!({"radius": 400, "center": [0, 0, 0], "body_name": "Dome", "name": "Dome"})).unwrap();
        s.execute(
            "solid.box",
            &json!({"length": 1000, "width": 1000, "height": 700, "corner": [-500, -500, -500], "operation": "cut", "targets": ["Dome"]}),
        )
        .unwrap();
        s.execute("solid.pattern.circular", &json!({"bodies": ["Dome"], "axis": {"origin": [0, 0, -100], "dir": [1, 0, 0]}, "count": 5})).unwrap();
        let st = s.world_state().unwrap();
        let mut copies = 0;
        for b in st.bodies.iter().filter(|b| b.placed_definition().is_some()) {
            copies += 1;
            let (_, place) = b.placed_mesh_transform().unwrap();
            let _ = b.mesh_in_place();
            // The dome is what is left of the ball above z = 200: its edge lies there, its top at 400.
            let top = b.reference_bounds();
            assert!((top.max.z - 400.0).abs() < 1.0 && (top.min.z - 200.0).abs() < 1.0, "{top:?}");
            let target = solidcraft_engine::doc::apply_point(&place, Vec3::new(0.0, 0.0, 398.0));
            // Along x, square to every copy: 36 x 24 mm of the picture, round the top.
            let cam = Camera { target, distance: 30.0, yaw: std::f64::consts::FRAC_PI_2, pitch: 0.0, fov: 0.0, ..Camera::default() };
            let (err, near) = look(b, &b.mesh_bounds(), &cam);
            assert!(err > FAR_PX && near.is_none(), "{err} {near:?}");
            // Down onto the top, along the copy's own axis.
            let up = solidcraft_engine::doc::apply_vector(&place, Vec3::Z);
            let yaw = if up.y > 0.0 { std::f64::consts::PI } else { 0.0 };
            let cam = Camera { yaw, pitch: up.z.det_atan2(up.y.abs()), ..cam };
            assert!((cam.back() - up).len() < 1e-9, "{:?} for {up:?}", cam.back());
            let (err, near) = look(b, &b.mesh_bounds(), &cam);
            let near = near.expect("a small part of the dome");
            let size = near.part.size();
            assert!(err > FAR_PX && near.part.max.z > 398.0 && size.x.max(size.y) < 44.0 && near.share < 0.3, "{err} {near:?}");
        }
        assert!(copies >= 4, "{copies} placed copies");
    }

    /// Triangles of a body at the chosen level that is too heavy to refine whole.
    const HEAVY: usize = 20_000;

    /// The rod seen over 40 mm of its length from the height `z`.
    fn part(b: &ModelBody, z: f64, err_px: f64, triangles: usize) -> Vec<Candidate<'_>> {
        let part = Aabb3 { min: Vec3::new(-10.0, -10.0, z), max: Vec3::new(10.0, 10.0, z + 40.0) };
        let focus = GridBox::around(&part).unwrap();
        let near = Near { part, focus, share: surface_share(&focus.bounds(), &ROD), rest: DisplayQuality::Normal };
        vec![Candidate { body: b, id: body_id(b).0, err_px, seen: (err_px, Some(near)), triangles: Some(triangles) }]
    }

    /// Runs `lod` on the same view until `done`.
    fn settle<'a>(lod: &mut Lod, b: &'a ModelBody, view: impl Fn() -> Vec<Candidate<'a>>, done: impl Fn(&Lod) -> bool) {
        let live: std::collections::HashSet<usize> = [body_id(b).0].into();
        for _ in 0..4000 {
            lod.update(DisplayQuality::Normal, view(), &live);
            if done(lod) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("step {} in {:?}", lod.step(b), lod.focus(b));
    }

    /// A small pan keeps the plan made for a part and plans nothing. A larger one plans the next
    /// part and draws the first until that is ready, and panning back draws the first again at
    /// once. Seen whole at the same step, the rod gets a plan of all of it, and zooming in from
    /// there at the same step keeps that one: it is as fine everywhere.
    #[test]
    fn a_plan_of_a_part_stays_while_its_box_holds_what_is_seen() {
        let (b, q) = (rod(), DisplayQuality::Normal);
        let live: std::collections::HashSet<usize> = [body_id(&b).0].into();
        let mut lod = Lod::default();
        settle(&mut lod, &b, || part(&b, 200.0, 3.0, HEAVY), |l| l.step(&b) == 2);
        let first = lod.focus(&b).expect("refined in part");
        assert!(lod.stats.refined_in_part == 1 && lod.stats.cached == 1);
        assert!(!lod.update(q, part(&b, 212.0, 3.0, HEAVY), &live), "a small pan changes nothing");
        assert_eq!((lod.focus(&b), lod.stats.planning, lod.stats.cached), (Some(first), 0, 1), "and plans nothing");
        // Farther: the first stays drawn while the next is planned.
        assert!(!lod.update(q, part(&b, 500.0, 3.0, HEAVY), &live));
        assert_eq!((lod.step(&b), lod.focus(&b), lod.stats.planning), (2, Some(first), 1));
        settle(&mut lod, &b, || part(&b, 500.0, 3.0, HEAVY), |l| l.focus(&b) != Some(first));
        assert_eq!((lod.step(&b), lod.stats.cached), (2, 2));
        assert!(lod.update(q, part(&b, 200.0, 3.0, HEAVY), &live), "back: from the plans kept");
        assert_eq!((lod.focus(&b), lod.stats.planning), (Some(first), 0));
        let whole = || vec![Candidate { body: &b, id: body_id(&b).0, err_px: 3.0, seen: (3.0, None), triangles: Some(HEAVY) }];
        settle(&mut lod, &b, whole, |l| l.focus(&b).is_none());
        assert_eq!((lod.step(&b), lod.stats.refined_in_part), (2, 0));
        assert!(!lod.update(q, part(&b, 200.0, 3.0, HEAVY), &live) && lod.focus(&b).is_none(), "the whole one is fine enough");
        // Closer: a finer step, of the part again.
        settle(&mut lod, &b, || part(&b, 200.0, 6.0, HEAVY), |l| l.step(&b) == 3);
        assert!(lod.focus(&b).is_some());
    }

    /// Fine and Ultra plan what is out of the picture at Normal, and the levels under them as chosen.
    /// In perspective the part then reaches as far off as Normal's facets could be told: looked at
    /// along its length, the rod at Ultra shows more of itself that way than may be refined on its
    /// own, so its rest stays at Ultra.
    #[test]
    fn what_is_out_of_the_picture_is_planned_no_finer_than_normal() {
        let b = rod();
        let look = |q: DisplayQuality, cam: &Camera| {
            let lens = Lens::new(cam, 1000.0);
            seen(&b, &ROD, q, error_px(q, b.body.size(), &ROD, Some(5000.0), &lens), &lens, &Lens::volume(cam, 1.5))
        };
        let across = at_the_rod(300.0, 30.0, 0.6);
        for (q, rest) in [
            (DisplayQuality::Coarse, DisplayQuality::Coarse),
            (DisplayQuality::Normal, DisplayQuality::Normal),
            (DisplayQuality::Fine, DisplayQuality::Normal),
            (DisplayQuality::Ultra, DisplayQuality::Normal),
        ] {
            let (err, near) = look(q, &across);
            let near = near.unwrap();
            assert_eq!(near.rest, rest, "{q:?}");
            assert!(near.focus.holds(&near.part) && near.share <= MOST_SEEN, "{near:?}");
            // Its error is the chosen level's own, at the rod's front, 30 mm from the eye.
            let lens = Lens::new(&across, 1000.0);
            assert!((err - q.chord(b.body.size()) * lens.scale / 30.0).abs() < 1e-9, "{q:?}: {err}");
        }
        // Along the rod from just past its end: how far off a facet of each level still counts. The
        // view is wide enough that Ultra's facets count over about 200 mm: with its margin that part
        // is under half of the rod, as one refined on its own has to be.
        let along = Camera {
            target: Vec3::new(0.0, 0.0, 800.0),
            distance: 20.0,
            yaw: 0.0,
            pitch: std::f64::consts::FRAC_PI_2,
            fov: 1.04,
            ..Camera::default()
        };
        let reach = |q: DisplayQuality| Lens::new(&along, 1000.0).scale * q.chord(b.body.size()) / FAR_PX;
        assert!(reach(DisplayQuality::Ultra) < 250.0 && reach(DisplayQuality::Normal) > 1000.0);
        let near = look(DisplayQuality::Ultra, &along).1.unwrap();
        assert_eq!(near.rest, DisplayQuality::Ultra, "{near:?}");
    }

    /// A plan whose rest is coarser than the chosen level is drawn only while its box holds all that
    /// is seen. Off it, the chosen level is drawn until the next plan is ready, and the first one
    /// again, at once, when the view comes back.
    #[test]
    fn a_coarser_rest_is_never_drawn_in_the_picture() {
        let (b, q) = (rod(), DisplayQuality::Fine);
        let live: std::collections::HashSet<usize> = [body_id(&b).0].into();
        let mut lod = Lod::default();
        for _ in 0..4000 {
            lod.update(q, part(&b, 200.0, 3.0, HEAVY), &live);
            if lod.step(&b) == 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let first = lod.focus(&b).expect("refined in part");
        assert!(!lod.update(q, part(&b, 212.0, 3.0, HEAVY), &live) && lod.focus(&b) == Some(first), "a small pan changes nothing");
        assert!(lod.update(q, part(&b, 500.0, 3.0, HEAVY), &live), "off the box");
        assert_eq!((lod.step(&b), lod.stats.planning), (0, 1), "the chosen level until the next part is planned");
        assert!(lod.refined(&b, q).is_none());
        assert!(lod.update(q, part(&b, 200.0, 3.0, HEAVY), &live), "back");
        assert_eq!((lod.step(&b), lod.focus(&b)), (2, Some(first)));
        // Zoomed out to all of it, at the same step.
        let whole = vec![Candidate { body: &b, id: body_id(&b).0, err_px: 3.0, seen: (3.0, None), triangles: Some(HEAVY) }];
        assert!(lod.update(q, whole, &live) && lod.step(&b) == 0);
    }

    /// The same while the camera moves, when nothing is planned: a pan off the box draws the chosen
    /// level in that very frame, not once the camera has stopped. A pan inside the box, or one that
    /// takes the body out of the picture, leaves its step.
    #[test]
    fn a_pan_off_a_coarser_rest_draws_the_chosen_level_before_the_camera_stops() {
        let q = DisplayQuality::Fine;
        let mut app = crate::SolveApp::new(solidcraft_engine_app::session(), crate::Services::default());
        app.preferences.display_quality = "fine".into();
        let rod = serde_json::json!({"radius": 10, "height": 800, "operation": "new"});
        app.run("solid.cylinder", rod).unwrap();
        let st = crate::open_meshing::shown_world(&app);
        let b = &st.bodies[0];
        let live: std::collections::HashSet<usize> = [body_id(b).0].into();
        let mut lod = Lod::default();
        for _ in 0..4000 {
            lod.update(q, part(b, 200.0, 3.0, HEAVY), &live);
            if lod.step(b) == 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(lod.step(b), 2, "refined in part");
        *app.viewport.lod.lock().unwrap() = lod;
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1500.0, 1000.0));
        let mut look = |cam: Camera, paint: egui::Rect| {
            app.cam = cam;
            let proj = crate::viewport::projection(&app, rect);
            crate::viewport::leave_coarser_rests(&mut app, &proj, paint, q);
            app.viewport.lod.lock().unwrap().step(b)
        };
        assert_eq!(look(at_the_rod(220.0, 30.0, 0.6), rect), 2, "inside the box");
        let aside = Camera { target: Vec3::new(1000.0, -10.0, 220.0), ..at_the_rod(220.0, 30.0, 0.6) };
        assert_eq!(look(aside, rect), 2, "out of the picture");
        assert_eq!(look(at_the_rod(500.0, 30.0, 0.6), rect), 0, "off the box");
        // The view in the box again, painted far past its frame: the picture shows more than the box holds.
        let part = Aabb3 { min: Vec3::new(-10.0, -10.0, 200.0), max: Vec3::new(10.0, 10.0, 240.0) };
        app.viewport.lod.lock().unwrap().force_part(b, &part);
        let mut look = |paint: egui::Rect| {
            app.cam = at_the_rod(220.0, 30.0, 0.6);
            let proj = crate::viewport::projection(&app, rect);
            crate::viewport::leave_coarser_rests(&mut app, &proj, paint, q);
            app.viewport.lod.lock().unwrap().step(b)
        };
        assert_eq!(look(rect), 1, "inside the box");
        let past = egui::Rect::from_min_max(egui::pos2(0.0, -20_000.0), egui::pos2(1500.0, 1000.0));
        assert_eq!(look(past), 0, "off the box beside the frame");
    }

    /// A picture that runs past its frame shows as much more to a side as it runs past it: 300 points
    /// past the left of a frame of 1500 x 1000, and 100 past its bottom.
    #[test]
    fn a_picture_painted_past_its_frame_shows_what_lies_there() {
        let cam = at_the_rod(200.0, 30.0, 0.6);
        let frame = egui::Rect::from_min_max(egui::pos2(300.0, 0.0), egui::pos2(1800.0, 1000.0));
        assert_eq!(Lens::volume_painted(&cam, frame, frame), Lens::volume(&cam, 1.5), "nothing past it");
        let paint = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1800.0, 1100.0));
        // 750 + 300 of 750 points to the sides, 500 + 100 of 500 up and down.
        let by_hand = Lens::volume(&cam, 1.5).widened([1.4, 1.2]);
        let part = |v: &ViewVolume| v.part_of(&ROD).expect("the rod is seen").bounds;
        let (got, want) = (part(&Lens::volume_painted(&cam, frame, paint)), part(&by_hand));
        assert!((got.min - want.min).len() < 1e-6 && (got.max - want.max).len() < 1e-6, "{got:?}, not {want:?}");
        assert!(got.max.z - got.min.z > 1.1 * (part(&Lens::volume(&cam, 1.5)).max.z - part(&Lens::volume(&cam, 1.5)).min.z), "{got:?}");
    }

    /// Without threads (the web app) a heavy body is asked for whole wherever the view shows it, so a
    /// pan over it plans nothing again; with them, for the part each view shows.
    #[test]
    fn without_threads_a_heavy_body_is_asked_for_whole() {
        let b = rod();
        let asked = |parts: bool, z: f64| part(&b, z, 3.0, HEAVY)[0].asked(parts, 0, |_| HEAVY);
        for z in [200.0, 500.0] {
            let (err_px, near) = asked(false, z);
            assert_eq!(err_px, part(&b, z, 3.0, HEAVY)[0].err_px, "{z}");
            assert!(near.is_none(), "{z}: the whole body");
            assert!(asked(true, z).1.is_some(), "{z}: the part seen");
        }
    }

    /// What a fresh [`Lod`] starts planning for `cands`: the steps, and whether of a part only.
    #[cfg(not(target_arch = "wasm32"))]
    fn planned(b: &ModelBody, cands: Vec<Candidate<'_>>) -> Option<(u8, bool)> {
        let mut lod = Lod::default();
        lod.update(DisplayQuality::Normal, cands, &[body_id(b).0].into());
        lod.jobs.first().map(|j| (j.key.2.k, j.key.2.near.is_some()))
    }

    /// The triangle budget counts a part's refinement for the part: a body of 2 million triangles
    /// seen over a tenth of itself gets the two steps it needs, which refined whole would be
    /// 8 million, past the budget.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_budget_counts_only_the_part_refined() {
        let b = rod();
        assert_eq!(planned(&b, part(&b, 200.0, 3.0, TRIANGLE_BUDGET / 3)), Some((2, true)));
        let whole = vec![Candidate { body: &b, id: body_id(&b).0, err_px: 3.0, seen: (3.0, None), triangles: Some(TRIANGLE_BUDGET / 3) }];
        assert_eq!(planned(&b, whole), Some((1, false)));
    }

    /// A light body is refined whole wherever the view stands, as before parts were refined: one plan
    /// serves every view of it. A heavy one, of which the picture shows nothing near enough to tell
    /// its facets, is not refined for the end of it that passes by the eye.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn only_a_heavy_body_is_refined_for_what_is_seen() {
        let b = rod();
        // Two steps: 50,000 triangles, and one more at the chosen level is past them.
        assert_eq!(planned(&b, part(&b, 200.0, 3.0, WHOLE_TRIANGLES / 4)), Some((2, false)));
        assert_eq!(planned(&b, part(&b, 200.0, 3.0, WHOLE_TRIANGLES / 4 + 1)), Some((2, true)));
        let passing = |triangles: usize| vec![Candidate { body: &b, id: body_id(&b).0, err_px: 3.0, seen: (0.0, None), triangles: Some(triangles) }];
        assert_eq!(planned(&b, passing(100)), Some((2, false)));
        assert_eq!(planned(&b, passing(HEAVY)), None);
    }

    /// A bar with sixteen round bosses, seen at one of them: the boss is drawn as finely as the
    /// whole bar refined would draw it, a boss far off as the chosen level does, for a fraction of
    /// the triangles, and the mesh is still closed.
    #[test]
    fn a_long_body_refined_in_part_is_fine_there_and_closed() {
        use serde_json::json;
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 800, "width": 30, "height": 10, "corner": [0, -15, -10], "body_name": "Bar"})).unwrap();
        for i in 0..16 {
            s.execute("solid.cylinder", &json!({"diameter": 12, "height": 15, "base": [25 + 50 * i, 0, 0], "operation": "join"})).unwrap();
        }
        let st = s.world_state().unwrap();
        assert_eq!(st.bodies.len(), 1);
        let (b, q) = (&st.bodies[0], DisplayQuality::Normal);
        let seen = Aabb3 { min: Vec3::new(210.0, -15.0, -10.0), max: Vec3::new(240.0, 15.0, 15.0) };
        let step = Step { k: MAX_REFINE, near: at_normal(&seen) };
        let (_, near) = step.refine(b, q).unwrap();
        let (_, whole) = Step { k: MAX_REFINE, near: None }.refine(b, q).unwrap();
        let (_, chosen) = b.refined_display(q, 0).unwrap();
        // The segments round each boss's top, 15 mm up.
        let round = |m: &Mesh, x: f64| {
            let top = |p: Vec3| (p.z - 15.0).abs() < 1e-9 && (p.x - x).abs() < 7.0;
            let points: std::collections::HashSet<[u64; 2]> =
                m.positions.iter().filter(|p| top(**p)).map(|p| [p.x.to_bits(), p.y.to_bits()]).collect();
            points.len()
        };
        assert_eq!(round(&near, 225.0), round(&whole, 225.0), "the boss seen");
        assert!(2 * round(&whole, 225.0) > 3 * round(&chosen, 225.0), "{} against {}", round(&whole, 225.0), round(&chosen, 225.0));
        for x in [25.0, 425.0, 775.0] {
            assert_eq!(round(&near, x), round(&chosen, x), "a boss far off, at x = {x}");
        }
        let count = |m: &Mesh| m.triangles.len();
        assert!(count(&near) * 2 < count(&whole), "{} against {}", count(&near), count(&whole));
        // Closed: each side of a triangle is met once the other way.
        let mut sides = std::collections::HashMap::new();
        for t in &near.triangles {
            let p = t.map(|i| near.positions[i as usize]).map(|p| [p.x, p.y, p.z].map(|c| (c * 1e6).round() as i64));
            for (a, b) in [(p[0], p[1]), (p[1], p[2]), (p[2], p[0])] {
                *sides.entry((a.min(b), a.max(b))).or_insert(0) += if a < b { 1 } else { -1 };
            }
        }
        assert!(sides.values().all(|n| *n == 0), "{} open sides", sides.values().filter(|n| **n != 0).count());
    }
}
