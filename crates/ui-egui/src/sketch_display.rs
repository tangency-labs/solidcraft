//! Display-only sampling. CAD curves, profiles and constraints are never changed here.
use solidcraft_engine::geom::prelude::*;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use egui::Rect;

use cad_values::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_engine::doc::ModelState;
use solidcraft_engine::render::{
    PixelCurveView, SampledPath, SamplingBudget, SamplingQuality, sample_segment, sample_segment_unclipped, sample_segment_unclipped_within,
};
use solidcraft_engine::sketch::Sketch;

use crate::SolveApp;
use crate::viewport::Proj;

pub fn projection_key(proj: &Proj, ppp: f32) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for n in proj.vp.0.iter().flatten() {
        n.to_bits().hash(&mut h);
    }
    for n in [proj.rect.left(), proj.rect.top(), proj.rect.width(), proj.rect.height(), ppp] {
        n.to_bits().hash(&mut h);
    }
    h.finish()
}

fn plane_key(plane: &Plane) -> [u64; 9] {
    [plane.origin.x, plane.origin.y, plane.origin.z, plane.x.x, plane.x.y, plane.x.z, plane.y.x, plane.y.y, plane.y.z].map(f64::to_bits)
}

/// The box round a sampled curve on the screen. Everywhere for a curve with a point that does not
/// project (behind the eye), or one so far out that single precision no longer places it to a
/// small part of a point.
fn screen_box(path: &SampledPath, proj: &Proj) -> Rect {
    const FAR: f32 = 1e5;
    let mut around = Rect::NOTHING;
    for at in path.parts.iter().flatten().map(|p| proj.to_screen(*p)) {
        match at.filter(|at| at.x.abs() < FAR && at.y.abs() < FAR) {
            Some(at) => around.extend_with(at),
            None => return Rect::EVERYTHING,
        }
    }
    around
}

pub fn pixel_view(proj: &Proj, ppp: f32) -> PixelCurveView {
    PixelCurveView { vp: proj.vp, width_px: f64::from(proj.rect.width() * ppp), height_px: f64::from(proj.rect.height() * ppp) }
}

/// The pieces a curve is drawn and picked from. An infinite line (#1359) reaches across the whole
/// view: through the point of its line nearest the view's centre, far past the view each way
/// (the sampler clips it to the view). Only the display changes: the line keeps its two points.
fn display_segs(sketch: &Sketch, index: usize, plane: &Plane, proj: &Proj) -> Vec<cad_values::Seg2> {
    display_segs_of(pieces(sketch, index), sketch, index, plane, proj)
}

/// The exact pieces of curve `index`: [`Sketch::exact_segs`], else its polyline's segments.
pub fn pieces(sketch: &Sketch, index: usize) -> Vec<cad_values::Seg2> {
    sketch.exact_segs(index).unwrap_or_else(|| sketch.segs(index))
}

/// [`display_segs`] from the curve's exact pieces `segs` ([`pieces`]).
fn display_segs_of(segs: Vec<cad_values::Seg2>, sketch: &Sketch, index: usize, plane: &Plane, proj: &Proj) -> Vec<cad_values::Seg2> {
    use cad_values::Seg2;
    if !sketch.curves.get(index).is_some_and(|c| c.infinite) {
        return segs;
    }
    let target = proj.cam.target - plane.origin;
    let centre = Vec2::new(target.dot(plane.x), target.dot(plane.y));
    let reach = 4.0 * (proj.cam.distance.abs() + proj.cam.half_height().abs()) + 1.0;
    segs.into_iter()
        .map(|s| match s {
            Seg2::Line { a, b } => match (b - a).normalized() {
                Some(dir) => {
                    let mid = a + dir * (centre - a).dot(dir);
                    let reach = reach + mid.dist(centre);
                    Seg2::Line { a: mid - dir * reach, b: mid + dir * reach }
                }
                None => s,
            },
            other => other,
        })
        .collect()
}

/// The line type and dash phase for one displayed piece. A projected or fixed curve keeps its
/// own line type even when the viewport colours it by its status.
pub fn stroke_pattern(sketch: &Sketch, index: usize, plane: &Plane, piece: &[Vec3]) -> (u8, f64) {
    let mode = sketch.curves.get(index).map_or(0, |curve| if curve.centerline { 2 } else { u8::from(curve.construction) });
    (mode, dash_phase(sketch, index, plane, piece))
}

/// Where the dash pattern stands at the first point of `piece`, a drawn piece of curve `index`
/// ([`solidcraft_engine::render::dash_phase`]): a straight curve cut to the view keeps its dashes
/// in place on the line while the view pans.
pub fn dash_phase(sketch: &Sketch, index: usize, plane: &Plane, piece: &[Vec3]) -> f64 {
    dash_phase_of(&pieces(sketch, index), plane, piece)
}

/// [`dash_phase`] from the curve's exact pieces ([`pieces`]).
fn dash_phase_of(segs: &[cad_values::Seg2], plane: &Plane, piece: &[Vec3]) -> f64 {
    match segs {
        [segment] => solidcraft_engine::render::dash_phase(segment, plane, piece),
        _ => 0.0,
    }
}

/// [`stroke_pattern`] for curve `index` of `sketch`, the design's sketch `id` as drawn: its
/// exact pieces come from the display cache, made once per model state (T-5058: cutting a
/// projected 500-point rim into them on every frame the view moved took most of the frame).
/// A sketch the design does not hold as it is (one drawn at a typed value) is cut here.
pub fn stroke_pattern_drawn(app: &SolveApp, id: u64, sketch: &Sketch, index: usize, plane: &Plane, piece: &[Vec3]) -> (u8, f64) {
    let mode = sketch.curves.get(index).map_or(0, |curve| if curve.centerline { 2 } else { u8::from(curve.construction) });
    let state = crate::open_meshing::session_world(&app.session);
    let held = state.sketch(id).is_some_and(|ss| std::ptr::eq(&ss.sketch, sketch));
    let cached = held.then(|| app.viewport.display.lock().ok().and_then(|mut cache| cache.pieces(&state, id, index))).flatten();
    let phase = match cached {
        Some(segs) => dash_phase_of(&segs, plane, piece),
        None => dash_phase(sketch, index, plane, piece),
    };
    (mode, phase)
}

pub fn curve_with_budget(sketch: &Sketch, index: usize, plane: &Plane, proj: &Proj, ppp: f32, budget: &mut SamplingBudget) -> SampledPath {
    curve_with_budget_placed(sketch, index, plane, proj, ppp, budget, None)
}

/// [`curve_with_budget`], with each piece moved by `placed` first: a drawing preview put down by
/// the Insert SVG/DXF window's placement without importing the drawing again. Sampling happens
/// after the move, so the curve is drawn as the import would put it, perspective and all.
pub fn curve_with_budget_placed(
    sketch: &Sketch,
    index: usize,
    plane: &Plane,
    proj: &Proj,
    ppp: f32,
    budget: &mut SamplingBudget,
    placed: Option<&dyn Fn(cad_values::Seg2) -> cad_values::Seg2>,
) -> SampledPath {
    sample_pieces(display_segs(sketch, index, plane, proj), plane, proj, ppp, budget, placed)
}

/// The display pieces `segments` of a curve sampled for the view, within `budget`.
fn sample_pieces(
    segments: Vec<cad_values::Seg2>,
    plane: &Plane,
    proj: &Proj,
    ppp: f32,
    budget: &mut SamplingBudget,
    placed: Option<&dyn Fn(cad_values::Seg2) -> cad_values::Seg2>,
) -> SampledPath {
    let mut local = SamplingBudget::new(budget.remaining_vertices.min(4096), budget.remaining_nodes.min(65_536));
    let initial = local.clone();
    let mut out = SampledPath { parts: Vec::new(), quality: SamplingQuality::Complete, vertex_count: 0 };
    for segment in segments {
        let segment = placed.map_or(segment, |f| f(segment));
        let sampled = sample_segment(&segment, plane, &pixel_view(proj, ppp), &mut local);
        if sampled.quality != SamplingQuality::Complete {
            out.quality = sampled.quality;
        }
        out.vertex_count += sampled.vertex_count;
        out.parts.extend(sampled.parts);
    }
    budget.remaining_vertices -= initial.remaining_vertices - local.remaining_vertices;
    budget.remaining_nodes -= initial.remaining_nodes - local.remaining_nodes;
    out
}

pub fn curve_unclipped(sketch: &Sketch, index: usize, plane: &Plane, proj: &Proj, ppp: f32) -> SampledPath {
    let mut budget = SamplingBudget::new(4096, 65_536);
    let mut out = SampledPath { parts: Vec::new(), quality: SamplingQuality::Complete, vertex_count: 0 };
    for segment in display_segs(sketch, index, plane, proj) {
        let sampled = sample_segment_unclipped(&segment, plane, &pixel_view(proj, ppp), &mut budget);
        if sampled.quality != SamplingQuality::Complete {
            out.quality = sampled.quality;
        }
        out.vertex_count += sampled.vertex_count;
        out.parts.extend(sampled.parts);
    }
    out
}

#[cfg(test)]
pub fn curve_parts(sketch: &Sketch, index: usize, plane: &Plane, proj: &Proj, ppp: f32) -> Vec<Vec<Vec3>> {
    curve_with_budget(sketch, index, plane, proj, ppp, &mut SamplingBudget::new(4096, 65_536)).parts
}

/// A closed display region made from complete, unclipped adaptive boundaries. Near-plane
/// clipping, or a budget exhausted at the coarsest bound, suppresses the fill instead of
/// inventing closing edges.
#[cfg(test)]
pub fn display_region(region: &Region2, plane: &Plane, proj: &Proj, ppp: f32) -> Option<Region2> {
    let mut budget = SamplingBudget::new(4096, 65_536);
    display_region_with_budget(region, plane, proj, ppp, &mut budget)
}

/// [`display_region`] within a budget of `vertices`, so a test can make a profile outgrow it.
#[cfg(test)]
pub fn display_region_within(region: &Region2, plane: &Plane, proj: &Proj, ppp: f32, vertices: usize) -> Option<Region2> {
    display_region_with_budget(region, plane, proj, ppp, &mut SamplingBudget::new(vertices, 1_048_576))
}

/// The boundary bounds a profile fill is sampled to, in physical pixels, finest first. A
/// profile too large for its budget at one is sampled again at the next instead of being left
/// unfilled: a missing fill looks like an open contour (an imported drawing's profile of 1,242
/// splines lost its fill once zoomed in). The outline is drawn over it at the finest bound.
const FILL_PIXEL_ERRORS: [f64; 4] = [0.5, 1.0, 2.0, 4.0];
/// The vertices one profile fill may sample: this many, or [`FILL_VERTICES_PER_PIECE`] for each
/// exact piece of a profile of many, up to [`FILL_VERTICES_MAX`], which keeps the fill below the
/// 20,000 edges the slab triangulator takes.
const FILL_VERTICES: usize = 4096;
const FILL_VERTICES_PER_PIECE: usize = 4;
const FILL_VERTICES_MAX: usize = 16_384;
/// The traversal nodes a fill may visit per vertex it may sample.
const FILL_NODES_PER_VERTEX: usize = 16;

/// Why a profile has no display fill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FillFailure {
    /// Its boundary needs more vertices than its budget at the coarsest bound.
    Budget,
    /// Its sampled boundary does not close: the eye or near plane cuts it, or it can't be projected.
    Unclosed,
}

fn display_region_with_budget(region: &Region2, plane: &Plane, proj: &Proj, ppp: f32, shared: &mut SamplingBudget) -> Option<Region2> {
    match fill_region(region, plane, &pixel_view(proj, ppp), shared) {
        Ok(display) => Some(display),
        Err(failure) => {
            log::debug!("profile fill not drawn: {failure:?}");
            None
        }
    }
}

/// The display region of `region`, at the finest of [`FILL_PIXEL_ERRORS`] that fits. All
/// attempts together may visit the nodes of one: each one's traversal is charged to that
/// allowance and to `shared`, so a profile that fits at no bound costs what a single attempt
/// may. Only the vertices of the attempt kept are charged.
fn fill_region(region: &Region2, plane: &Plane, view: &PixelCurveView, shared: &mut SamplingBudget) -> Result<Region2, FillFailure> {
    let pieces = std::iter::once(&region.outer).chain(&region.holes).fold(0usize, |n, loop_| n.saturating_add(loop_.segs.len()));
    let cap = FILL_VERTICES.max(pieces.saturating_mul(FILL_VERTICES_PER_PIECE)).min(FILL_VERTICES_MAX);
    let mut nodes = shared.remaining_nodes.min(cap.saturating_mul(FILL_NODES_PER_VERTEX));
    for pixel_error in FILL_PIXEL_ERRORS {
        let mut budget = SamplingBudget::new(shared.remaining_vertices.min(cap), nodes);
        let initial = budget.clone();
        let attempt = sample_region(region, plane, view, pixel_error, &mut budget);
        let visited = initial.remaining_nodes.saturating_sub(budget.remaining_nodes);
        nodes = nodes.saturating_sub(visited);
        shared.remaining_nodes = shared.remaining_nodes.saturating_sub(visited);
        match attempt {
            Ok(display) => {
                shared.remaining_vertices =
                    shared.remaining_vertices.saturating_sub(initial.remaining_vertices.saturating_sub(budget.remaining_vertices));
                return Ok(display);
            }
            Err(FillFailure::Budget) if nodes > 0 => {}
            Err(failure) => return Err(failure),
        }
    }
    Err(FillFailure::Budget)
}

/// `region`'s boundaries sampled to `pixel_error` physical pixels within `budget`, as one closed
/// polygon each. Clipping or an exhausted budget fails it rather than inventing closing edges.
fn sample_region(
    region: &Region2,
    plane: &Plane,
    view: &PixelCurveView,
    pixel_error: f64,
    budget: &mut SamplingBudget,
) -> Result<Region2, FillFailure> {
    let mut boundary = |loop_: &Loop2| -> Result<Loop2, FillFailure> {
        let mut points: Vec<Vec2> = Vec::new();
        for segment in &loop_.segs {
            // A piece that continues the loop starts at the vertex the piece before kept, but its
            // first chord is charged both ends: it is lent that vertex, so it fits wherever the
            // vertices it adds do.
            let lent = usize::from(!points.is_empty());
            budget.remaining_vertices = budget.remaining_vertices.saturating_add(lent);
            let sampled = sample_segment_unclipped_within(segment, plane, view, budget, pixel_error);
            match sampled.quality {
                SamplingQuality::Complete => {}
                SamplingQuality::BudgetLimited => return Err(FillFailure::Budget),
                SamplingQuality::Invalid => return Err(FillFailure::Unclosed),
            }
            let [part] = sampled.parts.as_slice() else { return Err(FillFailure::Unclosed) };
            let (Some(first), Some(last)) = (part.first(), part.last()) else { return Err(FillFailure::Unclosed) };
            // Both exact endpoints must survive; a clipped boundary cannot close a region.
            if first.dist(plane.to_world(segment.start())) > 1e-8 || last.dist(plane.to_world(segment.end())) > 1e-8 {
                return Err(FillFailure::Unclosed);
            }
            let before = points.len();
            for point in part {
                let point = plane.to_local(*point);
                if points.last().is_none_or(|last| last.dist(point) > 1e-12) {
                    points.push(point);
                }
            }
            // Only the vertices kept count, so a profile of many short splines is not charged
            // twice for each joint; the loan is paid back from the joint the sampler charged.
            let refund = sampled.vertex_count.saturating_sub(points.len() - before);
            let Some(left) = budget.remaining_vertices.saturating_add(refund).checked_sub(lent) else {
                return Err(FillFailure::Budget);
            };
            budget.remaining_vertices = left;
        }
        // A cut boundary is refused above, curve by curve; what is left here is the gap the
        // profile itself was found with, which must not depend on where its loop starts (#42300).
        let closed = points.first().zip(points.last()).is_some_and(|(first, last)| first.dist(*last) <= solidcraft_engine::sketch::END_TOL);
        if points.len() < 3 || !closed {
            return Err(FillFailure::Unclosed);
        }
        points.pop();
        Ok(Loop2::polygon(&points))
    };
    let outer = boundary(&region.outer)?;
    let holes = region.holes.iter().map(&mut boundary).collect::<Result<Vec<_>, _>>()?;
    Ok(Region2 { outer, holes })
}

#[cfg(test)]
pub fn region_triangles(region: &Region2, plane: &Plane, proj: &Proj, ppp: f32) -> Vec<[Vec2; 3]> {
    display_region(region, plane, proj, ppp).map_or_else(Vec::new, |display| fill_triangles(&display, &mut 65_536))
}

/// Bound the slab triangulator's allocation before calling it. Every slab emits one
/// triangle per edge crossing it; complex fills are omitted rather than cut into holes.
pub fn fill_triangles(display: &Region2, budget: &mut usize) -> Vec<[Vec2; 3]> {
    let mut spans = Vec::new();
    for loop_ in std::iter::once(&display.outer).chain(&display.holes) {
        for segment in &loop_.segs {
            let (a, b) = (segment.start(), segment.end());
            if (a.y - b.y).abs() > 1e-12 {
                spans.push((a.y.min(b.y), a.y.max(b.y)));
            }
        }
    }
    let mut heights: Vec<f64> = spans.iter().flat_map(|&(lo, hi)| [lo, hi]).collect();
    heights.sort_by(f64::total_cmp);
    heights.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
    // An edge crosses the slabs between its end heights. Counting every edge in every slab
    // overestimated a zoomed-in ring a hundredfold and dropped its hover fill (#164).
    let slab = |y: f64| heights.partition_point(|h| *h < y - 1e-12);
    let crossings = spans.iter().fold(0usize, |n, &(lo, hi)| n.saturating_add(slab(hi).saturating_sub(slab(lo))));
    if crossings > *budget {
        return Vec::new();
    }
    let triangles = display.triangulate(1.0);
    *budget = budget.saturating_sub(triangles.len());
    triangles
}

pub fn boundary_parts(loop_: &Loop2, plane: &Plane, proj: &Proj, ppp: f32) -> Vec<Vec<Vec3>> {
    let mut budget = SamplingBudget::new(4096, 65_536);
    loop_.segs.iter().flat_map(|segment| sample_segment(segment, plane, &pixel_view(proj, ppp), &mut budget).parts).collect()
}

/// What one sketch may sample per model state and view: its curves and profiles cached, and the
/// vertices and nodes they take. Each sketch has its own (#6524): one shared by every sketch
/// let a large one drawn first (an imported drawing) use it all, so a later sketch's curves came
/// back empty, neither drawn nor pickable, while their points still showed.
struct SketchBudget {
    sampling: SamplingBudget,
    /// What its profile fills may take of `sampling`. The fills are sampled before the curves
    /// when the scene is cached, and when one is picked: without a share of their own, fills too
    /// large to draw could use it all, and the curves came back empty, not drawn nor pickable.
    fills: SamplingBudget,
    curves: usize,
    profiles: usize,
}

impl Default for SketchBudget {
    fn default() -> Self {
        Self { sampling: SamplingBudget::new(262_144, 2_000_000), fills: SamplingBudget::new(65_536, 524_288), curves: 0, profiles: 0 }
    }
}

impl SketchBudget {
    fn sampling_left(&self) -> bool {
        self.sampling.remaining_vertices > 0 && self.sampling.remaining_nodes > 0
    }

    fn room_for_curve(&self) -> bool {
        self.curves < SKETCH_CURVES && self.sampling_left()
    }

    fn room_for_profile(&self) -> bool {
        self.profiles < SKETCH_PROFILES && self.sampling_left() && self.fills.remaining_vertices > 0 && self.fills.remaining_nodes > 0
    }

    /// `region`'s display region, charged to both `sampling` and `fills`.
    fn fill(&mut self, region: &Region2, plane: &Plane, proj: &Proj, ppp: f32) -> Option<Region2> {
        let mut share = SamplingBudget::new(
            self.sampling.remaining_vertices.min(self.fills.remaining_vertices),
            self.sampling.remaining_nodes.min(self.fills.remaining_nodes),
        );
        let initial = share.clone();
        let display = display_region_with_budget(region, plane, proj, ppp, &mut share);
        let vertices = initial.remaining_vertices.saturating_sub(share.remaining_vertices);
        let nodes = initial.remaining_nodes.saturating_sub(share.remaining_nodes);
        for pool in [&mut self.sampling, &mut self.fills] {
            pool.remaining_vertices = pool.remaining_vertices.saturating_sub(vertices);
            pool.remaining_nodes = pool.remaining_nodes.saturating_sub(nodes);
        }
        display
    }
}

/// One sketch sampled past the cache (the open sketch at a dimension's typed value), within the
/// limits the cache gives one sketch: past them a curve or profile is not drawn, as there.
pub(crate) struct Uncached(SketchBudget);

#[cfg(test)]
thread_local! {
    /// A smaller sampling budget for [`Uncached`] (vertices), so a test can run out of it.
    pub(crate) static UNCACHED_VERTICES: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

impl Default for Uncached {
    fn default() -> Self {
        #[allow(unused_mut)]
        let mut budget = SketchBudget::default();
        #[cfg(test)]
        if let Some(vertices) = UNCACHED_VERTICES.with(std::cell::Cell::get) {
            budget.sampling = SamplingBudget::new(vertices, 1_048_576);
        }
        Self(budget)
    }
}

impl Uncached {
    pub(crate) fn curve(&mut self, sketch: &Sketch, index: usize, plane: &Plane, proj: &Proj, ppp: f32) -> Vec<Vec<Vec3>> {
        if !self.0.room_for_curve() {
            return Vec::new();
        }
        self.0.curves += 1;
        curve_with_budget(sketch, index, plane, proj, ppp, &mut self.0.sampling).parts
    }

    pub(crate) fn profile(&mut self, region: &Region2, plane: &Plane, proj: &Proj, ppp: f32) -> Option<Region2> {
        if !self.0.room_for_profile() {
            return None;
        }
        self.0.profiles += 1;
        self.0.fill(region, plane, proj, ppp)
    }
}

/// The most curves and profiles one sketch caches per model state and view. The curves are as many
/// as a sketch takes by default (Preferences › Sketch › Largest sketch): below that, the newest
/// ones, as a text's outline, were not drawn and nothing said so (#38984).
const SKETCH_CURVES: usize = 20_000;
const SKETCH_PROFILES: usize = 1024;
/// The most curves (and profiles) cached for every sketch together: a bound on memory however
/// many sketches are shown.
const CACHED_CURVES: usize = 65_536;
const CACHED_PROFILES: usize = 16_384;

#[derive(Default)]
pub struct DisplayCache {
    state: Option<Arc<ModelState>>,
    view: u64,
    curves: HashMap<(u64, usize, [u64; 9]), Arc<SampledPath>>,
    /// Where each sketch's curves lie on the screen ([`curve_boxes`]), on the plane last asked for.
    boxes: HashMap<u64, ([u64; 9], Arc<Vec<Rect>>)>,
    profiles: HashMap<(u64, usize, [u64; 9]), Arc<Option<Region2>>>,
    budgets: HashMap<u64, SketchBudget>,
    /// Each curve's exact pieces ([`pieces`]), by sketch and curve: they depend on the model
    /// state alone, so a new view keeps them and only a new state drops them.
    pieces: HashMap<(u64, usize), Arc<Vec<cad_values::Seg2>>>,
    /// How many times the pieces were cut, for tests.
    #[cfg(test)]
    pub(crate) cut: usize,
}

impl DisplayCache {
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.curves.len()
    }

    pub fn prepare(&mut self, state: Arc<ModelState>, proj: &Proj, ppp: f32) {
        self.reset(&state, proj, ppp);
    }

    fn reset(&mut self, state: &Arc<ModelState>, proj: &Proj, ppp: f32) {
        let view = projection_key(proj, ppp);
        self.adopt(state);
        if view != self.view {
            self.curves.clear();
            self.boxes.clear();
            self.profiles.clear();
            self.budgets.clear();
            self.view = view;
        }
    }

    /// Hold `state`: a new one drops everything made for the last.
    fn adopt(&mut self, state: &Arc<ModelState>) {
        if self.state.as_ref().is_none_or(|old| !Arc::ptr_eq(old, state)) {
            self.curves.clear();
            self.boxes.clear();
            self.profiles.clear();
            self.budgets.clear();
            self.pieces.clear();
            self.state = Some(Arc::clone(state));
        }
    }

    /// The exact pieces of curve `index` of sketch `sketch` in `state`, cut once per state.
    /// `None` for a sketch the state does not hold.
    fn pieces(&mut self, state: &Arc<ModelState>, sketch: u64, index: usize) -> Option<Arc<Vec<cad_values::Seg2>>> {
        self.adopt(state);
        if let Some(segs) = self.pieces.get(&(sketch, index)) {
            return Some(segs.clone());
        }
        let segs = Arc::new(pieces(&state.sketch(sketch)?.sketch, index));
        #[cfg(test)]
        {
            self.cut += 1;
        }
        if self.pieces.len() < CACHED_CURVES {
            self.pieces.insert((sketch, index), segs.clone());
        }
        Some(segs)
    }

    fn curve(&mut self, state: Arc<ModelState>, sketch: u64, index: usize, plane: &Plane, proj: &Proj, ppp: f32) -> Arc<SampledPath> {
        self.reset(&state, proj, ppp);
        let key = (sketch, index, plane_key(plane));
        if let Some(path) = self.curves.get(&key) {
            return path.clone();
        }
        let budget = self.budgets.entry(sketch).or_default();
        if !budget.room_for_curve() || self.curves.len() >= CACHED_CURVES {
            return Arc::new(SampledPath { parts: Vec::new(), quality: SamplingQuality::BudgetLimited, vertex_count: 0 });
        }
        let invalid = || SampledPath { parts: Vec::new(), quality: SamplingQuality::Invalid, vertex_count: 0 };
        let path = match (state.sketch(sketch), self.pieces(&state, sketch, index)) {
            (Some(ss), Some(segs)) => {
                let segments = display_segs_of(segs.as_ref().clone(), &ss.sketch, index, plane, proj);
                let budget = self.budgets.entry(sketch).or_default();
                budget.curves += 1;
                Arc::new(sample_pieces(segments, plane, proj, ppp, &mut budget.sampling, None))
            }
            _ => {
                self.budgets.entry(sketch).or_default().curves += 1;
                Arc::new(invalid())
            }
        };
        self.curves.insert(key, path.clone());
        path
    }

    fn curve_boxes(&mut self, state: Arc<ModelState>, sketch: u64, shown: &[bool], plane: &Plane, proj: &Proj, ppp: f32) -> Arc<Vec<Rect>> {
        self.reset(&state, proj, ppp);
        let on = plane_key(plane);
        if let Some((_, boxes)) = self.boxes.get(&sketch).filter(|(held, _)| *held == on) {
            return boxes.clone();
        }
        let boxes = shown.iter().enumerate().map(|(index, shown)| {
            // One not shown now is not sampled, so its place is not known if it shows later.
            if *shown { screen_box(&self.curve(state.clone(), sketch, index, plane, proj, ppp), proj) } else { Rect::EVERYTHING }
        });
        let boxes = Arc::new(boxes.collect::<Vec<_>>());
        self.boxes.insert(sketch, (on, boxes.clone()));
        boxes
    }

    fn profile(&mut self, state: Arc<ModelState>, sketch: u64, index: usize, plane: &Plane, proj: &Proj, ppp: f32) -> Arc<Option<Region2>> {
        self.reset(&state, proj, ppp);
        let key = (sketch, index, plane_key(plane));
        if let Some(region) = self.profiles.get(&key) {
            return region.clone();
        }
        let budget = self.budgets.entry(sketch).or_default();
        if !budget.room_for_profile() || self.profiles.len() >= CACHED_PROFILES {
            return Arc::new(None);
        }
        let region =
            Arc::new(state.sketch(sketch).and_then(|ss| ss.profiles.get(index)).and_then(|profile| budget.fill(&profile.region, plane, proj, ppp)));
        budget.profiles += 1;
        self.profiles.insert(key, region.clone());
        region
    }
}

pub fn profile_region(app: &SolveApp, sketch: u64, index: usize, plane: &Plane, proj: &Proj) -> Arc<Option<Region2>> {
    let state = crate::open_meshing::session_world(&app.session);
    let ppp = app.viewport.pixels_per_point();
    match app.viewport.display.lock() {
        Ok(mut cache) => cache.profile(state, sketch, index, plane, proj, ppp),
        Err(_) => Arc::new(None),
    }
}

/// The box round each curve of a sketch on the screen, as [`curve_sample`] draws it, by the curve's
/// index: a pick passes over the curves far from the pointer without looking each one up. `shown`
/// says which curves the sketch shows. Kept while the design and the view stay as they are; a curve
/// without a box may be anywhere.
pub(crate) fn curve_boxes(app: &SolveApp, sketch: u64, shown: &[bool], plane: &Plane, proj: &Proj) -> Arc<Vec<Rect>> {
    let state = crate::open_meshing::session_world(&app.session);
    let ppp = app.viewport.pixels_per_point();
    app.viewport.display.lock().map_or_else(|_| Arc::default(), |mut cache| cache.curve_boxes(state, sketch, shown, plane, proj, ppp))
}

#[cfg(test)]
thread_local! {
    /// How many single curves this thread asked [`curve_sample`] for (tests).
    pub(crate) static CURVES_LOOKED_UP: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub fn curve_sample(app: &SolveApp, sketch: u64, index: usize, plane: &Plane, proj: &Proj) -> Arc<SampledPath> {
    #[cfg(test)]
    CURVES_LOOKED_UP.with(|n| n.set(n.get() + 1));
    let state = crate::open_meshing::session_world(&app.session);
    let ppp = app.viewport.pixels_per_point();
    match app.viewport.display.lock() {
        Ok(mut cache) => cache.curve(state, sketch, index, plane, proj, ppp),
        Err(_) => Arc::new(state.sketch(sketch).map_or_else(
            || SampledPath { parts: Vec::new(), quality: SamplingQuality::Invalid, vertex_count: 0 },
            |ss| curve_with_budget(&ss.sketch, index, plane, proj, ppp, &mut SamplingBudget::new(4096, 65_536)),
        )),
    }
}

#[cfg(test)]
#[path = "infinite_line_display_tests.rs"]
mod infinite_line_display_tests;
