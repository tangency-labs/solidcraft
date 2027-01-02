//! The Edit Canvas / Calibrate card the Browser opens for a reference image: position, size,
//! angle, opacity and flip (live, one undo step per opening), or two points on the image and
//! their true distance. Calibrate accepts clicks in the viewport on the image (#9108). Straighten
//! takes two points along an edge of the image the same way and turns the image so that edge is
//! horizontal, vertical or at a typed angle (#11989).

use cad_values::{Plane, Vec2};
use egui::{Pos2, Stroke, vec2};
use serde_json::{Value, json};
use solidcraft_engine::geom::prelude::*;

use crate::SolveApp;
use crate::ui_kit;
use crate::viewport::Proj;
use solidcraft_engine::cmd::{PreparedTrace, TracePlacement};
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::doc::{blob::Blob, canvas::Canvas};
use solidcraft_theme::Tokens;
use std::sync::{Arc, Mutex, mpsc};

/// The card's selections are transient; cloning a card shares its immutable image and worker.
#[derive(Clone, Debug)]
pub(crate) struct TraceState {
    pub tolerances: Vec<f64>,
    pub active: Option<usize>,
    independent_tolerances: bool,
    /// Trace into lines, arcs and circles where the outline follows them (`shapes: "simple"`).
    simple: bool,
    confirmed: Vec<[f64; 2]>,
    picks: Vec<TracePick>,
    next_pick: u64,
    focus_revision: u64,
    resolution: u32,
    wheel_remainder: f64,
    wheel_last: Option<(f64, f64)>,
    preview: Arc<Mutex<TracePreview>>,
}

impl Default for TraceState {
    fn default() -> Self {
        Self {
            tolerances: Vec::new(),
            active: None,
            independent_tolerances: false,
            simple: false,
            confirmed: Vec::new(),
            picks: Vec::new(),
            next_pick: 0,
            focus_revision: 0,
            resolution: PreparedTrace::DEFAULT_RESOLUTION,
            wheel_remainder: 0.0,
            wheel_last: None,
            preview: Default::default(),
        }
    }
}

/// Pointer intent, resolved against source masks on the worker in click order.
#[derive(Clone, Debug)]
struct TracePick {
    point: [f64; 2],
    toggle: bool,
    target: Option<usize>,
    serial: u64,
    source: u64,
    focus_revision: u64,
}

#[derive(Debug)]
struct ResolvedSelection {
    regions: Vec<([f64; 2], f64)>,
    base_indices: Vec<Option<usize>>,
    active: Option<usize>,
    focus_revision: u64,
}

struct SelectionRequest {
    canvas: Canvas,
    frame: Option<[Vec2; 4]>,
    regions: Vec<([f64; 2], f64)>,
    prepared: Option<Arc<PreparedTrace>>,
    old: Vec<RegionMask>,
    picks: Vec<TracePick>,
    active: Option<usize>,
    resolution: u32,
    added_tolerance: f64,
    independent_tolerances: bool,
}

#[derive(Clone, Debug)]
struct RegionMask {
    seed: [usize; 2],
    tolerance: f64,
    pixels: Arc<Vec<u8>>,
}

fn regions_match(candidate: &RegionMask, previous: &RegionMask, width: usize) -> bool {
    let index = candidate.seed[1] * width + candidate.seed[0];
    let previous_index = previous.seed[1] * width + previous.seed[0];
    previous.pixels.get(index) == Some(&1) && candidate.pixels.get(previous_index) == Some(&1)
}

#[derive(Debug, Default)]
struct TracePreview {
    source: Option<Blob>,
    prepared: Option<Arc<PreparedTrace>>,
    masks: Vec<RegionMask>,
    applied: Option<u64>,
    applied_layout: Option<u64>,
    running: Option<(u64, u64, mpsc::Receiver<TraceResult>)>,
    error: bool,
    limit_reached: bool,
    compute_ms: Option<f64>,
    overlay_ms: f64,
    render_limit: usize,
    overlay: Option<TraceOverlay>,
    overlay_running: Option<(OverlayKey, mpsc::Receiver<TraceOverlay>)>,
    applying: Option<mpsc::Receiver<Result<solidcraft_engine::ComputedCommands, String>>>,
}

#[derive(Debug)]
struct TraceResult {
    elapsed_ms: f64,
    duplicate_of: Vec<Option<usize>>,
    selection: Option<ResolvedSelection>,
    limit_reached: bool,
    source: Blob,
    prepared: Option<Arc<PreparedTrace>>,
    masks: Vec<RegionMask>,
    error: bool,
}

type OverlayKey = (u64, Option<usize>, Vec<egui::Color32>, usize);

#[derive(Debug)]
struct TraceOverlay {
    elapsed_ms: f64,
    key: OverlayKey,
    version: u64,
    size: [u32; 2],
    rgba: Arc<Vec<u8>>,
}

thread_local! {
    static TRACE_VERSION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn region_colors(count: usize, active: Option<usize>) -> Vec<egui::Color32> {
    let t = Tokens::get();
    let palette = [t.sketch_accent, t.surface_accent, t.mesh_accent, t.form_accent, t.render_accent];
    (0..count)
        .map(|i| {
            let color = palette.get(i % palette.len()).copied().unwrap_or(t.accent);
            color.gamma_multiply(if Some(i) == active { 0.65 } else { 0.35 })
        })
        .collect()
}

fn trace_frame(app: &SolveApp, c: &Canvas) -> Option<[Vec2; 4]> {
    c.anchor.as_ref().and_then(|a| app.session.doc.canvas_anchor_frame(c, a, &app.session.model.state()).ok())
}

fn preview_key(c: &Canvas, frame: Option<[Vec2; 4]>, regions: &[([f64; 2], f64)], resolution: u32) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    resolution.hash(&mut h);
    c.bytes().as_ptr().hash(&mut h);
    c.bytes().len().hash(&mut h);
    c.flip.hash(&mut h);
    for v in [c.center.x, c.center.y, c.width, c.angle] {
        v.to_bits().hash(&mut h);
    }
    for p in frame.into_iter().flatten() {
        p.x.to_bits().hash(&mut h);
        p.y.to_bits().hash(&mut h);
    }
    for (p, t) in regions {
        p[0].to_bits().hash(&mut h);
        p[1].to_bits().hash(&mut h);
        t.to_bits().hash(&mut h);
    }
    h.finish()
}

fn compute_trace(
    c: Canvas,
    frame: Option<[Vec2; 4]>,
    regions: Vec<([f64; 2], f64)>,
    prepared: Option<Arc<PreparedTrace>>,
    old: Vec<RegionMask>,
    confirmed: Vec<[f64; 2]>,
    resolution: u32,
) -> TraceResult {
    let started = web_time::Instant::now();
    let prepared = prepared
        .filter(|image| image.resolution() == resolution)
        .or_else(|| PreparedTrace::with_resolution(c.bytes(), c.orientation, resolution).map(Arc::new));
    let mut result = TraceResult {
        elapsed_ms: 0.0,
        duplicate_of: Vec::new(),
        selection: None,
        limit_reached: false,
        source: c.data.clone(),
        prepared,
        masks: Vec::new(),
        error: false,
    };
    let Some(image) = result.prepared.as_ref() else {
        result.error = true;
        return result;
    };
    let placement = TracePlacement::new(&c, frame, image.dimensions());
    for (point, tolerance) in regions {
        let Some(seed) = placement.pixel(Vec2::new(point[0], point[1])) else {
            result.error = true;
            return result;
        };
        let mask = old.iter().find(|m| m.seed == seed && m.tolerance == tolerance).cloned().unwrap_or_else(|| RegionMask {
            seed,
            tolerance,
            pixels: Arc::new(image.mask(seed, tolerance).into_iter().map(|v| u8::from(v > 0.5)).collect()),
        });
        // Only newly picked regions are deduplicated. Existing regions may legitimately overlap
        // or become identical when the user changes their independent tolerances.
        let duplicate = if confirmed.contains(&point) {
            None
        } else {
            let width = image.dimensions()[0];
            result.masks.iter().position(|previous| regions_match(&mask, previous, width))
        };
        result.duplicate_of.push(duplicate);
        result.masks.push(mask);
    }
    result.elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    result
}

fn selection_key(panel: &crate::browser::CanvasPanel, c: &Canvas, frame: Option<[Vec2; 4]>, regions: &[([f64; 2], f64)]) -> u64 {
    use std::hash::{Hash, Hasher};
    let base = preview_key(c, frame, regions, panel.trace_state.resolution);
    if panel.trace_state.picks.is_empty() {
        return base;
    }
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    base.hash(&mut hash);
    added_tolerance(panel).to_bits().hash(&mut hash);
    panel.trace_state.independent_tolerances.hash(&mut hash);
    for pick in &panel.trace_state.picks {
        pick.serial.hash(&mut hash);
        pick.toggle.hash(&mut hash);
        pick.target.hash(&mut hash);
        pick.source.hash(&mut hash);
        pick.point[0].to_bits().hash(&mut hash);
        pick.point[1].to_bits().hash(&mut hash);
    }
    hash.finish()
}

fn compute_selection(request: SelectionRequest) -> TraceResult {
    let started = web_time::Instant::now();
    let SelectionRequest { canvas, frame, regions, prepared, old, picks, mut active, resolution, added_tolerance, independent_tolerances } = request;
    let mut next_tolerance = added_tolerance;
    // Accepted regions retain their identity even if later tolerance changes make masks overlap.
    let confirmed = regions.iter().map(|region| region.0).collect();
    let mut result = compute_trace(canvas.clone(), frame, regions.clone(), prepared, old, confirmed, resolution);
    if result.error || picks.is_empty() {
        return result;
    }
    let Some(image) = result.prepared.as_ref() else { return result };
    let placement = TracePlacement::new(&canvas, frame, image.dimensions());
    let source = preview_key(&canvas, frame, &[], resolution);
    let width = image.dimensions()[0];
    let mut selected: Vec<_> = regions
        .into_iter()
        .zip(result.masks.iter().cloned())
        .enumerate()
        .map(|(index, ((point, tolerance), mask))| (point, tolerance, mask, Some(index)))
        .collect();
    let mut last_mask: Option<RegionMask> = None;
    for pick in &picks {
        if pick.source != source {
            continue;
        }
        let Some(seed) = placement.pixel(Vec2::new(pick.point[0], pick.point[1])) else { continue };
        let mask = selected
            .iter()
            .map(|region| &region.2)
            .chain(last_mask.as_ref())
            .find(|mask| mask.seed == seed && mask.tolerance == 20.0)
            .cloned()
            .unwrap_or_else(|| RegionMask {
                seed,
                tolerance: 20.0,
                pixels: Arc::new(image.mask(seed, 20.0).into_iter().map(|pixel| u8::from(pixel > 0.5)).collect()),
            });
        // The active region is drawn on top. Match it first when several masks overlap.
        let marker = pick.target.and_then(|target| selected.iter().position(|region| region.3 == Some(target)));
        let order = marker
            .into_iter()
            .chain(active.filter(|index| Some(*index) != marker))
            .chain((0..selected.len()).rev().filter(|index| Some(*index) != active && Some(*index) != marker));
        let matched = order.into_iter().find(|index| selected.get(*index).is_some_and(|region| regions_match(&mask, &region.2, width)));
        last_mask = Some(mask.clone());
        if let Some(index) = matched {
            if pick.toggle {
                selected.remove(index);
                active = if selected.is_empty() {
                    None
                } else {
                    Some(active.map_or(0, |previous| if previous > index { previous - 1 } else { previous.min(selected.len() - 1) }))
                };
            } else {
                active = Some(index);
            }
        } else if selected.len() < MAX_TRACE_POINTS {
            selected.push((pick.point, next_tolerance, mask, None));
            if independent_tolerances {
                next_tolerance = 20.0;
            }
            active = Some(selected.len() - 1);
        } else {
            result.limit_reached = true;
        }
    }
    result.selection = Some(ResolvedSelection {
        regions: selected.iter().map(|region| (region.0, region.1)).collect(),
        base_indices: selected.iter().map(|region| region.3).collect(),
        active,
        focus_revision: picks.last().map_or(0, |pick| pick.focus_revision),
    });
    result.masks = selected
        .into_iter()
        .map(|(_, tolerance, mask, _)| {
            if mask.tolerance == tolerance {
                mask
            } else {
                // Pick identity uses the reference tolerance, the preview uses the region's value.
                RegionMask {
                    seed: mask.seed,
                    tolerance,
                    pixels: Arc::new(image.mask(mask.seed, tolerance).into_iter().map(|pixel| u8::from(pixel > 0.5)).collect()),
                }
            }
        })
        .collect();
    result.elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    result
}

fn apply_selection(
    panel: &mut crate::browser::CanvasPanel,
    cache: &mut TracePreview,
    selection: ResolvedSelection,
    c: &Canvas,
    frame: Option<[Vec2; 4]>,
) {
    let active = if selection.focus_revision == panel.trace_state.focus_revision {
        selection.active
    } else {
        panel.trace_state.active.and_then(|index| selection.base_indices.iter().position(|base| *base == Some(index))).or_else(|| {
            (!selection.regions.is_empty()).then_some(panel.trace_state.active.unwrap_or(0).min(selection.regions.len().saturating_sub(1)))
        })
    };

    reset_wheel(panel);
    panel.points = selection.regions.iter().map(|region| region.0).collect();
    panel.trace_state.tolerances = selection.regions.iter().map(|region| region.1).collect();
    panel.trace_state.active = active;
    load_active_tolerance(panel);

    panel.picked_both = !panel.points.is_empty();
    panel.trace_state.picks.clear();
    panel.trace_state.confirmed = panel.points.clone();
    cache.applied = Some(selection_key(panel, c, frame, &selection.regions));
    cache.applied_layout = Some(selection_key(panel, c, frame, &selection.regions.iter().map(|region| (region.0, 0.0)).collect::<Vec<_>>()));
    cache.overlay = None;
}

/// Apply the worker's region identity decisions without scanning image pixels on the UI thread.
fn deduplicate_trace(
    panel: &mut crate::browser::CanvasPanel,
    cache: &mut TracePreview,
    duplicate_of: &[Option<usize>],
    c: &Canvas,
    frame: Option<[Vec2; 4]>,
) -> bool {
    if duplicate_of.len() != panel.points.len() || cache.masks.len() != panel.points.len() {
        return false;
    }
    let mut keep = Vec::new();
    let mut remap = Vec::new();
    for (i, duplicate) in duplicate_of.iter().enumerate() {
        if let Some(existing) = duplicate.and_then(|j| remap.get(j).copied()) {
            remap.push(existing);
        } else {
            remap.push(keep.len());
            keep.push(i);
        }
    }
    if keep.len() == panel.points.len() {
        return false;
    }
    let points = std::mem::take(&mut panel.points);
    let tolerances = std::mem::take(&mut panel.trace_state.tolerances);
    let masks = std::mem::take(&mut cache.masks);
    let active = panel.trace_state.active.and_then(|i| remap.get(i).copied()).unwrap_or(0);
    panel.points = keep.iter().filter_map(|&i| points.get(i).copied()).collect();
    panel.trace_state.tolerances = keep.iter().map(|&i| tolerances.get(i).copied().unwrap_or(20.0)).collect();
    cache.masks = keep.iter().filter_map(|&i| masks.get(i).cloned()).collect();
    activate(panel, active);
    let regions: Vec<_> =
        panel.points.iter().enumerate().map(|(i, point)| (*point, panel.trace_state.tolerances.get(i).copied().unwrap_or(20.0))).collect();
    cache.applied = Some(preview_key(c, frame, &regions, panel.trace_state.resolution));
    cache.applied_layout =
        Some(preview_key(c, frame, &regions.iter().map(|(point, _)| (*point, 0.0)).collect::<Vec<_>>(), panel.trace_state.resolution));
    cache.overlay = None;
    true
}

/// Coalesce slider movement into one worker. Intermediate results may show only on the same selections.
fn update_trace(app: &SolveApp, ctx: &egui::Context, panel: &mut crate::browser::CanvasPanel, c: &Canvas) {
    let regions: Vec<_> = panel.points.iter().enumerate().map(|(i, p)| (*p, panel.trace_state.tolerances.get(i).copied().unwrap_or(20.0))).collect();
    let frame = trace_frame(app, c);
    let source = preview_key(c, frame, &[], panel.trace_state.resolution);
    panel.trace_state.picks.retain(|pick| pick.source == source);
    let key = selection_key(panel, c, frame, &regions);
    let layout_regions: Vec<_> = regions.iter().map(|(p, _)| (*p, 0.0)).collect();
    let layout = selection_key(panel, c, frame, &layout_regions);
    let preview = Arc::clone(&panel.trace_state.preview);
    let Ok(mut cache) = preview.lock() else { return };
    if let Some((running_key, running_layout, rx)) = cache.running.as_ref() {
        let running_key = *running_key;
        let running_layout = *running_layout;
        match rx.try_recv() {
            Ok(result) => {
                let current = running_key == key && !result.error;
                if running_key == key && result.error {
                    panel.trace_state.picks.clear();
                    ctx.request_repaint();
                }
                let duplicate_of = result.duplicate_of;
                let selection = result.selection;
                cache.limit_reached = current && result.limit_reached;
                cache.running = None;
                // Even an obsolete job can supply the decoded source and reusable masks.
                cache.source = Some(result.source);
                cache.prepared = result.prepared;
                cache.masks = result.masks;
                cache.error = result.error;
                cache.applied = Some(running_key);
                cache.applied_layout = Some(running_layout);
                cache.overlay = None;
                if current {
                    cache.compute_ms =
                        selection.as_ref().map_or(!panel.points.is_empty(), |resolved| !resolved.regions.is_empty()).then_some(result.elapsed_ms);
                    cache.overlay_ms = 0.0;
                    if let Some(selection) = selection {
                        apply_selection(panel, &mut cache, selection, c, frame);
                        ctx.request_repaint();
                        return;
                    }
                    let changed = deduplicate_trace(panel, &mut cache, &duplicate_of, c, frame);
                    panel.trace_state.confirmed = panel.points.clone();
                    if changed {
                        ctx.request_repaint();
                        return;
                    }
                }
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                if running_key == key {
                    panel.trace_state.picks.clear();
                    ctx.request_repaint();
                }
                cache.running = None;
                cache.error = true;
                cache.applied = Some(running_key);
                cache.applied_layout = Some(running_layout);
                cache.overlay = None;
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }
    if cache.applied == Some(key) || cache.running.is_some() {
        if cache.applied == Some(key) && !cache.error {
            update_overlay(ctx, panel, &mut cache);
        }
        if cache.running.is_some() || cache.overlay_running.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        return;
    }
    let same_source = cache.source.as_ref().is_some_and(|b| std::ptr::eq(b.as_bytes(), c.bytes()))
        && cache.prepared.as_ref().is_some_and(|image| image.resolution() == panel.trace_state.resolution);
    let prepared = same_source.then(|| cache.prepared.clone()).flatten();
    let old = if same_source { cache.masks.clone() } else { Vec::new() };
    let resolution = panel.trace_state.resolution;
    let request = SelectionRequest {
        canvas: c.clone(),
        frame,
        regions,
        prepared,
        old,
        picks: panel.trace_state.picks.clone(),
        active: panel.trace_state.active,
        resolution,
        added_tolerance: added_tolerance(panel),
        independent_tolerances: panel.trace_state.independent_tolerances,
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        match std::thread::Builder::new().name("canvas-region-preview".into()).spawn(move || {
            let result = compute_selection(request);
            let _ = tx.send(result);
            ctx.request_repaint();
        }) {
            Ok(_) => cache.running = Some((key, layout, rx)),
            Err(_) => {
                panel.trace_state.picks.clear();
                cache.error = true;
                cache.applied = Some(key);
                cache.applied_layout = Some(layout);
            }
        }
    }
    // As with feature previews, the browser runs bounded work directly without native threads.
    #[cfg(target_arch = "wasm32")]
    {
        let result = compute_selection(request);
        let duplicate_of = result.duplicate_of;
        let selection = result.selection;
        cache.limit_reached = result.limit_reached;
        cache.source = Some(result.source);
        cache.prepared = result.prepared;
        cache.masks = result.masks;
        cache.error = result.error;
        cache.applied = Some(key);
        cache.applied_layout = Some(layout);
        cache.overlay = None;
        if cache.error {
            panel.trace_state.picks.clear();
        }
        if !cache.error {
            cache.compute_ms =
                selection.as_ref().map_or(!panel.points.is_empty(), |resolved| !resolved.regions.is_empty()).then_some(result.elapsed_ms);
            cache.overlay_ms = 0.0;
            if let Some(selection) = selection {
                apply_selection(panel, &mut cache, selection, c, frame);
            } else {
                deduplicate_trace(panel, &mut cache, &duplicate_of, c, frame);
            }
            panel.trace_state.confirmed = panel.points.clone();
        }
    }
    ctx.request_repaint();
}

fn overlay_version() -> u64 {
    TRACE_VERSION.with(|v| {
        let next = v.get().wrapping_add(1);
        v.set(next);
        next
    })
}

fn make_overlay(key: OverlayKey, [w, h]: [usize; 2], masks: Vec<RegionMask>) -> TraceOverlay {
    let started = web_time::Instant::now();
    let longest = w.max(h).max(1);
    let limit = key.3.max(1).min(longest);
    let ow = ((w as u64 * limit as u64 / longest as u64) as usize).max(1);
    let oh = ((h as u64 * limit as u64 / longest as u64) as usize).max(1);
    let mut rgba = vec![0; ow * oh * 4];
    let order = (0..masks.len()).filter(|i| Some(*i) != key.1).chain(key.1);
    for i in order {
        let (Some(mask), Some(color)) = (masks.get(i), key.2.get(i)) else { continue };
        let color = color.to_srgba_unmultiplied();
        if [ow, oh] == [w, h] {
            for (pixel, selected) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(mask.pixels.iter()) {
                if *selected != 0 {
                    pixel.copy_from_slice(&color);
                }
            }
        } else if w != 0 && h != 0 {
            // Pool coverage only for display when the device cannot hold a larger texture.
            // Every selected source pixel contributes, including a tiny isolated detail.
            // Selection masks and final geometry retain their full requested resolution.
            for (index, selected) in mask.pixels.iter().enumerate() {
                if *selected == 0 {
                    continue;
                }
                let x = (index % w) as u64 * ow as u64 / w as u64;
                let y = (index / w) as u64 * oh as u64 / h as u64;
                let at = (y as usize * ow + x as usize) * 4;
                if let Some(pixel) = rgba.get_mut(at..at + 4) {
                    pixel.copy_from_slice(&color);
                }
            }
        }
    }
    TraceOverlay { elapsed_ms: started.elapsed().as_secs_f64() * 1000.0, key, version: 0, size: [ow as u32, oh as u32], rgba: Arc::new(rgba) }
}

/// Large overlays are composed beside the native window, including active-row recolouring.
fn update_overlay(ctx: &egui::Context, panel: &crate::browser::CanvasPanel, cache: &mut TracePreview) {
    let Some(applied) = cache.applied else { return };
    cache.render_limit = ctx.input(|input| input.max_texture_side).max(1);
    if cache.overlay.as_ref().is_some_and(|overlay| overlay.size.iter().any(|side| *side as usize > cache.render_limit)) {
        cache.overlay = None;
    }
    let key = (applied, panel.trace_state.active, region_colors(panel.points.len(), panel.trace_state.active), cache.render_limit);
    if let Some((_, done)) = cache.overlay_running.as_ref() {
        match done.try_recv() {
            Ok(mut overlay) => {
                cache.overlay_running = None;
                if overlay.key == key {
                    overlay.version = overlay_version();
                    cache.overlay_ms = overlay.elapsed_ms;
                    cache.overlay = Some(overlay);
                }
            }
            Err(mpsc::TryRecvError::Disconnected) => cache.overlay_running = None,
            Err(mpsc::TryRecvError::Empty) => return,
        }
    }
    if panel.trace_state.resolution <= PreparedTrace::DEFAULT_RESOLUTION || cache.overlay.as_ref().is_some_and(|overlay| overlay.key == key) {
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(prepared) = cache.prepared.as_ref() {
        let dimensions = prepared.dimensions();
        let masks = cache.masks.clone();
        let (tx, rx) = mpsc::channel();
        let worker_key = key.clone();
        let worker_ctx = ctx.clone();
        if std::thread::Builder::new()
            .name("canvas-region-overlay".into())
            .spawn(move || {
                let _ = tx.send(make_overlay(worker_key, dimensions, masks));
                worker_ctx.request_repaint();
            })
            .is_ok()
        {
            cache.overlay_running = Some((key, rx));
        }
    }
    #[cfg(target_arch = "wasm32")]
    if let Some(prepared) = cache.prepared.as_ref() {
        let mut overlay = make_overlay(key, prepared.dimensions(), cache.masks.clone());
        overlay.version = overlay_version();
        cache.overlay_ms = overlay.elapsed_ms;
        cache.overlay = Some(overlay);
    }
}

/// Same image quad for every renderer; the active mask wins overlaps without accumulating alpha.
pub(crate) fn trace_overlay(app: &SolveApp, canvas: ObjectId) -> Option<crate::gpu::GpuImage> {
    let panel = app.tree.canvas_panel.as_ref().filter(|p| p.trace && p.canvas == canvas && !p.points.is_empty())?;
    let c = app.session.doc.canvases.iter().find(|c| c.id == canvas && c.visible && c.opacity > 0.0)?;
    let mut cache = panel.trace_state.preview.lock().ok()?;
    let applied = cache.applied?;
    let regions: Vec<_> = panel.points.iter().map(|p| (*p, 0.0)).collect();
    let current_layout = selection_key(panel, c, trace_frame(app, c), &regions);
    if cache.error || cache.applied_layout != Some(current_layout) {
        return None;
    }
    let colors = region_colors(panel.points.len(), panel.trace_state.active);
    let limit = if cache.render_limit == 0 { PreparedTrace::DEFAULT_RESOLUTION as usize } else { cache.render_limit };
    let key = (applied, panel.trace_state.active, colors.clone(), limit);
    if cache.overlay.as_ref().is_none_or(|o| o.key != key) {
        if panel.trace_state.resolution > PreparedTrace::DEFAULT_RESOLUTION {
            // The panel schedules composition; never scan a large mask on the window thread.
            return cache.overlay.as_ref().filter(|overlay| overlay.key.0 == applied).and_then(|overlay| overlay_image(app, c, overlay));
        }
        let dimensions = cache.prepared.as_ref()?.dimensions();
        let mut overlay = make_overlay(key, dimensions, cache.masks.clone());
        overlay.version = overlay_version();
        cache.overlay_ms = overlay.elapsed_ms;
        cache.overlay = Some(overlay);
    }
    overlay_image(app, c, cache.overlay.as_ref()?)
}

fn overlay_image(app: &SolveApp, c: &Canvas, overlay: &TraceOverlay) -> Option<crate::gpu::GpuImage> {
    let (vals, _) = app.session.doc.param_values();
    let corners = app.session.doc.canvas_corners(&vals, c, &app.session.model.state()).ok()?.map(|p| [p.x as f32, p.y as f32, p.z as f32]);
    Some(crate::gpu::GpuImage {
        id: u64::MAX,
        version: overlay.version,
        size: overlay.size,
        rgba: overlay.rgba.clone(),
        corners,
        opacity: 1.0,
        region: None,
        moved_by: Vec::new(),
        tiled: false,
    })
}

fn tracing(panel: &crate::browser::CanvasPanel) -> bool {
    panel.trace_state.preview.lock().is_ok_and(|cache| cache.applying.is_some())
}

fn poll_tracing(app: &mut SolveApp, panel: &crate::browser::CanvasPanel) -> Option<Result<(), String>> {
    let result = {
        let mut cache = panel.trace_state.preview.lock().ok()?;
        let done = cache.applying.as_ref()?;
        let result = match done.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err(crate::tr!("browser.trace_computation_failed").into()),
        };
        cache.applying = None;
        result
    };
    Some(result.and_then(|prepared| {
        if app.file_load_holds() || app.file_picker_busy() {
            return Err(solidcraft_ui_text::tr_by_id("a file operation is in progress").to_string());
        }
        let replies = app.session.accept_commands(prepared).map_err(|error| error.to_string())?;
        app.big_operation = true;
        for (id, reply) in replies {
            app.command_completed(&id, Ok(reply))?;
        }
        Ok(())
    }))
}

#[cfg(not(target_arch = "wasm32"))]
fn begin_tracing(app: &SolveApp, ctx: &egui::Context, panel: &crate::browser::CanvasPanel, params: Value) -> Result<(), String> {
    let scratch = app.session.scratch_as_shown();
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    std::thread::Builder::new()
        .name("canvas-trace".into())
        .spawn(move || {
            let result = scratch.compute_commands(&[("canvas.to_sketch".into(), params)], None).map_err(|error| error.to_string());
            let _ = tx.send(result);
            ctx.request_repaint();
        })
        .map_err(|error| crate::tr!("browser.trace_start_failed", error = &error.to_string()))?;
    let mut cache = panel.trace_state.preview.lock().map_err(|error| error.to_string())?;
    cache.applying = Some(rx);
    Ok(())
}

/// Why `c` can no longer be placed by a sketch: the sketch whose frame it follows is deleted.
/// A suppressed or rolled-back sketch is still in the design, so it is not reported.
pub(crate) fn lost_frame(doc: &solidcraft_engine::doc::Document, c: &solidcraft_engine::doc::canvas::Canvas) -> Option<String> {
    let anchor = c.anchor.as_ref()?;
    doc.feature(anchor.sketch).is_none().then(|| tr!("browser.canvas_sketch_gone").to_string())
}

pub(crate) fn panel(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut m) = app.tree.canvas_panel.clone() else { return };
    let Some(c) = app.session.doc.canvases.iter().find(|c| c.id == m.canvas).cloned() else {
        app.tree.canvas_panel = None;
        return;
    };
    if m.trace {
        match poll_tracing(app, &m) {
            Some(Ok(())) => {
                app.tree.canvas_panel = None;
                return;
            }
            Some(Err(error)) => app.set_status(error, true),
            None => {}
        }
    }
    let applying = tracing(&m);
    let busy = applying || !m.trace_state.picks.is_empty();
    if busy {
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
    }
    let mut edit: Option<Value> = None;
    // "Follow a frame in the sketch" clicked: Some(true) ties the image to a construction
    // rectangle in a sketch (Frame Sketch), Some(false) sets it free again (#18405).
    let mut follow: Option<bool> = None;
    // Edit Sketch clicked: the sketch whose frame the image follows.
    let mut open_sketch: Option<u64> = None;
    let (units, decimals) = (app.session.doc.units.clone(), app.preferences.length_decimals);
    let title_id = if m.trace {
        "browser.trace_title"
    } else if m.straighten {
        "browser.straighten_title"
    } else if m.calibrate {
        "browser.calibrate_title"
    } else {
        "browser.edit_canvas_title"
    };
    let title = solidcraft_ui_text::format(title_id, &[("name", &c.name)]);
    let (pivot, at) = crate::shell::floating_editor_anchor(app, ctx);
    let (picks, straighten, name) = (m.picks_points(), m.straighten, c.id);
    let (ok, cancel) = if m.trace {
        (tr!("ui.trace"), tr!("ui.cancel"))
    } else if straighten {
        (tr!("ui.straighten"), tr!("ui.cancel"))
    } else if picks {
        (solidcraft_ui_text::tr_label("Calibrate"), tr!("ui.cancel"))
    } else {
        ("", tr!("ui.close"))
    };
    let trace_height = crate::shell::content_rect(app, app.viewport.rect.unwrap_or_else(|| ctx.content_rect())).height();
    if app.esc_handled {
        // This frame's Esc already cancelled a drag of the image (`cancel_drag`): the card stays.
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    }
    let (closed, action) = ui_kit::Window::new(egui::Id::unique("sc_canvas_panel"), "canvas", &title)
        .placed(pivot, at)
        .fields()
        .actions(ok, cancel, None)
        .show(ctx, !busy, |ui| {
            if m.trace {
                ui.add_enabled_ui(!busy, |ui| {
                    sync_trace_regions(&mut m);
                    store_tolerance(&mut m);
                    trace_rows(ui, &mut m, trace_height);
                    let wheel_enabled = app.preferences.trace_tolerance_wheel;
                    if ui_kit::checkbox_row(ui, "trace_tolerance_wheel", tr!("browser.trace_tolerance_wheel_option"), wheel_enabled) {
                        crate::prefs::remember_send_choice(app, |p| p.trace_tolerance_wheel = !wheel_enabled);
                        reset_wheel(&mut m);
                    }
                    if ui_kit::checkbox_row(ui, "trace_independent", tr!("browser.trace_independent"), m.trace_state.independent_tolerances) {
                        m.trace_state.independent_tolerances = !m.trace_state.independent_tolerances;
                        reset_wheel(&mut m);
                    }
                    if ui_kit::checkbox_row(ui, "trace_simple", tr!("browser.trace_simple"), m.trace_state.simple) {
                        m.trace_state.simple = !m.trace_state.simple;
                    }
                    let label = match m.trace_state.active {
                        Some(i) if m.trace_state.independent_tolerances => {
                            tr!("browser.trace_active_tolerance", number = &(i + 1).to_string()).to_string()
                        }
                        _ => tr!("browser.trace_tolerance").to_string(),
                    };
                    ui_kit::row(ui, &label, |ui| ui_kit::slider(ui, &mut m.tolerance, 0.0..=100.0, Default::default()));
                    store_tolerance(&mut m);
                });
            } else if picks {
                ui_kit::text(ui, solidcraft_ui_text::tr_by_id(hint(&m)), ui_kit::Text::Note("calibrate_hint"));
                for (label, p) in [("Point A", &mut m.a), ("Point B", &mut m.b)] {
                    ui_kit::row(ui, solidcraft_ui_text::tr_label(label), |ui| {
                        let [x, y] = p;
                        ui.horizontal(|ui| {
                            ui_kit::length_field(ui, x, &units, decimals);
                            ui_kit::length_field(ui, y, &units, decimals);
                        });
                    });
                }
                if straighten {
                    let options = [tr!("browser.straighten_horizontal"), tr!("browser.straighten_vertical"), tr!("ui.angle")];
                    let targets = ["straighten:horizontal", "straighten:vertical", "straighten:angle"];
                    ui_kit::row(ui, tr!("browser.straighten_angle"), |ui| {
                        ui_kit::segmented(ui, &mut m.direction, &options, ui_kit::Segments { targets: &targets, ..Default::default() })
                    });
                    if m.direction == 2 {
                        ui_kit::row(ui, tr!("ui.angle"), |ui| ui_kit::angle_field(ui, &mut m.angle));
                        if !m.angle.is_finite() {
                            m.angle = 0.0;
                        }
                        m.angle = m.angle.clamp(-360.0, 360.0);
                    }
                } else {
                    ui_kit::row(ui, solidcraft_ui_text::tr_label("Distance"), |ui| ui_kit::length_field(ui, &mut m.distance, &units, decimals));
                    m.distance = m.distance.clamp(0.001, 1e6);
                }
            } else if let Some(anchor) = &c.anchor {
                if ui_kit::checkbox_row(ui, "canvas_follow_frame", tr!("browser.canvas_follow_frame"), true) {
                    follow = Some(false);
                }
                // Its sketch's points place, turn and size it: only its look is edited here.
                let lost = lost_frame(&app.session.doc, &c);
                // Edit Sketch is off while the sketch is deleted.
                let there = lost.is_none();
                match lost {
                    Some(why) => ui_kit::text(ui, &why, ui_kit::Text::Note("canvas_sketch_gone")),
                    None => ui_kit::text(ui, tr!("browser.canvas_anchored"), ui_kit::Text::Note("canvas_anchored")),
                };
                if ui_kit::button(ui, tr!("cmd.sketch_edit"), ui_kit::Button::Enabled(there)).clicked() {
                    open_sketch = Some(anchor.sketch);
                }
                let (mut op, mut flip) = (c.opacity, c.flip);
                let mut changed =
                    ui_kit::row(ui, solidcraft_ui_text::tr_label("Opacity"), |ui| ui_kit::slider(ui, &mut op, 0.0..=1.0, Default::default()))
                        .changed();
                if ui_kit::checkbox_row(ui, "flip", solidcraft_ui_text::tr_label("Flip"), flip) {
                    flip = !flip;
                    changed = true;
                }
                if changed {
                    edit = Some(json!({ "canvas": name, "opacity": op, "flip": flip }));
                }
            } else {
                if ui_kit::checkbox_row(ui, "canvas_follow_frame", tr!("browser.canvas_follow_frame"), false) {
                    follow = Some(true);
                }
                let (mut x, mut y, mut w, mut h, mut ang, mut op, mut flip) =
                    (c.center.x, c.center.y, c.width, c.height(), c.angle.to_degrees(), c.opacity, c.flip);
                let mut changed = false;
                let mut height_changed = false;
                let mut reset_height = false;
                changed |=
                    ui_kit::row(ui, solidcraft_ui_text::tr_label("Center X"), |ui| ui_kit::length_field(ui, &mut x, &units, decimals)).changed();
                changed |=
                    ui_kit::row(ui, solidcraft_ui_text::tr_label("Center Y"), |ui| ui_kit::length_field(ui, &mut y, &units, decimals)).changed();
                changed |= ui_kit::row(ui, solidcraft_ui_text::tr_label("Width"), |ui| ui_kit::length_field(ui, &mut w, &units, decimals)).changed();
                ui_kit::row(ui, solidcraft_ui_text::tr_label("Height"), |ui| {
                    ui.horizontal(|ui| {
                        if ui_kit::length_field(ui, &mut h, &units, decimals).changed() {
                            changed = true;
                            height_changed = true;
                        }
                        if c.height.is_some() && ui_kit::button(ui, solidcraft_ui_text::tr_label("Reset"), ui_kit::Button::Small).clicked() {
                            changed = true;
                            reset_height = true;
                        }
                    });
                });
                changed |= ui_kit::row(ui, solidcraft_ui_text::tr_label("Angle"), |ui| ui_kit::angle_field(ui, &mut ang)).changed();
                changed |= ui_kit::row(ui, solidcraft_ui_text::tr_label("Opacity"), |ui| ui_kit::slider(ui, &mut op, 0.0..=1.0, Default::default()))
                    .changed();
                if ui_kit::checkbox_row(ui, "flip", solidcraft_ui_text::tr_label("Flip"), flip) {
                    flip = !flip;
                    changed = true;
                }
                if changed {
                    let mut p = json!({ "canvas": name, "center": [x, y], "width": w.clamp(0.01, 1e6), "angle": ang, "opacity": op, "flip": flip });
                    if reset_height {
                        p["height"] = Value::Null;
                    } else if height_changed || c.height.is_some() {
                        p["height"] = json!(h.clamp(0.01, 1e6));
                    }
                    edit = Some(p);
                }
            }
        });
    if m.trace && !applying && !closed && action != ui_kit::Action::Cancel && action != ui_kit::Action::Ok {
        update_trace(app, ctx, &mut m, &c);
    }
    if let Some(p) = edit {
        m.start.follow_undo(&app.session.undo);
        if app.run("canvas.edit", p).is_ok() {
            // One undo step for the whole edit.
            m.start.fold(&mut app.session.undo);
        }
    }
    match follow {
        Some(true) => {
            if let Err(e) = app.run("canvas.frame_sketch", json!({ "canvas": c.id })) {
                app.set_status(e, true);
            }
        }
        Some(false) => {
            if let Err(e) = app.run("canvas.edit", json!({ "canvas": c.id, "anchor": null })) {
                app.set_status(e, true);
            }
        }
        None => {}
    }
    if let Some(sketch) = open_sketch {
        app.tree.canvas_panel = None;
        app.edit_sketch(sketch);
        return;
    }
    if action == ui_kit::Action::Ok && m.trace {
        if !m.picked_both {
            app.set_status(hint_text(&m), false);
            app.tree.canvas_panel = Some(m);
            return;
        }
        let params = trace_params(&mut m, c.id);
        #[cfg(not(target_arch = "wasm32"))]
        if app.apply_off_thread.is_some() || m.trace_state.resolution > PreparedTrace::DEFAULT_RESOLUTION {
            if let Err(error) = begin_tracing(app, ctx, &m, params) {
                app.set_status(error, true);
            }
            ctx.request_repaint();
            app.tree.canvas_panel = Some(m);
            return;
        }
        #[cfg(target_arch = "wasm32")]
        {
            // The synchronous trace allocates its own image buffers. Drop the shared preview
            // cache first so the two sets do not coexist. The panel retains its picks.
            let mut cache = m.trace_state.preview.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            *cache = TracePreview::default();
        }
        match app.run("canvas.to_sketch", params) {
            Ok(_) => app.tree.canvas_panel = None,
            Err(e) => {
                app.set_status(e, true);
                app.tree.canvas_panel = Some(m);
            }
        }
        return;
    }
    if action == ui_kit::Action::Ok {
        let (id, p) = if m.straighten {
            ("canvas.straighten", json!({ "canvas": c.id, "a": m.a, "b": m.b, "angle": m.target_angle() }))
        } else {
            ("canvas.calibrate", json!({ "canvas": c.id, "a": m.a, "b": m.b, "distance": m.distance }))
        };
        if app.run(id, p).is_ok() {
            app.tree.canvas_panel = None;
        }
        return;
    }
    app.tree.canvas_panel = if closed || action == ui_kit::Action::Cancel { None } else { Some(m) };
}

/// Screen positions of the direct Edit Canvas grips: centre/move, four corner/scale grips,
/// rotation above the top edge, opacity below the bottom edge, both flip buttons, and four
/// edge-midpoint stretch grips. Empty for locked or anchored canvases.
fn edit_handles(c: &solidcraft_engine::doc::canvas::Canvas, plane: &Plane, proj: &Proj) -> Vec<(crate::browser::CanvasGripKind, Pos2)> {
    use crate::browser::CanvasGripKind;
    if c.locked || c.anchor.is_some() {
        return Vec::new();
    }
    let [bl, br, tr, tl] = c.corners();
    let top = (tl + tr) * 0.5;
    let bottom = (bl + br) * 0.5;
    let outward = top - c.center;
    let rotation = top + outward * 0.25;
    let along = (tr - tl) * 0.12;
    let flip_h = rotation - along;
    let flip_v = rotation + along;
    let opacity = (bl - outward * 0.25) + (br - bl) * c.opacity.clamp(0.0, 1.0);
    [
        (CanvasGripKind::Move, c.center),
        (CanvasGripKind::Scale, bl),
        (CanvasGripKind::Scale, br),
        (CanvasGripKind::Scale, tr),
        (CanvasGripKind::Scale, tl),
        (CanvasGripKind::Rotate, rotation),
        (CanvasGripKind::Opacity, opacity),
        (CanvasGripKind::FlipH, flip_h),
        (CanvasGripKind::FlipV, flip_v),
        (CanvasGripKind::StretchX, (br + tr) * 0.5),
        (CanvasGripKind::StretchX, (bl + tl) * 0.5),
        (CanvasGripKind::StretchY, top),
        (CanvasGripKind::StretchY, bottom),
    ]
    .into_iter()
    .filter_map(|(kind, point)| proj.to_screen(plane.to_world(point)).map(|screen| (kind, screen)))
    .collect()
}

/// Whether a calibration marker or Edit Canvas grip owns the pointer.
pub(crate) fn owns_pointer(app: &SolveApp, proj: &Proj, screen: Pos2) -> bool {
    if app.tool.is_some() {
        return false;
    }
    let Some(panel) = app.tree.canvas_panel.as_ref() else { return false };
    let doc = &app.session.doc;
    let Some(c) = doc.canvases.iter().find(|c| c.id == panel.canvas) else { return false };
    if panel.dragging.is_some() || (panel.edit_drag.is_some() && !c.locked && c.anchor.is_none()) {
        return true;
    }
    let (vals, _) = doc.param_values();
    let Ok(plane) = doc.canvas_plane(&vals, c, &app.session.model.state()) else { return false };
    if panel.picks_points() {
        [panel.a, panel.b]
            .into_iter()
            .any(|point| proj.to_screen(plane.to_world(Vec2::new(point[0], point[1]))).is_some_and(|p| (p - screen).length_sq() <= 144.0))
    } else if !panel.trace {
        grip_at(c, &plane, proj, screen).is_some()
    } else {
        false
    }
}

/// A ray this close to the canvas plane (|cos| of its angle to the normal, about 3°) meets it
/// far from where the pointer seems to be, so a drag ignores that move rather than jump.
const GRAZING: f64 = 0.05;

/// Where the pointer's ray meets the canvas plane, in the plane's coordinates; none when the
/// plane is seen (nearly) edge-on.
fn plane_point(plane: &Plane, proj: &Proj, screen: Pos2) -> Option<Vec2> {
    let (origin, direction) = proj.ray(screen);
    let arr = |v: solidcraft_kernel::api::Vec3| [v.x, v.y, v.z];
    let cosine = solidcraft_kernel::direction_cosine(arr(direction), arr(plane.normal()))?;
    if cosine.abs() < GRAZING {
        return None;
    }
    plane.intersect_ray(origin, direction).map(|world| plane.to_local(world))
}

/// The Edit Canvas grip under the pointer: the nearest grip within 12 px, else the move grip
/// anywhere on the image itself, so the image is grabbed where it is pressed. None on a locked
/// or anchored canvas, which shows no grips and leaves the pointer to the view.
fn grip_at(c: &Canvas, plane: &Plane, proj: &Proj, screen: Pos2) -> Option<crate::browser::CanvasGripKind> {
    if c.locked || c.anchor.is_some() {
        return None;
    }
    edit_handles(c, plane, proj)
        .into_iter()
        .filter_map(|(kind, marker)| {
            let d2 = (marker - screen).length_sq();
            (d2 <= 144.0).then_some((d2, kind))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, kind)| kind)
        .or_else(|| plane_point(plane, proj, screen).filter(|p| on_image(c.corners(), *p, 0.0)).map(|_| crate::browser::CanvasGripKind::Move))
}

/// Whether Edit Canvas shows its grips, so the image takes a press and shows a move cursor: the
/// card is open with no tool, calibration or trace running.
pub(crate) fn grips_shown(app: &SolveApp) -> bool {
    app.tool.is_none() && app.tree.canvas_panel.as_ref().is_some_and(|p| !p.picks_points() && !p.trace)
}

/// The cursor over the canvas while Edit Canvas is open: a move cursor over the image and its
/// move grip.
pub(crate) fn cursor(app: &SolveApp, proj: &Proj, screen: Pos2) -> Option<egui::CursorIcon> {
    let panel = app.tree.canvas_panel.as_ref().filter(|_| grips_shown(app))?;
    if let Some(drag) = &panel.edit_drag {
        return (drag.kind == crate::browser::CanvasGripKind::Move).then_some(egui::CursorIcon::Move);
    }
    let doc = &app.session.doc;
    let c = doc.canvases.iter().find(|c| c.id == panel.canvas)?;
    let (vals, _) = doc.param_values();
    let plane = doc.canvas_plane(&vals, c, &app.session.model.state()).ok()?;
    (grip_at(c, &plane, proj, screen)? == crate::browser::CanvasGripKind::Move).then_some(egui::CursorIcon::Move)
}

/// Esc while an Edit Canvas grip is held puts the canvas back as it was before the press and
/// leaves no undo or redo step behind. Returns whether a drag was cancelled.
pub(crate) fn cancel_drag(app: &mut SolveApp) -> bool {
    let Some(mut panel) = app.tree.canvas_panel.clone() else { return false };
    let Some(drag) = panel.edit_drag.take() else { return false };
    // The drag folds its edits into one step, which holds the design from before the press:
    // undoing it puts that back. The redo steps from before the press come back too. A step that
    // is no longer on top (an Undo during the drag took it back) is left alone, and so is
    // whatever is under it.
    if drag_step_on_top(&app.session.undo, &drag) && app.run("edit.undo", json!({})).is_ok() {
        app.session.redo = drag.redo;
    }
    panel.start = crate::undo_merge::GestureStart::of(&app.session.undo);
    app.tree.canvas_panel = Some(panel);
    // This Esc has cancelled something: the Edit Canvas card stays open (`panel`).
    app.esc_handled = true;
    true
}

/// Start or continue dragging a calibration marker or direct-edit grip.
pub(crate) fn drag(app: &mut SolveApp, proj: &Proj, screen: Option<Pos2>, pressed: bool, down: bool) -> bool {
    if app.tool.is_some() {
        return false;
    }
    let Some(mut panel) = app.tree.canvas_panel.clone() else { return false };
    if panel.trace {
        return false;
    }
    if !down {
        // A move and the release in one frame: the image ends where the button was let go.
        if panel.dragging.is_none() && panel.edit_drag.is_some() && screen.is_some() {
            drag(app, proj, screen, false, true);
            let Some(after) = app.tree.canvas_panel.clone() else { return true };
            panel = after;
        }
        let owned = panel.dragging.take().is_some() || panel.edit_drag.take().is_some();
        if owned {
            panel.start = crate::undo_merge::GestureStart::of(&app.session.undo);
        }
        app.tree.canvas_panel = Some(panel);
        return owned;
    }
    let doc = &app.session.doc;
    let Some(c) = doc.canvases.iter().find(|c| c.id == panel.canvas).cloned() else { return false };
    let (vals, _) = doc.param_values();
    let Ok(plane) = doc.canvas_plane(&vals, &c, &app.session.model.state()) else { return false };
    let Some(screen) = screen else { return panel.dragging.is_some() || panel.edit_drag.is_some() };

    if panel.picks_points() {
        if pressed && panel.dragging.is_none() {
            panel.dragging = [panel.a, panel.b]
                .into_iter()
                .enumerate()
                .filter_map(|(i, point)| {
                    let marker = proj.to_screen(plane.to_world(Vec2::new(point[0], point[1])))?;
                    Some(((marker - screen).length_sq(), i as u8))
                })
                .filter(|(d2, _)| *d2 <= 144.0)
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, i)| i);
        }
        let Some(index) = panel.dragging else { return false };
        let (origin, direction) = proj.ray(screen);
        if let Some(world) = plane.intersect_ray(origin, direction) {
            let local = plane.to_local(world);
            if on_image(c.corners(), local, PICK_MARGIN) {
                let point = [local.x, local.y];
                if index == 0 {
                    panel.a = point;
                } else {
                    panel.b = point;
                }
                panel.next = 1 - index;
            }
        }
        app.tree.canvas_panel = Some(panel);
        return true;
    }

    if c.locked || c.anchor.is_some() {
        if panel.edit_drag.take().is_some() {
            app.tree.canvas_panel = Some(panel);
        }
        return false;
    }

    use crate::browser::CanvasGripKind;
    // A plane seen (nearly) edge-on ignores this move instead of jumping far away.
    let Some(local) = plane_point(&plane, proj, screen) else { return panel.edit_drag.is_some() };
    if pressed && panel.edit_drag.is_none() {
        let kind = grip_at(&c, &plane, proj, screen);
        if let Some(kind) = kind {
            if matches!(kind, CanvasGripKind::FlipH | CanvasGripKind::FlipV) {
                let mut params = json!({"canvas": c.id, "flip": !c.flip});
                if kind == CanvasGripKind::FlipV {
                    params["angle"] = json!(c.angle.to_degrees() + 180.0);
                }
                panel.edit_drag = Some(crate::browser::CanvasEditDrag {
                    kind,
                    start: app.session.doc.clone(),
                    step: None,
                    redo: app.session.redo.clone(),
                    pointer: [local.x, local.y],
                    center: [c.center.x, c.center.y],
                    width: c.width,
                    height: c.height(),
                    angle: c.angle,
                });
                app.tree.canvas_panel = Some(panel);
                let ok = app.run("canvas.edit", params).is_ok();
                mark_stepped(app, ok);
                return true;
            }
            panel.edit_drag = Some(crate::browser::CanvasEditDrag {
                kind,
                start: app.session.doc.clone(),
                step: None,
                redo: app.session.redo.clone(),
                pointer: [local.x, local.y],
                center: [c.center.x, c.center.y],
                width: c.width,
                height: c.height(),
                angle: c.angle,
            });
        }
    }
    let Some(drag) = panel.edit_drag.as_ref() else { return false };
    if drag.step.is_some() && !drag_step_on_top(&app.session.undo, drag) {
        // The drag's step is gone from the top (an Undo during the drag took it back): the drag
        // ends, so the rest of it never edits inside the step of the edit made before it.
        panel.edit_drag = None;
        panel.start = crate::undo_merge::GestureStart::of(&app.session.undo);
        app.tree.canvas_panel = Some(panel);
        return true;
    }
    let start = Vec2::new(drag.pointer[0], drag.pointer[1]);
    let centre = Vec2::new(drag.center[0], drag.center[1]);
    let mut params = json!({"canvas": c.id});
    match drag.kind {
        CanvasGripKind::Move => {
            let next = centre + (local - start);
            params["center"] = json!([next.x, next.y]);
        }
        CanvasGripKind::Scale => {
            let before = start.dist(centre);
            let after = local.dist(centre);
            if before > 1e-9 && after.is_finite() {
                params["width"] = json!((drag.width * after / before).clamp(1e-6, 1e7));
                if c.height.is_some() {
                    params["height"] = json!((drag.height * after / before).clamp(1e-6, 1e7));
                }
            }
        }
        CanvasGripKind::Rotate => {
            if let Some(turn) = solidcraft_kernel::affine::counterclockwise_sweep(centre, start, local) {
                let signed = if turn > std::f64::consts::PI { turn - std::f64::consts::TAU } else { turn };
                params["angle"] = json!((drag.angle + signed).to_degrees());
            }
        }
        CanvasGripKind::Opacity => {
            let (sin, cos) = cad_geom::det::sin_cos(drag.angle);
            let sign = if c.flip { -1.0 } else { 1.0 };
            let along = solidcraft_kernel::affine::distance_along(
                [drag.center[0], drag.center[1], 0.0],
                [cos * sign, sin * sign, 0.0],
                [local.x, local.y, 0.0],
            );
            params["opacity"] = json!((along / drag.width + 0.5).clamp(0.0, 1.0));
        }
        CanvasGripKind::FlipH | CanvasGripKind::FlipV => return true,
        CanvasGripKind::StretchX => {
            let (sin, cos) = cad_geom::det::sin_cos(drag.angle);
            let origin = [drag.center[0], drag.center[1], 0.0];
            let axis = [cos, sin, 0.0];
            let before = solidcraft_kernel::affine::distance_along(origin, axis, [drag.pointer[0], drag.pointer[1], 0.0]).abs();
            let after = solidcraft_kernel::affine::distance_along(origin, axis, [local.x, local.y, 0.0]).abs();
            if before > 1e-9 && after.is_finite() {
                params["width"] = json!((drag.width * after / before).clamp(1e-6, 1e7));
                if c.height.is_none() {
                    params["height"] = json!(drag.height.clamp(1e-6, 1e7));
                }
            }
        }
        CanvasGripKind::StretchY => {
            let (sin, cos) = cad_geom::det::sin_cos(drag.angle);
            let origin = [drag.center[0], drag.center[1], 0.0];
            let axis = [-sin, cos, 0.0];
            let before = solidcraft_kernel::affine::distance_along(origin, axis, [drag.pointer[0], drag.pointer[1], 0.0]).abs();
            let after = solidcraft_kernel::affine::distance_along(origin, axis, [local.x, local.y, 0.0]).abs();
            if before > 1e-9 && after.is_finite() {
                params["height"] = json!((drag.height * after / before).clamp(1e-6, 1e7));
            }
        }
    }
    // The drag's own step comes off before this frame's edit and replaces the step the edit
    // makes, so the whole drag stays one undo step. A full history keeps its length, and a long
    // drag evicts none of the older steps: only its first edit does, like any new step.
    let held = if drag_step_on_top(&app.session.undo, drag) { app.session.undo.pop() } else { None };
    app.tree.canvas_panel = Some(panel);
    let before = app.session.doc.clone();
    let ok = app.run("canvas.edit", params).is_ok();
    match held {
        Some(step) => {
            if ok && !Arc::ptr_eq(&app.session.doc, &before) && newest_step_holds(&app.session.undo, &before) {
                app.session.undo.pop();
            }
            app.session.undo.push(step);
        }
        None => mark_stepped(app, ok),
    }
    true
}

/// Whether the newest undo step holds `doc`.
fn newest_step_holds(undo: &[solidcraft_engine::Snapshot], doc: &Arc<solidcraft_engine::doc::Document>) -> bool {
    undo.last().is_some_and(|step| Arc::ptr_eq(&step.doc, doc))
}

/// Whether the drag's one undo step is the newest one, so undoing it puts back the design from
/// before the press. Found by the history's length as well as the design: an earlier edit that
/// left the design as it was holds the same design.
fn drag_step_on_top(undo: &[solidcraft_engine::Snapshot], drag: &crate::browser::CanvasEditDrag) -> bool {
    drag.step == Some(undo.len()) && newest_step_holds(undo, &drag.start)
}

/// After a drag's edit (`ok` when it ran): the drag has its undo step once an edit changed the
/// design and saved the design from before the press as the newest step.
fn mark_stepped(app: &mut SolveApp, ok: bool) {
    let Some(drag) = app.tree.canvas_panel.as_mut().and_then(|p| p.edit_drag.as_mut()) else { return };
    if ok && drag.step.is_none() && !Arc::ptr_eq(&app.session.doc, &drag.start) && newest_step_holds(&app.session.undo, &drag.start) {
        drag.step = Some(app.session.undo.len());
    }
}

/// The most regions one trace takes: the most points `canvas.to_sketch` accepts in `at`.
const MAX_TRACE_POINTS: usize = 64;

fn sync_trace_regions(panel: &mut crate::browser::CanvasPanel) {
    panel.trace_state.tolerances.resize(panel.points.len(), finite_tolerance(panel.tolerance));
    panel.trace_state.active =
        if panel.points.is_empty() { None } else { Some(panel.trace_state.active.unwrap_or(panel.points.len() - 1).min(panel.points.len() - 1)) };
}

fn finite_tolerance(value: f64) -> f64 {
    if value.is_finite() { value.clamp(0.0, 100.0) } else { 20.0 }
}

fn store_shared_tolerance(panel: &mut crate::browser::CanvasPanel) {
    panel.tolerance = finite_tolerance(panel.tolerance);
    panel.trace_state.tolerances.fill(panel.tolerance);
}

fn added_tolerance(panel: &crate::browser::CanvasPanel) -> f64 {
    if panel.trace_state.independent_tolerances && !panel.points.is_empty() { 20.0 } else { finite_tolerance(panel.tolerance) }
}

fn load_active_tolerance(panel: &mut crate::browser::CanvasPanel) {
    if panel.trace_state.independent_tolerances {
        let state = &panel.trace_state;
        panel.tolerance = state.active.and_then(|i| state.tolerances.get(i)).copied().map_or(20.0, finite_tolerance);
    }
}

fn store_tolerance(panel: &mut crate::browser::CanvasPanel) {
    if !panel.trace_state.independent_tolerances {
        store_shared_tolerance(panel);
        return;
    }
    panel.tolerance = finite_tolerance(panel.tolerance);
    let state = &mut panel.trace_state;
    if let Some(value) = state.active.and_then(|i| state.tolerances.get_mut(i)) {
        *value = panel.tolerance;
    }
}

fn trace_params(panel: &mut crate::browser::CanvasPanel, canvas: ObjectId) -> Value {
    sync_trace_regions(panel);
    store_tolerance(panel);
    let regions: Vec<_> =
        panel.points.iter().zip(&panel.trace_state.tolerances).map(|(at, tolerance)| json!({ "at": at, "tolerance": tolerance })).collect();
    let mut params = json!({ "canvas": canvas, "regions": regions, "resolution": panel.trace_state.resolution });
    if panel.trace_state.simple
        && let Some(params) = params.as_object_mut()
    {
        params.insert("shapes".into(), "simple".into());
    }
    params
}

fn activate_region(panel: &mut crate::browser::CanvasPanel, index: usize) {
    store_tolerance(panel);
    if panel.trace_state.tolerances.get(index).is_some() {
        activate(panel, index);
    }
}

fn activate(panel: &mut crate::browser::CanvasPanel, i: usize) {
    reset_wheel(panel);
    if i < panel.points.len() {
        panel.trace_state.focus_revision = panel.trace_state.focus_revision.wrapping_add(1);
        panel.trace_state.active = Some(i);
        load_active_tolerance(panel);
    }
}

fn remove_region(panel: &mut crate::browser::CanvasPanel, i: usize) {
    sync_trace_regions(panel);
    store_tolerance(panel);
    if i >= panel.points.len() {
        return;
    }
    panel.trace_state.picks.clear();
    panel.points.remove(i);
    if i < panel.trace_state.tolerances.len() {
        panel.trace_state.tolerances.remove(i);
    }
    panel.picked_both = !panel.points.is_empty();
    if panel.points.is_empty() {
        panel.trace_state.active = None;
        load_active_tolerance(panel);
    } else {
        let active = panel.trace_state.active.unwrap_or(0);
        activate(panel, if active > i { active - 1 } else { active.min(panel.points.len() - 1) });
    }
}

/// Provisional thresholds from the user's performance indicator: under 100 ms, 100–500 ms,
/// and over 500 ms. This reports measured work; it never changes the tracing resolution.
fn preview_load(ms: f64) -> Option<&'static str> {
    if !ms.is_finite() || ms < 0.0 {
        return None;
    }
    Some(if ms < 100.0 {
        "browser.trace_load_fluid"
    } else if ms <= 500.0 {
        "browser.trace_load_moderate"
    } else {
        "browser.trace_load_heavy"
    })
}

fn preview_indicator(ui: &mut egui::Ui, panel: &crate::browser::CanvasPanel) -> f32 {
    let t = Tokens::get();
    let elapsed = panel.trace_state.preview.lock().ok().and_then(|cache| cache.compute_ms.map(|ms| ms + cache.overlay_ms));
    let state = elapsed.and_then(preview_load);
    let color = match state {
        Some("browser.trace_load_fluid") => t.form_success,
        Some("browser.trace_load_moderate") => t.warning,
        Some("browser.trace_load_heavy") => t.form_error,
        _ => t.form_dim,
    };
    let text = match (state, elapsed) {
        (Some(state), Some(ms)) => {
            crate::tr!("browser.trace_load_measurement", state = solidcraft_ui_text::tr_by_id(state), ms = &format!("{ms:.0}"))
        }
        _ => crate::tr!("browser.trace_load_pending").to_string(),
    };
    let row = ui.horizontal(|ui| {
        let (dot, _) = ui.allocate_exact_size(vec2(t.space_8, t.space_8), egui::Sense::hover());
        ui.painter().circle_filled(dot.center(), t.space_4, color);
        ui_kit::text(ui, &text, ui_kit::Text::Inline);
    });
    solidcraft_ui_registry::publish_rect("trace:performance", row.response.rect);
    row.response.rect.height()
}

fn trace_rows(ui: &mut egui::Ui, panel: &mut crate::browser::CanvasPanel, available_height: f32) -> egui::scroll_area::ScrollAreaOutput<()> {
    let t = Tokens::get();
    let resolutions = [512, 1024, 2048, 4096, PreparedTrace::SOURCE_RESOLUTION];
    let mut resolution = resolutions.iter().position(|r| *r == panel.trace_state.resolution).unwrap_or(0);
    ui_kit::choice_row(
        ui,
        crate::tr!("browser.trace_resolution"),
        "trace_resolution",
        &mut resolution,
        &[
            crate::tr!("browser.trace_resolution_512"),
            crate::tr!("browser.trace_resolution_1024"),
            crate::tr!("browser.trace_resolution_2048"),
            crate::tr!("browser.trace_resolution_4096"),
            crate::tr!("browser.trace_resolution_source"),
        ],
    );
    panel.trace_state.resolution = resolutions.get(resolution).copied().unwrap_or(PreparedTrace::DEFAULT_RESOLUTION);
    let warning = ui
        .scope(|ui| {
            if panel.trace_state.resolution <= 1024 {
                ui.set_invisible();
            }
            ui_kit::text(ui, crate::tr!("browser.trace_resolution_cost"), ui_kit::Text::Note("trace_resolution_cost"))
        })
        .inner;
    let performance_height = preview_indicator(ui, panel);
    let hint = ui_kit::text(ui, &hint_text(panel), ui_kit::Text::Note("trace_hint"));
    let status_height = ["browser.trace_preview_loading", "browser.trace_preview_failed", "browser.trace_computing", "browser.trace_limit"]
        .into_iter()
        .map(|key| {
            ui.painter()
                .layout(solidcraft_ui_text::tr_by_id(key).to_owned(), egui::FontId::proportional(t.font_small), t.form_dim, ui.available_width())
                .size()
                .y
                + t.space_4 * 2.0
        })
        .fold(0.0_f32, f32::max);
    // Reserve room for the three options and the slider.
    let reserved = t.form_header_height
        + t.form_footer_height
        + t.space_24 * 2.0
        + hint.rect.height()
        + status_height
        + performance_height
        + warning.rect.height()
        + t.control_height * 5.0
        + t.form_gap_y * 9.0;
    let list_height = (available_height.min(ui.ctx().content_rect().height()) - reserved).max(t.control_height);
    let colors = region_colors(panel.points.len(), panel.trace_state.active);
    let mut selected = None;
    let mut removed = None;
    let regions = ui
        .scope(|ui| {
            ui.spacing_mut().scroll.floating = false;
            egui::ScrollArea::vertical().id_salt("trace_regions").max_height(list_height).auto_shrink([false, true]).show(ui, |ui| {
                let width = ui.available_width();
                for i in 0..panel.points.len() {
                    ui.push_id(i, |ui| {
                        ui.horizontal(|ui| {
                            ui.set_width(width);
                            let color = colors.get(i).copied().unwrap_or(t.accent);
                            let (rect, _) = ui.allocate_exact_size(vec2(t.space_8, t.space_8), egui::Sense::hover());
                            ui.painter().circle_filled(rect.center(), t.space_4, color);
                            let label = crate::tr!("browser.trace_region", number = &(i + 1).to_string());
                            let style = if panel.trace_state.active == Some(i) { ui_kit::Button::SmallSelected } else { ui_kit::Button::Small };
                            if ui_kit::button(ui, label, style).clicked() {
                                selected = Some(i);
                            }
                            ui_kit::text(ui, &format!("{:.2} %", panel.trace_state.tolerances.get(i).copied().unwrap_or(20.0)), ui_kit::Text::Inline);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let response = ui_kit::button(ui, crate::tr!("browser.trace_remove"), ui_kit::Button::Small);
                                solidcraft_ui_registry::publish_rect(&format!("trace:remove:{i}"), response.rect);
                                if response.clicked() {
                                    removed = Some(i);
                                }
                            });
                        });
                    });
                }
            })
        })
        .inner;
    if let Some(i) = selected {
        activate_region(panel, i);
    }
    if let Some(i) = removed {
        remove_region(panel, i);
    }
    if let Ok(cache) = panel.trace_state.preview.lock() {
        let status = if cache.applying.is_some() {
            Some("browser.trace_computing")
        } else if cache.error {
            Some("browser.trace_preview_failed")
        } else if cache.limit_reached {
            Some("browser.trace_limit")
        } else if cache.running.is_some() || cache.overlay_running.is_some() {
            Some("browser.trace_preview_loading")
        } else {
            None
        };
        // Keep the status row in the layout while idle so preview updates cannot move the slider.
        ui.allocate_ui_with_layout(vec2(ui.available_width(), status_height), egui::Layout::top_down(egui::Align::Min), |ui| {
            if status.is_none() {
                ui.set_invisible();
            }
            let message = status.unwrap_or("browser.trace_preview_loading");
            let text = if message == "browser.trace_limit" {
                solidcraft_ui_text::format(message, &[("max", &MAX_TRACE_POINTS.to_string())])
            } else {
                solidcraft_ui_text::tr_by_id(message).to_string()
            };
            ui_kit::text(ui, &text, ui_kit::Text::Note("trace_preview_status"));
        });
    }
    regions
}

/// The card's next action, including the transient region selection controls.
pub(crate) fn hint_text(panel: &crate::browser::CanvasPanel) -> String {
    hint_text_for_platform(panel, cfg!(target_os = "macos"))
}

fn hint_text_for_platform(panel: &crate::browser::CanvasPanel, mac: bool) -> String {
    if panel.trace {
        let modifier = ui_kit::chord_label_for_platform("Ctrl", mac);
        let shift = ui_kit::chord_label_for_platform("Shift", mac);
        return solidcraft_ui_text::format(
            if panel.picked_both { "browser.trace_regions_hint" } else { "browser.trace_empty_hint" },
            &[("modifier", modifier.as_str()), ("shift", shift.as_str())],
        );
    }
    solidcraft_ui_text::tr_by_id(hint(panel)).to_string()
}

/// The message id of the card's hint (and the status line) for what the user does next.
pub(crate) fn hint(panel: &crate::browser::CanvasPanel) -> &'static str {
    if panel.trace {
        return if panel.picked_both { "browser.trace_picked" } else { "browser.trace_click" };
    }
    match (panel.straighten, panel.next, panel.picked_both) {
        (true, 0, true) => "browser.straighten_choose",
        (true, 0, false) => "browser.straighten_click_a",
        (true, _, _) => "browser.straighten_click_b",
        (false, 0, _) => "browser.calibrate_click_a",
        (false, _, _) => "browser.calibrate_click_b",
    }
}

fn canvas_point(app: &SolveApp, c: &Canvas, proj: &Proj, screen: Pos2, trace: bool) -> Option<(Plane, [f64; 2])> {
    let doc = &app.session.doc;
    let (vals, _) = doc.param_values();
    let state = app.session.model.state();
    // An anchored canvas shows, and is traced, in its anchor sketch's plane through the anchor's
    // frame: a trace click is read there, as `canvas.to_sketch` reads its point.
    let anchored = c.anchor.as_ref().filter(|_| trace).and_then(|a| {
        let frame = doc.canvas_anchor_frame(c, a, &state).ok()?;
        Some((state.sketch(a.sketch)?.plane, frame))
    });
    let (plane, corners) = match anchored {
        Some(found) => found,
        None => {
            let plane = doc.canvas_plane(&vals, c, &state).ok()?;
            (plane, c.corners())
        }
    };
    let (origin, direction) = proj.ray(screen);
    let world = plane.intersect_ray(origin, direction)?;
    let local = plane.to_local(world);
    let on_canvas = if trace {
        TracePlacement::new(c, trace_frame(app, c), c.shown_pixels().map(|v| v as usize)).pixel(local).is_some()
    } else {
        on_image(corners, local, PICK_MARGIN)
    };
    if !on_canvas {
        return None;
    }
    Some((plane, [local.x, local.y]))
}

/// In seconds per normalised notch: slower movement stays at one hundredth.
const FINE_WHEEL_INTERVAL: f64 = 0.35;

fn reset_wheel(panel: &mut crate::browser::CanvasPanel) {
    panel.trace_state.wheel_remainder = 0.0;
    panel.trace_state.wheel_last = None;
}

fn wheel_gain(previous: Option<(f64, f64)>, notches: f64, now: f64) -> f64 {
    let Some((last, direction)) = previous else { return 1.0 };
    let elapsed = now - last;
    if !now.is_finite() || !notches.is_finite() || notches == 0.0 || elapsed <= 0.0 || elapsed >= FINE_WHEEL_INTERVAL || direction != notches.signum()
    {
        return 1.0;
    }
    let rate = FINE_WHEEL_INTERVAL * notches.abs() / elapsed;
    (rate * rate).clamp(1.0, 500.0)
}

fn accelerated_tolerance(panel: &mut crate::browser::CanvasPanel, notches: f64, now: f64) {
    if !notches.is_finite() || !now.is_finite() || notches == 0.0 {
        return;
    }
    let previous = panel.trace_state.wheel_last;
    let gain = wheel_gain(previous, notches, now);
    if previous.is_none_or(|(last, direction)| now <= last || now - last >= FINE_WHEEL_INTERVAL || direction != notches.signum()) {
        panel.trace_state.wheel_remainder = 0.0;
    }
    panel.trace_state.wheel_last = Some((now, notches.signum()));
    step_tolerance(panel, notches * gain);
}

/// The image owns this modifier wheel; other wheels retain normal navigation.
pub(crate) fn tolerance_wheel(app: &mut SolveApp, ui: &egui::Ui, rect: egui::Rect, response: &egui::Response) {
    if !app.preferences.trace_tolerance_wheel {
        if let Some(panel) = app.tree.canvas_panel.as_mut() {
            reset_wheel(panel);
        }
        return;
    }
    let platform = crate::tool_modifiers::Platform::of(ui.ctx());
    let matches = |modifiers| {
        crate::tool_modifiers::resolve(
            &[crate::tool_modifiers::Scope::CanvasTrace],
            None,
            crate::tool_modifiers::Held::new(modifiers, platform),
            crate::tool_modifiers::Trigger::Live,
        )
        .contains(crate::tool_modifiers::ModAction::TraceTolerance)
    };
    let (now, held) = ui.input(|input| (input.time, matches(input.modifiers)));
    if let Some(panel) = app.tree.canvas_panel.as_mut()
        && (!held || panel.trace_state.wheel_last.is_some_and(|(last, _)| !now.is_finite() || now < last || now - last >= FINE_WHEEL_INTERVAL))
    {
        reset_wheel(panel);
    }
    let pending = crate::navigation::modifier_wheel_pending(ui.ctx(), matches);
    if !pending && app.tree.canvas_panel.as_ref().is_none_or(|p| p.trace_state.wheel_last.is_none()) {
        return;
    }
    let owns_image = (|| {
        if !ui.is_enabled() {
            return None;
        }
        let panel = app.tree.canvas_panel.as_ref().filter(|p| p.trace && p.trace_state.active.is_some())?;
        let point = ui.ctx().pointer_hover_pos().filter(|p| {
            rect.contains(*p)
                && response.contains_pointer()
                && !crate::shell::covered(app, *p)
                && ui.ctx().widget_hits_at(*p).drag.is_some_and(|widget| widget.id == response.id)
        })?;
        let canvas = app.session.doc.canvases.iter().find(|c| c.id == panel.canvas && c.visible && c.opacity > 0.0)?;
        if app.session.folder_hidden(crate::browser::CANVASES) {
            return None;
        }
        canvas_point(app, canvas, &crate::viewport::projection(app, rect), point, true)
    })()
    .is_some();
    if !owns_image {
        if let Some(panel) = app.tree.canvas_panel.as_mut() {
            reset_wheel(panel);
        }
        return;
    }
    if !pending {
        return;
    }
    let notches = crate::navigation::modifier_wheel(ui.ctx(), rect.height(), matches);
    // egui keeps a smoothed tail after this frame's raw events are consumed.
    // The shared camera path already supports ignoring that tail until idle.
    app.viewport.wheel_zoom_raw_until_idle = true;
    let Some(panel) = app.tree.canvas_panel.as_mut() else { return };
    if tracing(panel) || !panel.trace_state.picks.is_empty() {
        reset_wheel(panel);
        return;
    }
    accelerated_tolerance(panel, notches, now);
    if !held {
        reset_wheel(panel);
    }
    ui.ctx().request_repaint();
}

fn step_tolerance(panel: &mut crate::browser::CanvasPanel, notches: f64) {
    if !notches.is_finite() {
        return;
    }
    let Some(index) = panel.trace_state.active else { return };
    let Some(tolerance) = panel.trace_state.tolerances.get_mut(index) else { return };
    panel.trace_state.wheel_remainder += notches.clamp(-10000.0, 10000.0);
    let rounded = panel.trace_state.wheel_remainder.round();
    if (panel.trace_state.wheel_remainder - rounded).abs() < 1e-9 {
        panel.trace_state.wheel_remainder = rounded;
    }
    let steps = panel.trace_state.wheel_remainder.trunc();
    panel.trace_state.wheel_remainder -= steps;
    if steps != 0.0 {
        let base = finite_tolerance(panel.tolerance);
        *tolerance = (base + steps / 100.0).clamp(0.0, 100.0);
        panel.tolerance = *tolerance;
        store_tolerance(panel);
    }
}

/// A viewport click while Calibrate is open: set Point A or B on the image (#9108).
pub(crate) fn click(app: &mut SolveApp, proj: &Proj, screen: Pos2, add: bool, allow_toggle: bool) -> bool {
    if app.tool.is_some() {
        return false;
    }
    let Some(mut panel) = app.tree.canvas_panel.clone() else {
        return false;
    };
    if tracing(&panel) {
        return true;
    }
    if !panel.picks_points() && !panel.trace {
        return false;
    }
    let doc = &app.session.doc;
    let Some(c) = doc.canvases.iter().find(|c| c.id == panel.canvas).cloned() else {
        return false;
    };
    let Some((plane, point)) = canvas_point(app, &c, proj, screen, panel.trace) else { return false };
    if panel.trace {
        sync_trace_regions(&mut panel);
        store_tolerance(&mut panel);
        if add {
            if panel.trace_state.picks.len() >= MAX_TRACE_POINTS {
                app.set_status(tr!("browser.trace_preview_loading"), false);
                return true;
            }
            // An exact marker hit disambiguates overlapping masks without stealing nearby picks.
            let marker = panel.points.iter().enumerate().find_map(|(index, point)| {
                let position = proj.to_screen(plane.to_world(Vec2::new(point[0], point[1])))?;
                (position.distance_sq(screen) < 0.25).then_some((index, *point))
            });
            panel.trace_state.next_pick = panel.trace_state.next_pick.wrapping_add(1);
            panel.trace_state.picks.push(TracePick {
                point: marker.map_or(point, |(_, point)| point),
                toggle: allow_toggle,
                target: marker.map(|(index, _)| index),
                serial: panel.trace_state.next_pick,
                source: preview_key(&c, trace_frame(app, &c), &[], panel.trace_state.resolution),
                focus_revision: panel.trace_state.focus_revision,
            });
        } else {
            panel.trace_state.picks.clear();
            panel.trace_state.confirmed.clear();
            panel.points = vec![point];
            panel.trace_state.tolerances = vec![panel.tolerance];
            activate(&mut panel, 0);
            panel.a = point;
            panel.picked_both = true;
        }
    } else if panel.next == 0 {
        panel.a = point;
        panel.next = 1;
        panel.picked_both = false;
    } else {
        panel.b = point;
        panel.next = 0;
        panel.picked_both = true;
    }
    app.set_status(hint_text(&panel), false);
    app.tree.canvas_panel = Some(panel);
    true
}

/// Markers for the two calibration or straightening points on the image. Straighten also draws
/// the line A–B; while it waits for Point B, the line follows the pointer from Point A (#11989).
pub(crate) fn paint_marks(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    let Some(panel) = app.tree.canvas_panel.as_ref() else { return };
    let doc = &app.session.doc;
    let Some(c) = doc.canvases.iter().find(|c| c.id == panel.canvas) else { return };
    let (vals, _) = doc.param_values();
    let state = app.session.model.state();
    let anchored_plane = c.anchor.as_ref().filter(|_| panel.trace).and_then(|a| state.sketch(a.sketch).map(|sk| sk.plane));
    let Ok(plane) = anchored_plane.map(Ok).unwrap_or_else(|| doc.canvas_plane(&vals, c, &state)) else {
        return;
    };
    let t = Tokens::get();
    if !panel.picks_points() && !panel.trace {
        use crate::browser::CanvasGripKind;
        if c.locked || c.anchor.is_some() {
            return;
        }
        let screens = c.corners().map(|point| proj.to_screen(plane.to_world(point)));
        if let [Some(bl), Some(br), Some(tr), Some(tl)] = screens {
            let outline = Stroke::new(1.5, t.sel_edge);
            painter.line_segment([bl, br], outline);
            painter.line_segment([br, tr], outline);
            painter.line_segment([tr, tl], outline);
            painter.line_segment([tl, bl], outline);
            for point in [bl, br, tr, tl] {
                painter.rect_filled(egui::Rect::from_center_size(point, vec2(9.0, 9.0)), 1.0, t.manipulator);
            }
        }
        for (kind, point) in edit_handles(c, &plane, proj) {
            match kind {
                CanvasGripKind::Move => {
                    painter.circle_stroke(point, 8.0, Stroke::new(2.0, t.manipulator));
                    painter.line_segment([point - vec2(6.0, 0.0), point + vec2(6.0, 0.0)], Stroke::new(1.5, t.manipulator));
                    painter.line_segment([point - vec2(0.0, 6.0), point + vec2(0.0, 6.0)], Stroke::new(1.5, t.manipulator));
                }
                CanvasGripKind::Scale => {}
                CanvasGripKind::Rotate => {
                    painter.circle_stroke(point, 7.0, Stroke::new(2.0, t.accent));
                    painter.text(point + vec2(10.0, -8.0), egui::Align2::LEFT_BOTTOM, "↻", egui::FontId::proportional(t.font_body), t.accent);
                }
                CanvasGripKind::Opacity => {
                    painter.circle_filled(point, 6.0, t.accent);
                    painter.text(
                        point + vec2(9.0, 10.0),
                        egui::Align2::LEFT_TOP,
                        format!("{:.0}%", c.opacity * 100.0),
                        egui::FontId::proportional(t.font_body),
                        t.text,
                    );
                }
                CanvasGripKind::FlipH | CanvasGripKind::FlipV => {
                    painter.circle_filled(point, 9.0, t.manipulator);
                    painter.circle_stroke(point, 9.0, Stroke::new(1.5, t.text));
                    painter.text(
                        point,
                        egui::Align2::CENTER_CENTER,
                        if kind == CanvasGripKind::FlipH { "↔" } else { "↕" },
                        egui::FontId::proportional(t.font_body),
                        t.text,
                    );
                }
                CanvasGripKind::StretchX | CanvasGripKind::StretchY => {
                    painter.rect_filled(egui::Rect::from_center_size(point, vec2(7.0, 7.0)), 1.0, t.sel_edge);
                }
            }
        }
        return;
    }
    if panel.straighten {
        let a = proj.to_screen(plane.to_world(Vec2::new(panel.a[0], panel.a[1])));
        let b = if panel.next == 1 {
            // The pointer, when it is over the view.
            painter.ctx().pointer_hover_pos().filter(|p| painter.clip_rect().contains(*p))
        } else {
            proj.to_screen(plane.to_world(Vec2::new(panel.b[0], panel.b[1])))
        };
        if let (Some(a), Some(b)) = (a, b) {
            painter.line_segment([a, b], Stroke::new(1.5, t.accent));
        }
    } else if !panel.trace {
        let screens = [panel.a, panel.b].map(|point| proj.to_screen(plane.to_world(Vec2::new(point[0], point[1]))));
        if let [Some(a), Some(b)] = screens {
            painter.line_segment([a, b], Stroke::new(1.5, t.sel_edge));
            let measured = Vec2::new(panel.a[0], panel.a[1]).dist(Vec2::new(panel.b[0], panel.b[1]));
            if measured.is_finite() && measured > 1e-9 {
                painter.text(
                    a + (b - a) * 0.5 + vec2(0.0, -10.0),
                    egui::Align2::CENTER_BOTTOM,
                    crate::canvas::format_len(doc, measured),
                    egui::FontId::proportional(t.font_body),
                    t.text,
                );
            }
        }
    }
    if panel.trace {
        // Numbers identify selections even where their masks overlap.
        for (i, point) in panel.points.iter().enumerate() {
            let Some(screen) = proj.to_screen(plane.to_world(Vec2::new(point[0], point[1]))) else {
                continue;
            };
            let last = panel.trace_state.active == Some(i);
            let stroke = Stroke::new(if last { 2.0 } else { 1.5 }, if last { t.accent } else { t.sel_edge });
            painter.circle_stroke(screen, 7.0, stroke);
            painter.circle_filled(screen, 2.5, if last { t.accent } else { t.sel_vertex });
            painter.text(
                screen + vec2(10.0, -10.0),
                egui::Align2::LEFT_BOTTOM,
                (i + 1).to_string(),
                egui::FontId::proportional(t.font_body),
                if last { t.accent } else { t.text },
            );
        }
        return;
    }
    for (i, point) in [panel.a, panel.b].into_iter().enumerate() {
        let Some(screen) = proj.to_screen(plane.to_world(Vec2::new(point[0], point[1]))) else {
            continue;
        };
        let active = panel.next as usize == i;
        painter.circle_stroke(screen, 7.0, Stroke::new(if active { 2.0 } else { 1.5 }, if active { t.accent } else { t.sel_edge }));
        painter.circle_filled(screen, 2.5, if active { t.accent } else { t.sel_vertex });
        let label = if i == 0 { "A" } else { "B" };
        painter.text(
            screen + vec2(10.0, -10.0),
            egui::Align2::LEFT_BOTTOM,
            label,
            egui::FontId::proportional(t.font_body),
            if active { t.accent } else { t.text },
        );
    }
}

/// How far past the image's edges a calibration or trace pick still counts as on it, as a
/// fraction of each side. Grabbing the image to move it takes its exact bounds.
const PICK_MARGIN: f64 = 0.05;

/// Whether `p` lies on the image, or within `margin` (a fraction of each side) past its edges.
fn on_image([bl, br, _, tl]: [Vec2; 4], p: Vec2, margin: f64) -> bool {
    let (u, v) = (br - bl, tl - bl);
    let (uu, vv) = (u.dot(u), v.dot(v));
    if !(uu > 1e-18 && vv > 1e-18) {
        return true;
    }
    let w = p - bl;
    let (s, t) = (w.dot(u) / uu, w.dot(v) / vv);
    let range = -margin..=1.0 + margin;
    range.contains(&s) && range.contains(&t)
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    use serde_json::json;
    use solidcraft_engine::geom::prelude::*;

    use super::ObjectId;

    fn canvas(h: &mut crate::scenario::Harness) -> ObjectId {
        let mut image = image::RgbaImage::from_pixel(400, 200, image::Rgba([255, 255, 255, 255]));
        for (cx, cy, color) in [(100, 100, [200, 0, 0, 255]), (300, 100, [0, 0, 200, 255]), (200, 50, [0, 200, 0, 255])] {
            for y in cy - 10..=cy + 10 {
                for x in cx - 10..=cx + 10 {
                    image.put_pixel(x, y, image::Rgba(color));
                }
            }
        }
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let data = crate::scenario::image_file(png.get_ref());
        ObjectId::from_json(&h.app.run("canvas.insert", json!({"path": data, "plane": "XY", "width": 80})).unwrap()["canvas"]).unwrap()
    }

    #[test]
    fn trace_preview_updates_keep_the_following_controls_in_place() {
        let h = crate::scenario::Harness::new();
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, ObjectId::numbered(1));
        panel.points = vec![[1.0, 1.0]];
        panel.trace_state.tolerances = vec![20.0];
        super::activate(&mut panel, 0);
        let mut positions = Vec::new();
        for running in [false, true, false, true, false] {
            let (_sender, receiver) = std::sync::mpsc::channel();
            panel.trace_state.preview.lock().unwrap().running = running.then_some((1, 1, receiver));
            h.ctx
                .run_ui(Default::default(), |ui| {
                    ui.set_width(320.0);
                    super::trace_rows(ui, &mut panel, 700.0);
                    positions.push(ui.next_widget_position());
                })
                .drop_without_applying_deltas();
        }
        assert!(positions.windows(2).all(|pair| pair[0] == pair[1]), "preview status moved the controls: {positions:?}");
    }

    #[test]
    fn trace_list_grows_then_scrolls_without_widening_or_staggering_actions() {
        let h = crate::scenario::Harness::new();
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, ObjectId::numbered(1));
        let mut heights = Vec::new();
        for count in [3, 4, 5, 20] {
            panel.points = vec![[1.0, 1.0]; count];
            panel.trace_state.tolerances = vec![20.0; count];
            super::activate(&mut panel, count - 1);
            let mut size = None;
            h.ctx
                .run_ui(Default::default(), |ui| {
                    ui.set_width(320.0);
                    let list = super::trace_rows(ui, &mut panel, 700.0);
                    // ScrollAreaOutput reports the pre-shrink viewport; measure the actual occupied UI as well.
                    size = Some((ui.min_rect().width(), ui.min_rect().height(), list.inner_rect.height(), list.content_size.y));
                })
                .drop_without_applying_deltas();
            let (width, height, viewport_height, content) = size.unwrap();
            assert!(width <= 320.5, "{count} regions widened the panel to {width}");
            let first = crate::scenario::rect_of("trace:remove:0").unwrap();
            for i in 1..count {
                let button = crate::scenario::rect_of(&format!("trace:remove:{i}")).unwrap();
                assert!((button.right() - first.right()).abs() < 0.5, "region {i} has a staggered action");
            }
            if count <= 5 {
                assert!(content <= viewport_height + 0.5, "{count} regions should fit without scrolling");
            } else {
                assert!(content > viewport_height, "20 regions must scroll within the workspace");
            }
            heights.push(height);
        }
        assert!(heights[0] < heights[1] && heights[1] < heights[2] && heights[2] < heights[3], "occupied heights: {heights:?}");
    }

    #[test]
    fn display_texture_fits_the_device_without_dropping_a_selected_source_pixel() {
        let color = egui::Color32::from_rgba_unmultiplied(1, 2, 3, 255);
        let mut pixels = vec![0; 8 * 4];
        pixels[7] = 1;
        pixels[3 * 8] = 1;
        let pixels = std::sync::Arc::new(pixels);
        let mask = super::RegionMask { seed: [7, 0], tolerance: 0.0, pixels: pixels.clone() };
        let overlay = super::make_overlay((1, Some(0), vec![color], 4), [8, 4], vec![mask]);
        assert_eq!(overlay.size, [4, 2]);
        assert_eq!(&overlay.rgba[3 * 4..3 * 4 + 4], &color.to_srgba_unmultiplied());
        assert_eq!(&overlay.rgba[4 * 4..4 * 4 + 4], &color.to_srgba_unmultiplied());
        assert_eq!(pixels.len(), 32, "the full selection mask must be retained");
        assert_eq!(pixels.iter().filter(|pixel| **pixel != 0).count(), 2);
    }

    #[test]
    fn measured_preview_load_obeys_the_provisional_thresholds() {
        for (ms, expected) in [
            (0.0, "browser.trace_load_fluid"),
            (99.9, "browser.trace_load_fluid"),
            (100.0, "browser.trace_load_moderate"),
            (500.0, "browser.trace_load_moderate"),
            (500.1, "browser.trace_load_heavy"),
        ] {
            assert_eq!(super::preview_load(ms), Some(expected));
        }
        for ms in [-1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(super::preview_load(ms), None);
        }
    }

    #[test]
    fn performance_indicator_changes_do_not_resize_the_trace_card() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "fr".into();
        let _language = h.app.prepare_text(&h.ctx);
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, ObjectId::NIL);
        panel.points = vec![[0.0, 0.0]; 5];
        panel.trace_state.tolerances = vec![20.0; 5];
        let mut baseline: Option<egui::Rect> = None;
        for elapsed in [None, Some(3.0), Some(250.0), Some(9999.0)] {
            panel.trace_state.preview.lock().unwrap().compute_ms = elapsed;
            let mut measured = None;
            h.ctx
                .run_ui(Default::default(), |ui| {
                    ui.set_width(320.0);
                    super::trace_rows(ui, &mut panel, 700.0);
                    measured = Some(ui.min_rect());
                })
                .drop_without_applying_deltas();
            let rect = measured.unwrap();
            assert!(rect.width() <= 320.5);
            if let Some(previous) = baseline {
                assert!((previous.height() - rect.height()).abs() < 0.5);
            }
            baseline = Some(rect);
        }
    }

    #[test]
    fn resolution_changes_invalidate_preview_keys_and_prepared_images() {
        let mut h = crate::scenario::Harness::new();
        let c = colored_canvas(&mut h);
        let image = std::sync::Arc::new(super::PreparedTrace::new(c.bytes(), c.orientation).unwrap());
        let regions = vec![([-20.0, 0.0], 20.0)];
        assert_ne!(super::preview_key(&c, None, &regions, 512), super::preview_key(&c, None, &regions, 1024));
        let result = super::compute_trace(c, None, regions, Some(image.clone()), vec![], vec![], 1024);
        let prepared = result.prepared.unwrap();
        assert_eq!(prepared.resolution(), 1024);
        assert!(!std::sync::Arc::ptr_eq(&image, &prepared));
    }

    fn computed_trace(h: &crate::scenario::Harness, c: &solidcraft_engine::doc::canvas::Canvas) -> solidcraft_engine::ComputedCommands {
        h.app
            .session
            .scratch_as_shown()
            .compute_commands(&[("canvas.to_sketch".into(), json!({"canvas": c.id, "at": [-20, 0], "tolerance": 0, "resolution": 1024}))], None)
            .unwrap()
    }

    #[test]
    fn completed_trace_is_adopted_once_and_remains_one_undo_step() {
        let mut h = crate::scenario::Harness::new();
        let c = colored_canvas(&mut h);
        let panel = crate::browser::CanvasPanel::trace(&h.app, c.id);
        let prepared = computed_trace(&h, &c);
        let before = h.app.session.doc.features.len();
        let undo = h.app.session.undo.len();
        let (tx, rx) = std::sync::mpsc::channel();
        panel.trace_state.preview.lock().unwrap().applying = Some(rx);
        tx.send(Ok(prepared)).unwrap();
        super::poll_tracing(&mut h.app, &panel).unwrap().unwrap();
        assert_eq!(h.app.session.doc.features.len(), before + 1);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        assert!(super::poll_tracing(&mut h.app, &panel).is_none());
    }

    #[test]
    fn a_trace_computed_before_a_persons_edit_does_not_replace_it() {
        let mut h = crate::scenario::Harness::new();
        let c = colored_canvas(&mut h);
        let panel = crate::browser::CanvasPanel::trace(&h.app, c.id);
        let prepared = computed_trace(&h, &c);
        h.app.run("canvas.edit", json!({"canvas": c.id, "center": [7, 9]})).unwrap();
        let doc = h.app.session.doc.clone();
        let undo = h.app.session.undo.len();
        let (tx, rx) = std::sync::mpsc::channel();
        panel.trace_state.preview.lock().unwrap().applying = Some(rx);
        tx.send(Ok(prepared)).unwrap();
        assert!(super::poll_tracing(&mut h.app, &panel).unwrap().is_err());
        assert_eq!(h.app.session.doc, doc);
        assert_eq!(h.app.session.undo.len(), undo);
    }

    #[test]
    fn pending_trace_keeps_its_picks_and_cancel_drops_the_result_receiver() {
        let mut h = crate::scenario::Harness::new();
        let c = colored_canvas(&mut h);
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, c.id);
        panel.points = vec![[-20.0, 0.0]];
        panel.trace_state.tolerances = vec![20.0];
        let (tx, rx) = std::sync::mpsc::channel();
        panel.trace_state.preview.lock().unwrap().applying = Some(rx);
        h.app.tree.canvas_panel = Some(panel);
        let proj = crate::viewport::projection(&h.app, egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0)));
        assert!(super::click(&mut h.app, &proj, egui::pos2(400.0, 300.0), true, false));
        assert_eq!(h.app.tree.canvas_panel.as_ref().unwrap().points.len(), 1);
        h.app.tree.canvas_panel = None;
        assert!(tx.send(Err("cancelled".into())).is_err());
    }

    fn colored_canvas(h: &mut crate::scenario::Harness) -> solidcraft_engine::doc::canvas::Canvas {
        let mut image = image::RgbaImage::from_pixel(80, 40, image::Rgba([255, 255, 255, 255]));
        for y in 10..30 {
            for x in 10..35 {
                image.put_pixel(x, y, image::Rgba([200, 0, 0, 255]));
            }
            for x in 35..45 {
                image.put_pixel(x, y, image::Rgba([230, 30, 30, 255]));
            }
            for x in 55..70 {
                image.put_pixel(x, y, image::Rgba([0, 0, 200, 255]));
            }
        }
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        h.app.run("canvas.insert", json!({"path": crate::scenario::image_file(png.get_ref()), "width": 80})).unwrap();
        h.app.session.doc.canvases.last().unwrap().clone()
    }

    #[test]
    fn preview_reuses_other_masks_and_active_region_wins_overlaps_in_both_render_paths() {
        let mut h = crate::scenario::Harness::new();
        let c = colored_canvas(&mut h);
        let prepared = std::sync::Arc::new(super::PreparedTrace::new(c.bytes(), c.orientation).unwrap());
        let placement = super::TracePlacement::new(&c, None, prepared.dimensions());
        let p = placement.point(super::Vec2::new(20.0, 20.0));
        let q = placement.point(super::Vec2::new(60.0, 20.0));
        let regions = vec![([p.x, p.y], 0.0), ([q.x, q.y], 0.0), ([p.x, p.y], 15.0)];
        let first =
            super::compute_trace(c.clone(), None, regions.clone(), Some(prepared.clone()), vec![], vec![], super::PreparedTrace::DEFAULT_RESOLUTION);
        let mut changed = regions.clone();
        changed[0].1 = 15.0;
        let second =
            super::compute_trace(c.clone(), None, changed, Some(prepared), first.masks.clone(), vec![], super::PreparedTrace::DEFAULT_RESOLUTION);
        assert!(std::sync::Arc::ptr_eq(&first.masks[1].pixels, &second.masks[1].pixels));
        assert_eq!(first.masks[0].pixels.iter().filter(|v| **v != 0).count(), 25 * 20);
        assert_eq!(second.masks[0].pixels.iter().filter(|v| **v != 0).count(), 35 * 20);
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, c.id);
        panel.trace_state.resolution = super::PreparedTrace::DEFAULT_RESOLUTION;
        panel.points = regions.iter().map(|r| r.0).collect();
        panel.trace_state.tolerances = regions.iter().map(|r| r.1).collect();
        super::activate(&mut panel, 0);
        {
            let mut cache = panel.trace_state.preview.lock().unwrap();
            cache.applied = Some(super::preview_key(&c, None, &regions, super::PreparedTrace::DEFAULT_RESOLUTION));
            cache.applied_layout = Some(super::preview_key(
                &c,
                None,
                &regions.iter().map(|(p, _)| (*p, 0.0)).collect::<Vec<_>>(),
                super::PreparedTrace::DEFAULT_RESOLUTION,
            ));
            cache.prepared = first.prepared;
            cache.source = Some(first.source);
            cache.masks = first.masks;
        }
        h.app.tree.canvas_panel = Some(panel);
        let overlay = super::trace_overlay(&h.app, c.id).unwrap();
        let expected = super::region_colors(3, Some(0))[0].to_srgba_unmultiplied();
        let index = (20 * 80 + 20) * 4;
        assert_eq!(&overlay.rgba[index..index + 4], &expected);
        let images = crate::ref_images::gpu_images(&h.app);
        assert_eq!(images.len(), 2);
        assert_eq!(images[0].corners, images[1].corners);
        assert_eq!(images[1].rgba, overlay.rgba);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let proj = crate::viewport::projection(&h.app, rect);
        let mut output = h.ctx.run_ui(Default::default(), |ui| {
            crate::ref_images::show(&h.app, ui, ui.painter(), &proj);
        });
        output.textures_delta.clear();
        assert!(output.shapes.iter().filter(|s| matches!(s.shape, egui::Shape::Mesh(_))).count() >= 2);
        // A changed selection cannot be painted with the old masks, even before the next poll.
        h.app.tree.canvas_panel.as_mut().unwrap().points.remove(0);
        assert!(super::trace_overlay(&h.app, c.id).is_none());
    }

    #[test]
    fn preview_overlay_follows_each_visible_component_occurrence() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("component.create", json!({"name": "Picture"})).unwrap();
        let c = colored_canvas(&mut h);
        let panel_resolution = super::PreparedTrace::DEFAULT_RESOLUTION;
        let prepared = super::PreparedTrace::new(c.bytes(), c.orientation).unwrap();
        let placement = super::TracePlacement::new(&c, None, prepared.dimensions());
        let p = placement.point(super::Vec2::new(20.0, 20.0));
        let regions = vec![([p.x, p.y], 20.0)];
        let result =
            super::compute_trace(c.clone(), None, regions.clone(), Some(std::sync::Arc::new(prepared)), vec![], vec![[p.x, p.y]], panel_resolution);
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, c.id);
        panel.trace_state.resolution = panel_resolution;
        panel.points = vec![[p.x, p.y]];
        panel.trace_state.tolerances = vec![20.0];
        panel.trace_state.active = Some(0);
        {
            let mut cache = panel.trace_state.preview.lock().unwrap();
            cache.applied = Some(super::selection_key(&panel, &c, None, &regions));
            cache.applied_layout = Some(super::selection_key(&panel, &c, None, &[([p.x, p.y], 0.0)]));
            cache.source = Some(result.source);
            cache.prepared = result.prepared;
            cache.masks = result.masks;
        }
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        let copied = h.app.run("occurrence.copy", json!({"component": "Picture", "translate": [100, 0, 0]})).unwrap();
        h.app.tree.canvas_panel = Some(panel);
        let images = crate::ref_images::gpu_images(&h.app);
        assert_eq!(images.len(), 4, "each occurrence needs its picture followed by its overlay");
        for pair in images.as_chunks::<2>().0 {
            assert_eq!(pair[0].id, crate::ref_images::gpu_key(c.id));
            assert_eq!(pair[1].id, u64::MAX);
            assert_eq!(pair[0].corners, pair[1].corners);
        }
        assert!((images[2].corners[0][0] - images[0].corners[0][0] - 100.0).abs() < 1e-3);
        h.app.run("browser.visibility", json!({"visible": false, "paths": [[copied["occurrence"]]]})).unwrap();
        let visible = crate::ref_images::gpu_images(&h.app);
        assert_eq!(visible.len(), 2, "hiding an occurrence also hides its overlay");
        assert_eq!(visible[0].corners, visible[1].corners);
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn completed_old_tolerance_is_not_mistaken_for_the_current_request() {
        let mut h = crate::scenario::Harness::new();
        let c = colored_canvas(&mut h);
        let prepared = super::PreparedTrace::new(c.bytes(), c.orientation).unwrap();
        let placement = super::TracePlacement::new(&c, None, prepared.dimensions());
        let p = placement.point(super::Vec2::new(20.0, 20.0));
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, c.id);
        panel.trace_state.resolution = super::PreparedTrace::DEFAULT_RESOLUTION;
        panel.points = vec![[p.x, p.y]];
        panel.trace_state.tolerances = vec![0.0];
        let current = vec![([p.x, p.y], 0.0)];
        let old = vec![([p.x, p.y], 15.0)];
        let current_key = super::preview_key(&c, None, &current, super::PreparedTrace::DEFAULT_RESOLUTION);
        let old_key = super::preview_key(&c, None, &old, super::PreparedTrace::DEFAULT_RESOLUTION);
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(super::compute_trace(c.clone(), None, old, None, vec![], vec![], super::PreparedTrace::DEFAULT_RESOLUTION)).unwrap();
        {
            let mut cache = panel.trace_state.preview.lock().unwrap();
            cache.applied = Some(current_key);
            cache.running = Some((old_key, current_key, rx));
        }
        super::update_trace(&h.app, &h.ctx, &mut panel, &c);
        let cache = panel.trace_state.preview.lock().unwrap();
        assert_eq!(cache.applied, Some(old_key));
        assert_eq!(cache.running.as_ref().unwrap().0, current_key, "returning the slider must schedule the current value again");
    }

    /// An image that follows a sketch's frame offers to edit that sketch.
    #[test]
    fn an_anchored_canvas_opens_its_sketch_from_the_panel() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "en".into();
        h.app.home.open = false;
        let id = canvas(&mut h);
        h.app.run("canvas.frame_sketch", json!({ "canvas": id })).unwrap();
        h.app.run("sketch.finish", json!({})).ok();
        let sketch = h.app.session.doc.canvases[0].anchor.as_ref().unwrap().sketch;
        h.app.tree.canvas_panel = Some(crate::browser::CanvasPanel::new(&h.app, id, false));
        h.frames(3);
        h.step(&json!({"widget": "Edit Sketch"})).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.active_sketch, Some(sketch));
        assert!(h.app.tree.canvas_panel.is_none());
    }

    /// An image whose frame sketch is deleted says so, in the Browser, its menu and its card (#24357).
    #[test]
    fn a_canvas_whose_sketch_is_deleted_says_so() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "en".into();
        h.app.home.open = false;
        let id = canvas(&mut h);
        h.app.run("canvas.frame_sketch", json!({ "canvas": id })).unwrap();
        h.app.run("sketch.finish", json!({})).ok();
        let sketch = h.app.session.doc.canvases[0].anchor.as_ref().unwrap().sketch;
        let lost = |h: &crate::scenario::Harness| super::lost_frame(&h.app.session.doc, &h.app.session.doc.canvases[0]);
        assert_eq!(lost(&h), None);
        h.app.run("timeline.delete", json!({ "features": [sketch] })).unwrap();
        let why = lost(&h).expect("the frame sketch is gone");
        assert!(why.contains("was deleted"), "{why}");
        let menu = crate::browser::canvas_items(&h.app, id);
        assert!(format!("{menu:?}").contains("was deleted"), "{menu:?}");
        h.app.tree.canvas_panel = Some(crate::browser::CanvasPanel::new(&h.app, id, false));
        h.frames(4);
        assert!(h.widget(&why).is_some(), "the card says why");
        // Setting the image free ends the warning.
        h.step(&json!({"widget": "Follow a frame in the sketch"})).unwrap();
        h.frames(3);
        assert_eq!(lost(&h), None);
        assert!(h.app.session.doc.canvases[0].anchor.is_none());
    }

    /// Deleting a sketch an image follows asks first and names the image, from the Features list and
    /// from the selection (#24348). A sketch no image follows goes at once.
    #[test]
    fn deleting_a_sketch_a_canvas_follows_asks_first() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "en".into();
        h.app.home.open = false;
        let id = canvas(&mut h);
        h.app.run("canvas.frame_sketch", json!({ "canvas": id })).unwrap();
        let c = &h.app.session.doc.canvases[0];
        let (sketch, name) = (c.anchor.as_ref().unwrap().sketch, c.name.clone());
        let kept = |h: &crate::scenario::Harness| h.app.session.doc.feature(sketch).is_some();

        crate::timeline::delete_features(&mut h.app, vec![sketch]);
        h.frames(3);
        let Some(crate::dialogs::Kind::ConfirmDelete { with, fail, canvases, .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else {
            panic!("the Features list asks before it deletes the sketch");
        };
        assert_eq!((with.len(), fail.len(), canvases.as_slice()), (0, 0, &[name.clone()][..]));
        assert!(crate::scenario::rect_of("dialog:report:lost_canvases").is_some(), "the card names the image");
        h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
        h.frames(2);
        assert!(kept(&h) && h.app.dialog.is_none(), "Cancel keeps the sketch");

        crate::delete::request(&mut h.app, json!({ "items": [{ "type": "feature", "id": sketch }] }));
        h.frames(3);
        assert_eq!(h.app.menu.confirm.as_ref().map(|p| p.report["lost_canvases"].clone()), Some(json!([name])));
        assert!(crate::delete::confirm(&mut h.app, true));
        assert!(!kept(&h), "Delete takes the sketch");
        assert_eq!(h.app.session.doc.canvases.len(), 1, "the image stays");

        let plain = h.app.run("sketch.create", json!({ "plane": "xy" })).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.finish", json!({})).ok();
        crate::timeline::delete_features(&mut h.app, vec![plain]);
        h.frames(3);
        assert!(h.app.dialog.is_none() && h.app.session.doc.feature(plain).is_none(), "no question for a sketch no image follows");
    }

    /// A flange and an extrude share a sketch an image follows. Deleting both takes the sketch with
    /// the last one, so the card names the image though neither feature alone would (#24348). In
    /// the order that leaves the sketch in the design, nothing is asked.
    #[test]
    fn deleting_the_last_users_of_a_sketch_names_the_canvas_that_follows_it() {
        for (takes_sketch, order) in [(true, ["Copy", "Lip"]), (false, ["Lip", "Copy"])] {
            let mut h = crate::scenario::Harness::new();
            h.app.preferences.language = "en".into();
            h.app.home.open = false;
            let image = canvas(&mut h);
            let mut run = |id: &str, params: serde_json::Value| h.app.run(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
            run("sketch.create", json!({"plane": "XY", "name": "Base"}));
            run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
            run("sketch.finish", json!({}));
            run("sheet.flange", json!({"sketch": "Base"}));
            run("sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 20, "profile_sketch": true, "name": "Lip"}));
            run("solid.extrude", json!({"sketch": "Lip Profile", "distance": 1, "operation": "new_body", "name": "Copy"}));
            let sketch = h.app.session.doc.find_feature("Lip Profile").unwrap().id;
            let points: Vec<_> = h.app.session.doc.sketch(sketch).unwrap().points.iter().map(|p| p.id.clone()).collect();
            let anchor = json!({"sketch": sketch, "bottom_left": points[1], "bottom_right": points[2]});
            h.app.run("canvas.edit", json!({"canvas": image, "anchor": anchor})).unwrap();
            let ids = order.map(|name| h.app.session.doc.find_feature(name).unwrap().id).to_vec();

            crate::timeline::delete_features(&mut h.app, ids);
            h.frames(3);
            let asked = match h.app.dialog.as_ref().map(|d| &d.kind) {
                Some(crate::dialogs::Kind::ConfirmDelete { canvases, .. }) => canvases.len(),
                _ => 0,
            };
            assert_eq!(asked, usize::from(takes_sketch), "{order:?}");
            if takes_sketch {
                h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
                h.frames(2);
            }
            assert!(h.app.session.doc.find_feature("Lip").is_none() && h.app.session.doc.find_feature("Copy").is_none());
            assert_eq!(h.app.session.doc.feature(sketch).is_none(), takes_sketch, "{order:?}");
        }
    }

    /// The card has no scroll bar, so many images, or long names, are cut short in it.
    #[test]
    fn the_delete_question_stays_short_with_many_canvases() {
        crate::i18n::install();
        let names: Vec<String> = (1..=300).map(|n| format!("Scan {n} {}", "long name ".repeat(30))).collect();
        let said = crate::delete::lost_canvases(&names);
        assert!(said.contains("Scan 6 ") && !said.contains("Scan 7 ") && said.contains("294"), "{said}");
        assert!(said.chars().count() < 400, "{said}");
        let few = crate::delete::lost_canvases(&["Front".to_string(), "Side".to_string()]);
        assert!(few.ends_with("Front, Side"), "{few}");
    }

    #[test]
    fn trace_region_asks_for_a_click_then_the_tolerance() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "en".into();
        h.app.home.open = false;
        let id = canvas(&mut h);
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, id);
        assert!(panel.trace && !panel.picks_points() && panel.tolerance == 20.0, "{panel:?}");
        assert_eq!(super::hint(&panel), "browser.trace_click");
        assert!(super::hint_text_for_platform(&panel, true).contains("Cmd+click"));
        assert!(super::hint_text_for_platform(&panel, false).contains("Ctrl+click"));
        panel.picked_both = true;
        assert_eq!(super::hint(&panel), "browser.trace_picked");
        for (mac, modifier) in [(true, "Cmd"), (false, "Ctrl")] {
            let hint = super::hint_text_for_platform(&panel, mac);
            assert!(hint.contains(&format!("{modifier}+click adds or removes a region")), "{hint}");
            assert!(hint.contains("Shift follows the selection settings"), "{hint}");
        }
    }

    #[test]
    fn trace_wheel_changes_only_the_active_region_and_restarts_at_a_fine_step() {
        let h = crate::scenario::Harness::new();
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, ObjectId::numbered(1));
        panel.points = vec![[0.0, 0.0], [1.0, 1.0]];
        panel.trace_state.tolerances = vec![12.0, 27.0];
        panel.trace_state.independent_tolerances = true;
        super::activate(&mut panel, 1);
        super::accelerated_tolerance(&mut panel, 1.0, 1.0);
        super::step_tolerance(&mut panel, 0.75);
        assert!((panel.tolerance - 27.01).abs() < 1e-12);
        assert_eq!(panel.trace_state.tolerances[0], 12.0);
        super::activate_region(&mut panel, 0);
        super::accelerated_tolerance(&mut panel, 1.0, 1.01);
        super::step_tolerance(&mut panel, 0.25);
        assert!((panel.tolerance - 12.01).abs() < 1e-12);
        assert!((panel.trace_state.tolerances[1] - 27.01).abs() < 1e-12);
    }

    #[test]
    fn trace_independent_values_follow_rows_and_command() {
        let h = crate::scenario::Harness::new();
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, ObjectId::numbered(7));
        assert!(!panel.trace_state.independent_tolerances);
        panel.points = vec![[1.0, 2.0], [3.0, 4.0], [5.0, 6.0]];
        super::sync_trace_regions(&mut panel);
        panel.trace_state.independent_tolerances = true;
        panel.tolerance = 35.0;
        super::activate_region(&mut panel, 0);
        assert_eq!(panel.tolerance, 20.0);
        panel.tolerance = 7.0;
        super::activate_region(&mut panel, 1);
        assert_eq!(panel.trace_state.tolerances, vec![7.0, 20.0, 35.0]);
        super::remove_region(&mut panel, 1);
        assert_eq!(panel.tolerance, 35.0);
        let params = super::trace_params(&mut panel, ObjectId::numbered(7));
        assert_eq!(params["regions"], json!([{"at":[1.0,2.0],"tolerance":7.0},{"at":[5.0,6.0],"tolerance":35.0}]));
        assert!(params.get("tolerance").is_none());
        panel.tolerance = f64::NAN;
        super::activate_region(&mut panel, usize::MAX);
        assert_eq!(panel.trace_state.tolerances, vec![7.0, 20.0]);
        super::remove_region(&mut panel, 1);
        assert_eq!(panel.tolerance, 7.0);
        super::remove_region(&mut panel, 0);
        assert!(panel.trace_state.active.is_none());
        assert_eq!(panel.tolerance, 20.0);
    }

    #[test]
    fn trace_independent_additions_and_removal_keep_sibling_values() {
        let mut h = crate::scenario::Harness::new();
        let c = colored_canvas(&mut h);
        let first = trace_point(&c, 20.0, 20.0);
        let second = trace_point(&c, 60.0, 20.0);
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, c.id);
        panel.trace_state.independent_tolerances = true;
        panel.points = vec![first];
        panel.trace_state.tolerances = vec![7.0];
        super::activate(&mut panel, 0);
        pending_pick(&mut panel, &c, second, true);
        h.app.tree.canvas_panel = Some(panel);
        finish_selection(&mut h);
        let panel = h.app.tree.canvas_panel.as_mut().unwrap();
        assert_eq!(panel.trace_state.tolerances, vec![7.0, 20.0]);
        assert_eq!(panel.trace_state.active, Some(1));
        assert_eq!(panel.tolerance, 20.0);
        panel.tolerance = 32.0;
        super::store_tolerance(panel);
        pending_pick(panel, &c, second, true);
        finish_selection(&mut h);
        let panel = h.app.tree.canvas_panel.as_ref().unwrap();
        assert_eq!(panel.points, vec![first]);
        assert_eq!(panel.trace_state.tolerances, vec![7.0]);
        assert_eq!(panel.tolerance, 7.0);
    }

    /// #18423: the switch for lines, arcs and circles is off at first and asks for them once on.
    #[test]
    fn trace_card_asks_for_simple_shapes_when_switched_on() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "en".into();
        h.app.home.open = false;
        let c = colored_canvas(&mut h);
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, c.id);
        panel.points = vec![trace_point(&c, 20.0, 20.0)];
        panel.picked_both = true;
        h.app.tree.canvas_panel = Some(panel);
        h.call("ui.resize", json!({"width": 1280, "height": 720}));
        h.frames(6);
        assert!(super::trace_params(h.app.tree.canvas_panel.as_mut().unwrap(), c.id).get("shapes").is_none());
        h.step(&json!({"click":{"handle":"sketch_palette:toggle:trace_simple"}})).unwrap();
        h.frames(2);
        assert_eq!(super::trace_params(h.app.tree.canvas_panel.as_mut().unwrap(), c.id)["shapes"], json!("simple"));
    }

    #[test]
    fn trace_card_switches_between_shared_and_independent_tolerances() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "en".into();
        h.app.home.open = false;
        let c = colored_canvas(&mut h);
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, c.id);
        panel.points = vec![trace_point(&c, 20.0, 20.0), trace_point(&c, 60.0, 20.0)];
        panel.picked_both = true;
        panel.tolerance = 12.0;
        h.app.tree.canvas_panel = Some(panel);
        h.call("ui.resize", json!({"width": 1280, "height": 720}));
        h.frames(6);
        let toggle = json!({"click":{"handle":"sketch_palette:toggle:trace_independent"}});
        assert!(h.widget("Tolerance").is_some());
        h.step(&toggle).unwrap();
        h.frames(2);
        assert!(h.widget("Tolerance — Region 2").is_some());
        let track = crate::scenario::rect_of("dialog:slider_track:Tolerance — Region 2").unwrap();
        let start = egui::pos2(track.left() + track.width() * 0.12, track.center().y);
        let end = egui::pos2(track.left() + track.width() * 0.65, track.center().y);
        h.frame_with(vec![
            egui::Event::PointerMoved(start),
            egui::Event::PointerButton { pos: start, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() },
        ]);
        h.frame_with(vec![egui::Event::PointerMoved(end)]);
        h.frame_with(vec![egui::Event::PointerButton {
            pos: end,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        }]);
        h.frames(2);
        let edited = h.app.tree.canvas_panel.as_ref().unwrap().tolerance;
        assert!(edited > 50.0);
        h.step(&json!({"widget":"Region 1"})).unwrap();
        h.frames(2);
        let panel = h.app.tree.canvas_panel.as_ref().unwrap();
        assert_eq!(panel.tolerance, 12.0);
        assert_eq!(panel.trace_state.tolerances, vec![12.0, edited]);
        assert!(h.widget("Tolerance — Region 1").is_some());
        h.step(&toggle).unwrap();
        h.frames(2);
        let panel = h.app.tree.canvas_panel.as_ref().unwrap();
        assert_eq!(panel.trace_state.tolerances, vec![12.0, 12.0]);
        assert!(h.widget("Tolerance").is_some());
    }

    #[test]
    fn trace_region_shared_tolerance_survives_row_selection_and_removal() {
        let h = crate::scenario::Harness::new();
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, ObjectId::numbered(7));
        panel.points = vec![[1.0, 2.0], [3.0, 4.0], [5.0, 6.0]];
        panel.picked_both = true;
        super::sync_trace_regions(&mut panel);
        panel.tolerance = 35.0;
        super::store_shared_tolerance(&mut panel);
        assert_eq!(panel.trace_state.tolerances, vec![35.0; 3]);
        super::activate_region(&mut panel, 0);
        assert_eq!(panel.tolerance, 35.0);
        panel.tolerance = 7.0;
        super::activate_region(&mut panel, 1);
        assert_eq!(panel.tolerance, 7.0);
        assert_eq!(panel.trace_state.tolerances, vec![7.0; 3]);
        super::remove_region(&mut panel, 0);
        assert_eq!(panel.points, vec![[3.0, 4.0], [5.0, 6.0]]);
        assert_eq!(panel.trace_state.active, Some(0));
        assert_eq!(panel.trace_state.tolerances, vec![7.0; 2]);
        super::remove_region(&mut panel, 0);
        assert_eq!(panel.tolerance, 7.0);
        super::remove_region(&mut panel, 0);
        assert!(panel.points.is_empty() && panel.trace_state.tolerances.is_empty());
        assert!(!panel.picked_both);
        assert_eq!(panel.trace_state.active, None);
        assert_eq!(panel.tolerance, 7.0);
    }

    #[test]
    fn trace_region_command_carries_the_shared_tolerance_for_every_region() {
        let h = crate::scenario::Harness::new();
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, ObjectId::numbered(7));
        panel.points = vec![[1.0, 2.0], [3.0, 4.0]];
        panel.trace_state.tolerances = vec![8.0, 25.0];
        panel.trace_state.active = Some(1);
        panel.tolerance = 40.0;
        let params = super::trace_params(&mut panel, ObjectId::numbered(7));
        assert_eq!(
            params,
            json!({"canvas":7,"resolution":super::PreparedTrace::DEFAULT_RESOLUTION,"regions":[
                {"at":[1.0,2.0],"tolerance":40.0}, {"at":[3.0,4.0],"tolerance":40.0}
            ]})
        );
        assert!(
            params.get("at").is_none()
                && params.get("tolerance").is_none()
                && params["resolution"].as_u64() == Some(u64::from(super::PreparedTrace::DEFAULT_RESOLUTION))
        );
    }

    #[test]
    fn trace_region_shared_tolerance_clamps_and_ignores_invalid_rows() {
        let h = crate::scenario::Harness::new();
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, ObjectId::numbered(7));
        panel.points = vec![[1.0, 2.0], [3.0, 4.0]];
        super::sync_trace_regions(&mut panel);
        panel.tolerance = f64::NAN;
        super::store_shared_tolerance(&mut panel);
        assert_eq!(panel.tolerance, 20.0);
        super::activate_region(&mut panel, 0);
        panel.tolerance = -2.0;
        super::activate_region(&mut panel, 1);
        assert_eq!(panel.trace_state.tolerances, vec![0.0; 2]);
        panel.tolerance = 101.0;
        super::store_shared_tolerance(&mut panel);
        assert_eq!(panel.tolerance, 100.0);
        assert_eq!(panel.trace_state.tolerances, vec![100.0; 2]);
        super::activate_region(&mut panel, usize::MAX);
        super::remove_region(&mut panel, usize::MAX);
        assert_eq!(panel.trace_state.active, Some(1));
        assert_eq!(panel.points.len(), 2);
    }

    #[test]
    fn trace_region_additions_inherit_the_shared_tolerance_and_plain_click_starts_over() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "en".into();
        h.app.home.open = false;
        let c = colored_canvas(&mut h);
        h.app.tree.canvas_panel = Some(crate::browser::CanvasPanel::trace(&h.app, c.id));
        h.frames(6);
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let c = h.app.session.doc.canvases[0].clone();
        let (vals, _) = h.app.session.doc.param_values();
        let plane = h.app.session.doc.canvas_plane(&vals, &c, &h.app.session.model.state()).unwrap();
        let first = proj.to_screen(plane.to_world(super::Vec2::new(c.center.x - 20.0, c.center.y))).unwrap();
        assert!(super::click(&mut h.app, &proj, first, false, false));
        h.app.tree.canvas_panel.as_mut().unwrap().tolerance = 4.0;
        let second = proj.to_screen(plane.to_world(super::Vec2::new(c.center.x + 20.0, c.center.y))).unwrap();
        assert!(super::click(&mut h.app, &proj, second, true, true));
        finish_selection(&mut h);
        let panel = h.app.tree.canvas_panel.as_ref().unwrap();
        assert_eq!(panel.points.len(), 2);
        assert_eq!(panel.tolerance, 4.0);
        assert_eq!(panel.trace_state.tolerances, vec![4.0; 2]);
        assert_eq!(panel.trace_state.active, Some(1));

        h.app.tree.canvas_panel.as_mut().unwrap().tolerance = 12.0;
        h.frames(2);
        let panel = h.app.tree.canvas_panel.as_ref().unwrap();
        assert_eq!(panel.trace_state.tolerances, vec![12.0; 2]);
        assert!(h.widget("Tolerance").is_some());
        assert!(h.widget("Tolerance — Region 2").is_none());

        assert!(super::click(&mut h.app, &proj, first, false, false));
        let panel = h.app.tree.canvas_panel.as_ref().unwrap();
        assert_eq!(panel.points.len(), 1);
        assert_eq!(panel.trace_state.tolerances, vec![12.0]);
        assert_eq!(panel.trace_state.active, Some(0));
    }

    /// #24826: Add mode is for the model's selection; a plain click in the view on a canvas being
    /// traced still replaces the region picked, as without it.
    #[test]
    fn in_add_mode_a_plain_click_still_replaces_the_trace_region() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "en".into();
        h.app.preferences.selection_click_adds = true;
        h.app.home.open = false;
        let id = canvas(&mut h);
        h.app.tree.canvas_panel = Some(crate::browser::CanvasPanel::trace(&h.app, id));
        h.frames(6);
        let c = h.app.session.doc.canvases[0].clone();
        let (vals, _) = h.app.session.doc.param_values();
        let plane = h.app.session.doc.canvas_plane(&vals, &c, &h.app.session.model.state()).unwrap();
        let world = |x: f64, y: f64| {
            let p = plane.to_world(super::Vec2::new(x, y));
            json!({ "click": { "world": [p.x, p.y, p.z] } })
        };
        let points = |h: &crate::scenario::Harness| h.app.tree.canvas_panel.as_ref().unwrap().points.clone();
        h.step(&world(c.center.x - 20.0, c.center.y)).unwrap();
        finish_selection(&mut h);
        assert_eq!(points(&h).len(), 1);
        h.step(&world(c.center.x + 20.0, c.center.y)).unwrap();
        finish_selection(&mut h);
        let picked = points(&h);
        assert_eq!(picked.len(), 1, "a plain click replaces the region: {picked:?}");
        assert!((picked[0][0] - (c.center.x + 20.0)).abs() < 1e-3, "{picked:?}");
    }

    /// Trace Region: the shared modifier policy toggles or adds; a plain click replaces.
    #[test]
    fn trace_region_ctrl_click_adds_a_region() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "en".into();
        h.app.home.open = false;
        let id = canvas(&mut h);
        h.app.tree.canvas_panel = Some(crate::browser::CanvasPanel::trace(&h.app, id));
        h.frames(6);
        let rect = h.app.viewport.rect.expect("viewport");
        let proj = crate::viewport::projection(&h.app, rect);
        let c = h.app.session.doc.canvases[0].clone();
        let (vals, _) = h.app.session.doc.param_values();
        let plane = h.app.session.doc.canvas_plane(&vals, &c, &h.app.session.model.state()).unwrap();
        let screen = |x: f64, y: f64| proj.to_screen(plane.to_world(super::Vec2::new(x, y))).expect("on screen");
        let points = |h: &crate::scenario::Harness| h.app.tree.canvas_panel.as_ref().unwrap().points.clone();
        let (a, b, d) = ((c.center.x - 20.0, c.center.y), (c.center.x + 20.0, c.center.y), (c.center.x, c.center.y + 10.0));
        assert!(super::click(&mut h.app, &proj, screen(a.0, a.1), false, false));
        finish_selection(&mut h);
        assert_eq!(points(&h).len(), 1);
        // Ctrl+click adds, in the order picked; the card's hint counts them.
        assert!(super::click(&mut h.app, &proj, screen(b.0, b.1), true, true));
        assert!(super::click(&mut h.app, &proj, screen(d.0, d.1), true, true));
        finish_selection(&mut h);
        let picked = points(&h);
        assert_eq!(picked.len(), 3, "{picked:?}");
        assert!((picked[0][0] - a.0).abs() < 1e-3 && (picked[1][0] - b.0).abs() < 1e-3 && (picked[2][1] - d.1).abs() < 1e-3, "{picked:?}");
        // A plain click replaces the picks, including on an existing marker.
        assert!(super::click(&mut h.app, &proj, screen(b.0, b.1), false, false));
        assert_eq!(points(&h).len(), 1);
        assert!(super::click(&mut h.app, &proj, screen(b.0, b.1), true, true));
        finish_selection(&mut h);
        assert!(points(&h).is_empty(), "a repeated Ctrl pick removes the matching row");
        // Hidden and transparent canvases still use the same picking path.
        h.app.session.doc_mut().canvases[0].visible = false;
        assert!(super::click(&mut h.app, &proj, screen(b.0, b.1), false, false));
        h.app.session.doc_mut().canvases[0].visible = true;
        h.app.session.doc_mut().canvases[0].opacity = 0.0;
        assert!(super::click(&mut h.app, &proj, screen(b.0, b.1), true, false));
        finish_selection(&mut h);
        assert_eq!(points(&h).len(), 1, "Shift add-only does not duplicate an existing region");
        assert!(super::click(&mut h.app, &proj, screen(a.0, a.1), true, false));
        finish_selection(&mut h);
        assert_eq!(points(&h).len(), 2, "Shift add-only adds an unselected region");
        assert!(super::click(&mut h.app, &proj, screen(a.0, a.1), false, false));
        assert!(!super::click(&mut h.app, &proj, screen(c.center.x + 500.0, c.center.y), true, false));
        assert_eq!(points(&h).len(), 1);
    }

    #[test]
    fn edit_canvas_is_a_card_whose_close_keeps_the_live_edits() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "en".into();
        h.app.home.open = false;
        let id = canvas(&mut h);
        h.app.tree.canvas_panel = Some(crate::browser::CanvasPanel::new(&h.app, id, false));
        h.frames(4);
        assert!(crate::scenario::handle_at("dialog:close").is_some() && h.widget("Close").is_some());
        assert!(h.widget("Calibrate").is_none(), "editing has no Calibrate action");
        for row in ["dialog:length:Center X", "dialog:angle:Angle", "dialog:slider:Opacity"] {
            assert!(crate::scenario::handle_at(row).is_some(), "{row}");
        }
        h.step(&json!({"widget": "Close"})).unwrap();
        h.frames(2);
        assert!(h.app.tree.canvas_panel.is_none());
        assert_eq!(h.app.session.doc.canvases.len(), 1);
    }

    #[test]
    fn calibrate_runs_the_command_and_cancel_leaves_the_canvas_alone() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let id = canvas(&mut h);
        let width = |h: &crate::scenario::Harness| h.app.session.doc.canvases[0].width;
        h.app.tree.canvas_panel = Some(crate::browser::CanvasPanel::new(&h.app, id, true));
        h.frames(4);
        h.step(&json!({"widget": "Cancel"})).unwrap();
        h.frames(2);
        assert!(h.app.tree.canvas_panel.is_none());
        assert!((width(&h) - 80.0).abs() < 1e-9);
        let mut panel = crate::browser::CanvasPanel::new(&h.app, id, true);
        panel.distance = 40.0;
        h.app.tree.canvas_panel = Some(panel);
        h.frames(4);
        h.step(&json!({"widget": "Calibrate"})).unwrap();
        h.frames(2);
        assert!(h.app.tree.canvas_panel.is_none());
        assert!((width(&h) - 40.0).abs() < 1e-6, "calibrating to half the distance halves the image: {}", width(&h));
    }

    /// Straighten takes two clicks along an edge and turns the image so the edge is
    /// horizontal, vertical or at the typed angle (#11989).
    #[test]
    fn straighten_picks_two_points_and_turns_the_canvas() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "en".into();
        h.app.home.open = false;
        let id = canvas(&mut h);
        h.app.tree.canvas_panel = Some(crate::browser::CanvasPanel::straighten(&h.app, id));
        h.frames(6);
        assert!(h.widget("Straighten").is_some() && h.widget("Calibrate").is_none());
        for target in ["straighten:horizontal", "straighten:vertical", "straighten:angle"] {
            assert!(crate::scenario::handle_at(target).is_some(), "{target}");
        }
        // Two clicks along a line that rises 10 units over 30.
        let rect = h.app.viewport.rect.expect("viewport");
        let proj = crate::viewport::projection(&h.app, rect);
        let c = h.app.session.doc.canvases[0].clone();
        let (vals, _) = h.app.session.doc.param_values();
        let plane = h.app.session.doc.canvas_plane(&vals, &c, &h.app.session.model.state()).unwrap();
        let screen = |x: f64, y: f64| proj.to_screen(plane.to_world(super::Vec2::new(x, y))).expect("on screen");
        let status = |h: &crate::scenario::Harness| h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert!(super::click(&mut h.app, &proj, screen(c.center.x - 15.0, c.center.y - 5.0), false, false));
        assert_eq!(super::hint(h.app.tree.canvas_panel.as_ref().unwrap()), "browser.straighten_click_b");
        assert_eq!(status(&h), crate::i18n::tr_diagnostic(crate::tr!("browser.straighten_click_b")));
        assert!(super::click(&mut h.app, &proj, screen(c.center.x + 15.0, c.center.y + 5.0), false, false));
        // With both points picked, the card and the status line ask for the direction, not Point A.
        assert_eq!(super::hint(h.app.tree.canvas_panel.as_ref().unwrap()), "browser.straighten_choose");
        assert_eq!(status(&h), crate::i18n::tr_diagnostic(solidcraft_ui_text::tr_by_id("browser.straighten_choose")));
        let picked = h.app.tree.canvas_panel.clone().unwrap();
        let rise = (picked.b[1] - picked.a[1]).det_atan2(picked.b[0] - picked.a[0]).to_degrees();
        assert!((rise - 18.43).abs() < 1.0, "{picked:?}");
        // Vertical: the image turns by 90 - rise about Point A, in one undo step.
        let undo = h.app.session.undo.len();
        h.step(&json!({"click": {"handle": "straighten:vertical"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.tree.canvas_panel.as_ref().map(|p| p.direction), Some(1));
        h.step(&json!({"widget": "Straighten"})).unwrap();
        h.frames(2);
        assert!(h.app.tree.canvas_panel.is_none());
        let first = h.app.session.doc.canvases[0].angle.to_degrees();
        assert!((first - (90.0 - rise)).abs() < 1e-6, "{first}");
        assert_eq!(h.app.session.undo.len(), undo + 1);
        // The typed angle is what the command gets.
        let mut panel = crate::browser::CanvasPanel::straighten(&h.app, id);
        (panel.a, panel.b, panel.direction, panel.angle) = ([0.0, 0.0], [10.0, 0.0], 2, 30.0);
        assert_eq!(panel.target_angle(), 30.0);
        h.app.tree.canvas_panel = Some(panel);
        h.frames(4);
        assert!(crate::scenario::handle_at("dialog:angle:Angle").is_some());
        h.step(&json!({"widget": "Straighten"})).unwrap();
        h.frames(2);
        let turned = h.app.session.doc.canvases[0].angle.to_degrees() - first;
        assert!((turned - 30.0).abs() < 1e-6, "{turned}");
    }

    /// Viewport clicks on the image fill Point A then Point B (#9108).
    #[test]
    fn calibrate_picks_two_points_from_viewport_clicks() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let id = canvas(&mut h);
        h.app.tree.canvas_panel = Some(crate::browser::CanvasPanel::new(&h.app, id, true));
        h.frames(6);
        let rect = h.app.viewport.rect.expect("viewport");
        let proj = crate::viewport::projection(&h.app, rect);
        let c = h.app.session.doc.canvases[0].clone();
        let (vals, _) = h.app.session.doc.param_values();
        let plane = h.app.session.doc.canvas_plane(&vals, &c, &h.app.session.model.state()).unwrap();
        let ax = c.center.x - 20.0;
        let bx = c.center.x + 20.0;
        let sa = proj.to_screen(plane.to_world(super::Vec2::new(ax, c.center.y))).expect("point A on screen");
        let sb = proj.to_screen(plane.to_world(super::Vec2::new(bx, c.center.y))).expect("point B on screen");
        assert!(super::click(&mut h.app, &proj, sa, false, false), "first click sets A");
        let panel = h.app.tree.canvas_panel.as_ref().unwrap();
        assert_eq!(panel.next, 1);
        assert!((panel.a[0] - ax).abs() < 0.5, "{:?}", panel.a);
        assert!(super::click(&mut h.app, &proj, sb, false, false), "second click sets B");
        let panel = h.app.tree.canvas_panel.as_ref().unwrap();
        assert_eq!(panel.next, 0);
        assert!((panel.b[0] - bx).abs() < 0.5, "{:?}", panel.b);
        let before = panel.a;
        let miss = plane.to_world(super::Vec2::new(c.center.x + 500.0, c.center.y));
        if let Some(sm) = proj.to_screen(miss) {
            assert!(!super::click(&mut h.app, &proj, sm, false, false));
            assert_eq!(h.app.tree.canvas_panel.as_ref().unwrap().a, before);
        }
    }

    /// Direct viewport manipulation: gizmo handles, corner-scaling, drag, and flip buttons.
    #[test]
    fn edit_canvas_viewport_gizmo_scale_and_flip_handles() {
        use crate::browser::CanvasGripKind;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let id = canvas(&mut h);

        // Open Edit Canvas
        h.app.tree.canvas_panel = Some(crate::browser::CanvasPanel::new(&h.app, id, false));
        h.frames(6);

        let rect = h.app.viewport.rect.expect("viewport");
        let proj = crate::viewport::projection(&h.app, rect);
        let c = h.app.session.doc.canvases[0].clone();
        let (vals, _) = h.app.session.doc.param_values();
        let plane = h.app.session.doc.canvas_plane(&vals, &c, &h.app.session.model.state()).unwrap();

        // 1. Verify all 13 edit handles exist (center, 4 corners, rotate, opacity, 2 flip buttons, 2 side stretch, top & bottom stretch).
        let handles = super::edit_handles(&c, &plane, &proj);
        assert_eq!(handles.len(), 13, "expected 13 edit handles: center, 4 corners, rotate, opacity, flip_h, flip_v, stretch_x x2, stretch_y x2");

        let kinds: Vec<CanvasGripKind> = handles.iter().map(|(k, _)| *k).collect();
        assert_eq!(
            kinds,
            vec![
                CanvasGripKind::Move,
                CanvasGripKind::Scale,
                CanvasGripKind::Scale,
                CanvasGripKind::Scale,
                CanvasGripKind::Scale,
                CanvasGripKind::Rotate,
                CanvasGripKind::Opacity,
                CanvasGripKind::FlipH,
                CanvasGripKind::FlipV,
                CanvasGripKind::StretchX,
                CanvasGripKind::StretchX,
                CanvasGripKind::StretchY,
                CanvasGripKind::StretchY,
            ]
        );

        // Bottom stretch grip and opacity handle must not overlap at default 50% opacity.
        let opacity_screen = handles.iter().find(|(k, _)| *k == CanvasGripKind::Opacity).unwrap().1;
        let bottom_stretch_screen = handles.iter().rev().find(|(k, _)| *k == CanvasGripKind::StretchY).unwrap().1;
        assert!((opacity_screen - bottom_stretch_screen).length() > 1.0, "opacity and bottom stretch handles must be distinct");

        // Pointer ownership over handles
        let center_screen = handles[0].1;
        assert!(super::owns_pointer(&h.app, &proj, center_screen), "pointer over center handle must own pointer");

        // 2. Click Flip Horizontal button
        let flip_h_screen = handles.iter().find(|(k, _)| *k == CanvasGripKind::FlipH).unwrap().1;
        assert!(!h.app.session.doc.canvases[0].flip);
        assert!(super::drag(&mut h.app, &proj, Some(flip_h_screen), true, true));
        assert!(super::drag(&mut h.app, &proj, Some(flip_h_screen), false, false));
        assert!(h.app.session.doc.canvases[0].flip, "horizontal flip handle must toggle flip to true");

        // Recompute handles after flip and click again to flip back
        let c = h.app.session.doc.canvases[0].clone();
        let handles = super::edit_handles(&c, &plane, &proj);
        let flip_h_screen = handles.iter().find(|(k, _)| *k == CanvasGripKind::FlipH).unwrap().1;
        assert!(super::drag(&mut h.app, &proj, Some(flip_h_screen), true, true));
        assert!(super::drag(&mut h.app, &proj, Some(flip_h_screen), false, false));
        assert!(!h.app.session.doc.canvases[0].flip, "second horizontal flip click must toggle flip back to false");

        // 3. Click Flip Vertical button: toggles flip and adds 180 degrees
        let c = h.app.session.doc.canvases[0].clone();
        let handles = super::edit_handles(&c, &plane, &proj);
        let flip_v_screen = handles.iter().find(|(k, _)| *k == CanvasGripKind::FlipV).unwrap().1;
        let orig_angle = h.app.session.doc.canvases[0].angle;
        assert!(super::drag(&mut h.app, &proj, Some(flip_v_screen), true, true));
        let flipped_c = &h.app.session.doc.canvases[0];
        assert!(flipped_c.flip, "vertical flip must toggle flip");
        let angle_diff = (flipped_c.angle - (orig_angle + std::f64::consts::PI)).abs();
        assert!(angle_diff < 1e-6 || (angle_diff - 2.0 * std::f64::consts::PI).abs() < 1e-6, "vertical flip must add 180 degrees");

        // Verify flip ownership is retained through pointer release
        assert!(super::owns_pointer(&h.app, &proj, flip_v_screen), "pointer owned while flip drag active");
        assert!(super::drag(&mut h.app, &proj, Some(flip_v_screen), false, false), "release must be owned");
        assert!(h.app.tree.canvas_panel.as_ref().unwrap().edit_drag.is_none(), "drag cleared on release");
    }

    fn button(at: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }
    }

    fn escape() -> Vec<egui::Event> {
        [true, false]
            .map(|pressed| egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE })
            .to_vec()
    }

    /// A canvas on an angled face: a 45° chamfer across the top front edge of a block.
    fn angled_canvas(h: &mut crate::scenario::Harness) -> ObjectId {
        h.app.run("solid.box", json!({"length": 100, "width": 100, "height": 40, "corner": [0, 0, 0]})).unwrap();
        h.app.run("solid.chamfer", json!({"edges": [[50, 0, 40]], "distance": 30})).unwrap();
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend(400u32.to_be_bytes());
        png.extend(200u32.to_be_bytes());
        png.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        let data = crate::scenario::image_file(&png);
        ObjectId::from_json(&h.app.run("canvas.insert", json!({"path": data, "plane": {"face": [50, 15, 25]}, "width": 30})).unwrap()["canvas"])
            .unwrap()
    }

    /// Opens Edit Canvas on `id` and returns the view, the canvas plane and a press point on the
    /// image away from every grip, with the point a drag from it ends at.
    fn open_edit(h: &mut crate::scenario::Harness, id: ObjectId) -> (crate::viewport::Proj, solidcraft_kernel::api::Plane, egui::Pos2, egui::Pos2) {
        h.app.home.open = false;
        // Look at the canvas from close by, so its image is large on screen.
        let c = h.app.session.doc.canvases.iter().find(|c| c.id == id).unwrap().clone();
        let (vals, _) = h.app.session.doc.param_values();
        let plane = h.app.session.doc.canvas_plane(&vals, &c, &h.app.session.model.state()).unwrap();
        h.app.cam.target = plane.to_world(c.center);
        h.app.cam.distance = c.width * 1.5;
        h.app.tree.canvas_panel = Some(crate::browser::CanvasPanel::new(&h.app, id, false));
        h.frames(6);
        let rect = h.app.viewport.rect.expect("viewport");
        let proj = crate::viewport::projection(&h.app, rect);
        let c = h.app.session.doc.canvases.iter().find(|c| c.id == id).unwrap().clone();
        let (vals, _) = h.app.session.doc.param_values();
        let plane = h.app.session.doc.canvas_plane(&vals, &c, &h.app.session.model.state()).unwrap();
        // The point of the image farthest from every grip.
        let grips = super::edit_handles(&c, &plane, &proj);
        let clear = |p: egui::Pos2| grips.iter().map(|(_, g)| (*g - p).length()).fold(f32::INFINITY, f32::min);
        let a = (1..10)
            .flat_map(|i| (1..10).map(move |j| (f64::from(i) / 10.0 - 0.5, f64::from(j) / 10.0 - 0.5)))
            .filter_map(|(u, v)| proj.to_screen(plane.to_world(c.center + super::Vec2::new(c.width * u, c.height() * v))))
            .max_by(|p, q| clear(*p).total_cmp(&clear(*q)))
            .unwrap();
        assert!(clear(a) > 20.0, "the image is big enough on screen to press away from its grips: {} px", clear(a));
        assert_eq!(
            super::grip_at(&c, &plane, &proj, a),
            Some(crate::browser::CanvasGripKind::Move),
            "the press point is on the image, not on another grip"
        );
        (proj, plane, a, a + egui::vec2(40.0, -25.0))
    }

    fn center(h: &crate::scenario::Harness, id: ObjectId) -> super::Vec2 {
        h.app.session.doc.canvases.iter().find(|c| c.id == id).unwrap().center
    }

    /// Press on the image (not the centre grip), move, release: the canvas moves by the
    /// pointer's travel on its own plane, so the grabbed point stays under the pointer, and the
    /// whole drag is one undo step. On the XY plane and on an angled face.
    #[test]
    fn dragging_the_image_moves_the_canvas_along_its_plane_in_one_undo_step() {
        for angled in [false, true] {
            let mut h = crate::scenario::Harness::new();
            let id = if angled { angled_canvas(&mut h) } else { canvas(&mut h) };
            let (proj, plane, a, b) = open_edit(&mut h, id);
            let before = center(&h, id);
            let depth = h.app.session.undo.len();
            assert!(super::owns_pointer(&h.app, &proj, a), "the image owns the press, not orbit or selection");
            assert_eq!(super::cursor(&h.app, &proj, a), Some(egui::CursorIcon::Move));

            h.frame_with(vec![egui::Event::PointerMoved(a)]);
            h.frame_with(vec![button(a, true)]);
            h.frame_with(vec![egui::Event::PointerMoved(a.lerp(b, 0.5))]);
            h.frame_with(vec![egui::Event::PointerMoved(b)]);
            h.frame_with(vec![button(b, false)]);
            h.frames(2);

            let travel = super::plane_point(&plane, &proj, b).unwrap() - super::plane_point(&plane, &proj, a).unwrap();
            let after = center(&h, id);
            assert!((after - (before + travel)).length() < 1e-6, "angled {angled}: {after:?} != {before:?} + {travel:?}");
            assert!(travel.length() > 1.0, "the drag went somewhere");
            assert_eq!(h.app.session.undo.len(), depth + 1, "angled {angled}: one undo step for the whole drag");
            assert!(h.app.tree.canvas_panel.as_ref().is_some_and(|p| p.edit_drag.is_none()), "released, card still open");

            h.app.run("edit.undo", json!({})).unwrap();
            assert!((center(&h, id) - before).length() < 1e-9, "angled {angled}: one undo restores the centre");
        }
    }

    /// Esc while the image is held puts it back, leaves no undo or redo step, keeps the card open.
    #[test]
    fn escape_during_a_canvas_drag_puts_it_back() {
        let mut h = crate::scenario::Harness::new();
        let id = canvas(&mut h);
        let (_, _, a, b) = open_edit(&mut h, id);
        let before = center(&h, id);
        let (undo, redo) = (h.app.session.undo.len(), h.app.session.redo.len());

        h.frame_with(vec![egui::Event::PointerMoved(a)]);
        h.frame_with(vec![button(a, true)]);
        h.frame_with(vec![egui::Event::PointerMoved(b)]);
        assert!((center(&h, id) - before).length() > 1.0, "the canvas follows the pointer while held");
        h.frame_with(escape());
        assert!((center(&h, id) - before).length() < 1e-9, "Esc restores the centre");
        h.frame_with(vec![egui::Event::PointerMoved(a)]);
        h.frame_with(vec![button(a, false)]);
        h.frames(2);

        assert!((center(&h, id) - before).length() < 1e-9, "moving and releasing after Esc changes nothing");
        assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), (undo, redo), "no undo or redo step left behind");
        assert!(h.app.tree.canvas_panel.is_some(), "Esc cancels the drag, not the Edit Canvas card");
    }

    /// The design each step holds, kept alive so the steps can be compared one by one.
    fn designs(steps: &[solidcraft_engine::Snapshot]) -> Vec<std::sync::Arc<solidcraft_engine::doc::Document>> {
        steps.iter().map(|step| step.doc.clone()).collect()
    }

    fn same(designs: &[std::sync::Arc<solidcraft_engine::doc::Document>], steps: &[solidcraft_engine::Snapshot]) -> bool {
        designs.len() == steps.len() && designs.iter().zip(steps).all(|(doc, step)| std::sync::Arc::ptr_eq(doc, &step.doc))
    }

    /// Press at `a` and move towards `b` in `moves` frames, without letting go.
    fn hold_and_move(h: &mut crate::scenario::Harness, a: egui::Pos2, b: egui::Pos2, moves: u8) {
        h.frame_with(vec![egui::Event::PointerMoved(a)]);
        h.frame_with(vec![button(a, true)]);
        for i in 1..=moves {
            h.frame_with(vec![egui::Event::PointerMoved(a.lerp(b, f32::from(i) / f32::from(moves)))]);
        }
    }

    /// With the undo history at its limit, a drag over several frames still adds one step (only
    /// the oldest step makes room for it), and one undo puts the image back. Esc during a second
    /// drag puts the image back and leaves the undo and redo steps as they were.
    #[test]
    fn a_drag_with_a_full_undo_history_is_one_step_and_esc_still_cancels_it() {
        let mut h = crate::scenario::Harness::new();
        let id = canvas(&mut h);
        for i in 0..210 {
            h.app.run("canvas.edit", json!({"canvas": id, "opacity": 0.2 + f64::from(i) / 1000.0})).unwrap();
        }
        let full = h.app.session.undo.len();
        h.app.run("canvas.edit", json!({"canvas": id, "opacity": 0.5})).unwrap();
        assert_eq!(h.app.session.undo.len(), full, "the history is at its limit");
        let (_, _, a, b) = open_edit(&mut h, id);
        let steps = designs(&h.app.session.undo);
        let pressed = h.app.session.doc.clone();
        let before = center(&h, id);

        hold_and_move(&mut h, a, b, 4);
        h.frame_with(vec![button(b, false)]);
        h.frames(2);
        assert!((center(&h, id) - before).length() > 1.0, "the drag moved the image");
        let undo = &h.app.session.undo;
        assert_eq!(undo.len(), full, "the history stays at its limit");
        assert!(same(&steps[1..], &undo[..full - 1]), "only the oldest step made room for the drag's step");
        assert!(std::sync::Arc::ptr_eq(&undo[full - 1].doc, &pressed), "the drag's one step holds the design from before the press");
        h.app.run("edit.undo", json!({})).unwrap();
        assert!((center(&h, id) - before).length() < 1e-9, "one undo puts the image back");

        let (steps, redo) = (designs(&h.app.session.undo), designs(&h.app.session.redo));
        assert_eq!(redo.len(), 1, "the undone drag waits to be redone");
        hold_and_move(&mut h, a, b, 2);
        assert!((center(&h, id) - before).length() > 1.0, "the second drag moves the image");
        h.frame_with(escape());
        assert!((center(&h, id) - before).length() < 1e-9, "Esc puts the image back");
        h.frame_with(vec![button(b, false)]);
        h.frames(2);
        assert!((center(&h, id) - before).length() < 1e-9, "releasing after Esc changes nothing");
        assert!(same(&steps, &h.app.session.undo), "Esc leaves the undo steps as they were");
        assert!(same(&redo, &h.app.session.redo), "Esc leaves the redo steps as they were");
    }

    /// Esc during a drag gives back the redo steps that were waiting before the press, which the
    /// drag's first edit had cleared.
    #[test]
    fn escape_during_a_canvas_drag_keeps_the_earlier_redo_steps() {
        let mut h = crate::scenario::Harness::new();
        let id = canvas(&mut h);
        let (_, _, a, b) = open_edit(&mut h, id);
        h.app.run("canvas.edit", json!({"canvas": id, "opacity": 0.3})).unwrap();
        h.app.run("edit.undo", json!({})).unwrap();
        let redo = designs(&h.app.session.redo);
        assert_eq!(redo.len(), 1);

        hold_and_move(&mut h, a, b, 2);
        h.frame_with(escape());
        h.frame_with(vec![button(b, false)]);
        h.frames(2);
        assert!(same(&redo, &h.app.session.redo), "the redo step from before the press is back");
        h.app.run("edit.redo", json!({})).unwrap();
        let opacity = h.app.session.doc.canvases.iter().find(|c| c.id == id).unwrap().opacity;
        assert!((opacity - 0.3).abs() < 1e-9, "redo still brings back the opacity: {opacity}");
    }

    /// Undo during an image drag takes the drag back and ends it. The edit before the drag hides
    /// a body, which leaves the design as it was, so its undo step holds the same design as the
    /// drag's: the rest of the drag (more moves and the release, or Esc) must not take that step
    /// for its own. No step is added, and the next undo only shows the body again.
    #[test]
    fn undo_during_a_canvas_drag_leaves_the_edit_before_it_alone() {
        for esc in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [200, 200, 0]})).unwrap();
            let id = canvas(&mut h);
            let (design, shown_before) = (h.app.session.doc.clone(), h.app.session.visibility.clone());
            h.app.run("browser.visibility", json!({"items": ["Body1"], "visible": false})).unwrap();
            assert!(std::sync::Arc::ptr_eq(&design, &h.app.session.doc), "hiding leaves the design as it was");
            assert_ne!(h.app.session.visibility, shown_before, "the body is hidden");
            let (_, _, a, b) = open_edit(&mut h, id);
            let (before, undo) = (center(&h, id), h.app.session.undo.len());

            hold_and_move(&mut h, a, b, 2);
            assert!((center(&h, id) - before).length() > 1.0, "the drag moved the image");
            assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the drag");
            h.app.run("edit.undo", json!({})).unwrap();
            assert!((center(&h, id) - before).length() < 1e-9, "the undo took the drag back");
            // The pointer goes on moving with the button held, then Esc or the release.
            for k in 1..=4 {
                h.frame_with(vec![egui::Event::PointerMoved(b.lerp(a, k as f32 / 8.0))]);
            }
            if esc {
                h.frame_with(escape());
            }
            h.frame_with(vec![button(b.lerp(a, 0.5), false)]);
            h.frames(2);

            assert!((center(&h, id) - before).length() < 1e-9, "esc {esc}: nothing moved the image after the undo");
            assert_eq!(h.app.session.undo.len(), undo, "esc {esc}: no undo step was added after the undo");
            assert!(h.app.tree.canvas_panel.as_ref().is_some_and(|p| p.edit_drag.is_none()), "esc {esc}: the drag ended, card open");
            h.app.run("edit.undo", json!({})).unwrap();
            assert_eq!(h.app.session.visibility, shown_before, "esc {esc}: the next undo shows the body again");
            assert!((center(&h, id) - before).length() < 1e-9, "esc {esc}: and only that: the image stays");
        }
    }

    /// #37132: a drag of the card's Opacity slider is one undo step, also once the undo history is
    /// full and no longer grows.
    #[test]
    fn dragging_the_opacity_slider_is_one_undo_step_with_any_history() {
        for full in [false, true] {
            let mut h = crate::scenario::Harness::new();
            let id = canvas(&mut h);
            if full {
                h.fill_undo_history();
            }
            open_edit(&mut h, id);
            let opacity = |h: &crate::scenario::Harness| h.app.session.doc.canvases.iter().find(|c| c.id == id).unwrap().opacity;
            let before = opacity(&h);
            let last = h.app.session.undo.last().unwrap().doc.clone();
            let bounds = h.output.accesskit_update.as_ref().unwrap().nodes.iter();
            let bounds = bounds.filter(|(_, n)| n.role() == egui::accesskit::Role::Slider).find_map(|(_, n)| n.bounds()).expect("the Opacity slider");
            let at = |t: f64| egui::pos2((bounds.x0 + (bounds.x1 - bounds.x0) * t) as f32, ((bounds.y0 + bounds.y1) / 2.0) as f32);
            h.frame_with(vec![egui::Event::PointerMoved(at(0.8))]);
            h.frame_with(vec![button(at(0.8), true)]);
            for t in [0.7, 0.6, 0.5, 0.4] {
                h.frame_with(vec![egui::Event::PointerMoved(at(t))]);
            }
            h.frame_with(vec![button(at(0.4), false)]);
            h.frames(2);
            assert!((opacity(&h) - 0.4).abs() < 0.1, "full {full}: the slider was dragged: {before} -> {}", opacity(&h));
            h.app.run("edit.undo", json!({})).unwrap();
            assert_eq!(opacity(&h), before, "full {full}: one undo takes back the whole drag");
            let under = &h.app.session.undo.last().unwrap().doc;
            assert!(std::sync::Arc::ptr_eq(under, &last), "full {full}: the step under the drag is the one made before it");
        }
    }

    /// A move and the release in the same frame: the image ends where the button was let go, in
    /// one undo step.
    #[test]
    fn a_release_with_a_move_in_the_same_frame_ends_the_drag_there() {
        let mut h = crate::scenario::Harness::new();
        let id = canvas(&mut h);
        let (proj, plane, a, b) = open_edit(&mut h, id);
        let before = center(&h, id);
        let depth = h.app.session.undo.len();

        hold_and_move(&mut h, a, a.lerp(b, 0.5), 1);
        h.frame_with(vec![egui::Event::PointerMoved(b), button(b, false)]);
        h.frames(2);

        let travel = super::plane_point(&plane, &proj, b).unwrap() - super::plane_point(&plane, &proj, a).unwrap();
        let after = center(&h, id);
        assert!((after - (before + travel)).length() < 1e-6, "{after:?} != {before:?} + {travel:?}");
        assert_eq!(h.app.session.undo.len(), depth + 1, "one undo step");
        assert!(h.app.tree.canvas_panel.as_ref().is_some_and(|p| p.edit_drag.is_none()), "released");
    }

    /// Grabbing the image takes its exact bounds: a press just past an edge, away from every grip,
    /// is left to the view, while calibration and trace picks keep their margin there.
    #[test]
    fn a_press_just_outside_the_image_is_not_a_grab() {
        let mut h = crate::scenario::Harness::new();
        let id = canvas(&mut h);
        let (proj, plane, _, _) = open_edit(&mut h, id);
        let c = h.app.session.doc.canvases.iter().find(|c| c.id == id).unwrap().clone();
        let [bl, _, tr, tl] = c.corners();
        // A quarter of the way along the top edge, 3% of the height above it.
        let local = tl + (tr - tl) * 0.25 + (tl - bl) * 0.03;
        let p = proj.to_screen(plane.to_world(local)).unwrap();
        let grips = super::edit_handles(&c, &plane, &proj);
        assert!(grips.iter().all(|(_, g)| (*g - p).length() > 12.0), "the press is away from every grip");
        assert!(super::on_image(c.corners(), local, super::PICK_MARGIN), "the press is within the pick margin");
        assert_eq!(super::grip_at(&c, &plane, &proj, p), None);
        assert!(!super::owns_pointer(&h.app, &proj, p), "the view keeps the press");
        assert_eq!(super::cursor(&h.app, &proj, p), None);
    }

    /// With OpenSCAD navigation, a left drag on empty space orbits; a left drag on the image in
    /// Edit Canvas still moves the image.
    #[test]
    fn openscad_navigation_still_drags_the_image() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.nav = crate::prefs::OPENSCAD_NAV.into();
        let id = canvas(&mut h);
        let (proj, plane, a, b) = open_edit(&mut h, id);
        let before = center(&h, id);

        hold_and_move(&mut h, a, b, 2);
        assert!(h.app.viewport.primary_nav.is_none(), "the press on the image does not orbit");
        h.frame_with(vec![button(b, false)]);
        h.frames(2);

        let travel = super::plane_point(&plane, &proj, b).unwrap() - super::plane_point(&plane, &proj, a).unwrap();
        let after = center(&h, id);
        assert!((after - (before + travel)).length() < 1e-6, "{after:?} != {before:?} + {travel:?}");
    }

    /// While Edit Canvas shows its grips, a pointer move draws a frame (no quiet view), so moving
    /// onto the image shows the move cursor at once.
    #[test]
    fn edit_canvas_keeps_the_view_drawing_pointer_moves() {
        let mut h = crate::scenario::Harness::new();
        let id = canvas(&mut h);
        let (_, _, a, _) = open_edit(&mut h, id);
        h.frame_with(vec![egui::Event::PointerMoved(a)]);
        h.frames(2);
        assert!(h.app.viewport.quiet_motion.is_none(), "Edit Canvas is open");
        h.app.tree.canvas_panel = None;
        h.frame_with(vec![egui::Event::PointerMoved(a)]);
        h.frames(2);
        assert!(h.app.viewport.quiet_motion.is_some(), "the same still view with the card closed is quiet");
    }

    /// Selected ink under the image stays still while the image is dragged: the press belongs to
    /// Edit Canvas, so no ink move starts on any frame. With the card closed, the same drag picks
    /// up the ink.
    #[test]
    fn dragging_the_image_leaves_selected_ink_under_it_alone() {
        use solidcraft_engine::Sel;
        let mut h = crate::scenario::Harness::new();
        let id = canvas(&mut h);
        let (proj, plane, a, _) = open_edit(&mut h, id);
        let at = plane.to_world(super::plane_point(&plane, &proj, a).unwrap());
        let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.brush_3d", json!({"points": [[at.x - 10.0, at.y, at.z], [at.x + 10.0, at.y, at.z]]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let ink = h.app.session.doc.sketch(sketch).unwrap().wires[0].clone();
        let selected = Sel::ExternalSketchCurve { sketch, id: ink.id.clone() };
        // The same view as before, so the press point is the same.
        let (_, _, a, b) = open_edit(&mut h, id);
        h.app.run("select.set", json!({"items": [selected.clone()]})).unwrap();
        let before = center(&h, id);
        let frames = [
            vec![egui::Event::PointerMoved(a)],
            vec![button(a, true)],
            vec![egui::Event::PointerMoved(a.lerp(b, 0.5))],
            vec![egui::Event::PointerMoved(b)],
            vec![button(b, false)],
        ];
        for (i, events) in frames.iter().enumerate() {
            h.frame_with(events.clone());
            assert!(h.app.viewport.ink_move.is_none(), "frame {i}: the ink is not picked up");
        }
        h.frames(2);
        assert!((center(&h, id) - before).length() > 1.0, "the image moved");
        assert_eq!(h.app.session.doc.sketch(sketch).unwrap().wires[0].fit, ink.fit, "the ink stayed where it was");

        // The control: with Edit Canvas closed, the same drag picks up the ink.
        h.app.tree.canvas_panel = None;
        h.app.run("select.set", json!({"items": [selected]})).unwrap();
        let mut picked = false;
        for events in frames {
            h.frame_with(events);
            picked |= h.app.viewport.ink_move.is_some();
        }
        assert!(picked, "without Edit Canvas the press picks up the selected ink");
    }

    /// A locked canvas does not move: the image doesn't take the press, so it shows no move
    /// cursor, and a drag across it leaves the canvas and the undo stack as they were.
    #[test]
    fn a_locked_canvas_refuses_the_drag() {
        let mut h = crate::scenario::Harness::new();
        let id = canvas(&mut h);
        let (proj, _, a, b) = open_edit(&mut h, id);
        h.app.run("canvas.edit", json!({"canvas": id, "locked": true})).unwrap();
        let before = center(&h, id);
        let depth = h.app.session.undo.len();
        assert!(!super::owns_pointer(&h.app, &proj, a), "a locked image leaves the press to the view");
        assert_eq!(super::cursor(&h.app, &proj, a), None);

        h.frame_with(vec![egui::Event::PointerMoved(a)]);
        h.frame_with(vec![button(a, true)]);
        h.frame_with(vec![egui::Event::PointerMoved(b)]);
        h.frame_with(vec![button(b, false)]);
        h.frames(2);

        assert!((center(&h, id) - before).length() < 1e-9, "a locked canvas stays put");
        assert_eq!(h.app.session.undo.len(), depth);
    }

    /// A plane seen edge-on gives no point under the pointer, so a drag ignores that move
    /// instead of jumping; a plane a little off edge-on still does.
    #[test]
    fn an_edge_on_canvas_plane_ignores_the_pointer() {
        use solidcraft_kernel::api::Plane;
        let mut h = crate::scenario::Harness::new();
        let id = canvas(&mut h);
        let (proj, _, a, _) = open_edit(&mut h, id);
        let (origin, direction) = proj.ray(a);
        let side = direction.cross(solidcraft_kernel::api::Vec3::Z);
        let side = if side.length() > 1e-6 { side } else { direction.cross(solidcraft_kernel::api::Vec3::X) };
        let edge_on = Plane::from_normal(origin + direction * 100.0, side).unwrap();
        assert!(super::plane_point(&edge_on, &proj, a).is_none());
        let tilted = Plane::from_normal(origin + direction * 100.0, side.normalized().unwrap() + direction.normalized().unwrap() * 0.2).unwrap();
        assert!(super::plane_point(&tilted, &proj, a).is_some());
    }

    /// Dragging move, scale, side stretch, bottom stretch, rotate and opacity grips, plus hiding
    /// grips on locked and anchored canvases.
    #[test]
    fn edit_canvas_drag_grips_and_locked_or_anchored_suppression() {
        use crate::browser::CanvasGripKind;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let id = canvas(&mut h);
        h.app.tree.canvas_panel = Some(crate::browser::CanvasPanel::new(&h.app, id, false));
        h.frames(6);

        let rect = h.app.viewport.rect.expect("viewport");
        let proj = crate::viewport::projection(&h.app, rect);
        let (vals, _) = h.app.session.doc.param_values();
        let plane = h.app.session.doc.canvas_plane(&vals, &h.app.session.doc.canvases[0], &h.app.session.model.state()).unwrap();
        let to_screen = |p: super::Vec2| proj.to_screen(plane.to_world(p)).expect("projected point");

        // 1. Move grip translates centre.
        let c0 = h.app.session.doc.canvases[0].clone();
        let handles = super::edit_handles(&c0, &plane, &proj);
        let move_start = handles.iter().find(|(k, _)| *k == CanvasGripKind::Move).unwrap().1;
        let move_end = to_screen(c0.center + super::Vec2::new(20.0, 10.0));
        assert!(super::drag(&mut h.app, &proj, Some(move_start), true, true));
        assert!(super::drag(&mut h.app, &proj, Some(move_end), false, true));
        assert!(super::drag(&mut h.app, &proj, Some(move_end), false, false));
        assert!((h.app.session.doc.canvases[0].center - (c0.center + super::Vec2::new(20.0, 10.0))).length() < 0.5);

        // 2. Corner scale grip scales width uniformly while keeping height unset.
        let c1 = h.app.session.doc.canvases[0].clone();
        assert!(c1.height.is_none());
        let handles = super::edit_handles(&c1, &plane, &proj);
        let corner_start = handles.iter().find(|(k, _)| *k == CanvasGripKind::Scale).unwrap().1;
        let [bl, _, _, _] = c1.corners();
        let corner_end = to_screen(c1.center + (bl - c1.center) * 1.5);
        assert!(super::drag(&mut h.app, &proj, Some(corner_start), true, true));
        assert!(super::drag(&mut h.app, &proj, Some(corner_end), false, true));
        assert!(super::drag(&mut h.app, &proj, Some(corner_end), false, false));
        assert!((h.app.session.doc.canvases[0].width - c1.width * 1.5).abs() < 1.0);
        assert!(h.app.session.doc.canvases[0].height.is_none(), "corner scale must not set explicit height");

        // 3. Side stretch grip stretches width only (sets explicit height to keep height fixed).
        let c2 = h.app.session.doc.canvases[0].clone();
        let orig_h = c2.height();
        let handles = super::edit_handles(&c2, &plane, &proj);
        let side_start = handles.iter().find(|(k, _)| *k == CanvasGripKind::StretchX).unwrap().1;
        let [_, br, tr, _] = c2.corners();
        let side_mid = (br + tr) * 0.5;
        let side_end = to_screen(c2.center + (side_mid - c2.center) * 1.4);
        assert!(super::drag(&mut h.app, &proj, Some(side_start), true, true));
        assert!(super::drag(&mut h.app, &proj, Some(side_end), false, true));
        assert!(super::drag(&mut h.app, &proj, Some(side_end), false, false));
        assert!((h.app.session.doc.canvases[0].width - c2.width * 1.4).abs() < 1.0);
        assert!(h.app.session.doc.canvases[0].height.is_some(), "side stretch must fix height so only width changes");
        assert!((h.app.session.doc.canvases[0].height() - orig_h).abs() < 0.5);

        // 4. Bottom stretch grip stretches height only without changing width.
        let c3 = h.app.session.doc.canvases[0].clone();
        let handles = super::edit_handles(&c3, &plane, &proj);
        let bottom_start = handles.iter().rev().find(|(k, _)| *k == CanvasGripKind::StretchY).unwrap().1;
        let [bl, br, _, _] = c3.corners();
        let bottom_mid = (bl + br) * 0.5;
        let bottom_end = to_screen(c3.center + (bottom_mid - c3.center) * 1.3);
        assert!(super::drag(&mut h.app, &proj, Some(bottom_start), true, true));
        assert!(super::drag(&mut h.app, &proj, Some(bottom_end), false, true));
        assert!(super::drag(&mut h.app, &proj, Some(bottom_end), false, false));
        assert!((h.app.session.doc.canvases[0].width - c3.width).abs() < 1e-6, "bottom stretch must not change width");
        assert!((h.app.session.doc.canvases[0].height() - c3.height() * 1.3).abs() < 1.0);

        // 5. Opacity grip adjusts opacity.
        let c4 = h.app.session.doc.canvases[0].clone();
        let handles = super::edit_handles(&c4, &plane, &proj);
        let opacity_start = handles.iter().find(|(k, _)| *k == CanvasGripKind::Opacity).unwrap().1;
        let [_, br, _, _] = c4.corners();
        let opacity_end = to_screen(br);
        assert!(super::drag(&mut h.app, &proj, Some(opacity_start), true, true));
        assert!(super::drag(&mut h.app, &proj, Some(opacity_end), false, true));
        assert!(super::drag(&mut h.app, &proj, Some(opacity_end), false, false));
        assert!(h.app.session.doc.canvases[0].opacity > 0.9, "dragging opacity grip to right edge should raise opacity");

        // 6. Rotate grip turns the canvas.
        let c5 = h.app.session.doc.canvases[0].clone();
        let handles = super::edit_handles(&c5, &plane, &proj);
        let rotate_start = handles.iter().find(|(k, _)| *k == CanvasGripKind::Rotate).unwrap().1;
        let rotate_end = to_screen(c5.center + super::Vec2::new(-50.0, 50.0));
        assert!(super::drag(&mut h.app, &proj, Some(rotate_start), true, true));
        assert!(super::drag(&mut h.app, &proj, Some(rotate_end), false, true));
        assert!(super::drag(&mut h.app, &proj, Some(rotate_end), false, false));
        assert!((h.app.session.doc.canvases[0].angle - c5.angle).abs() > 0.1, "rotate drag must change canvas angle");

        // 7. Locked canvas hides grips and refuses pointer ownership / drags.
        let center_screen = to_screen(h.app.session.doc.canvases[0].center);
        h.app.run("canvas.edit", json!({"canvas": id, "locked": true})).unwrap();
        assert!(super::edit_handles(&h.app.session.doc.canvases[0], &plane, &proj).is_empty());
        assert!(!super::owns_pointer(&h.app, &proj, center_screen));
        assert!(!super::drag(&mut h.app, &proj, Some(center_screen), true, true));
        assert!(h.app.tree.canvas_panel.as_ref().unwrap().edit_drag.is_none());

        // 8. Anchored canvas also hides grips and refuses pointer ownership / drags.
        h.app.run("canvas.edit", json!({"canvas": id, "locked": false})).unwrap();
        h.app.run("canvas.frame_sketch", json!({"canvas": id})).unwrap();
        let center_screen = to_screen(h.app.session.doc.canvases[0].center);
        assert!(super::edit_handles(&h.app.session.doc.canvases[0], &plane, &proj).is_empty());
        assert!(!super::owns_pointer(&h.app, &proj, center_screen));
        assert!(!super::drag(&mut h.app, &proj, Some(center_screen), true, true));
        assert!(h.app.tree.canvas_panel.as_ref().unwrap().edit_drag.is_none());
    }

    /// Complete a captured selection job deterministically, without waiting for worker timing.
    fn finish_selection(h: &mut crate::scenario::Harness) {
        let mut panel = h.app.tree.canvas_panel.take().unwrap();
        let c = h.app.session.doc.canvases.iter().find(|c| c.id == panel.canvas).unwrap().clone();
        let regions: Vec<_> = panel
            .points
            .iter()
            .enumerate()
            .map(|(index, point)| (*point, panel.trace_state.tolerances.get(index).copied().unwrap_or(20.0)))
            .collect();
        let frame = super::trace_frame(&h.app, &c);
        let key = super::selection_key(&panel, &c, frame, &regions);
        let layout = super::selection_key(&panel, &c, frame, &regions.iter().map(|region| (region.0, 0.0)).collect::<Vec<_>>());
        let result = super::compute_selection(super::SelectionRequest {
            canvas: c.clone(),
            frame,
            regions,
            prepared: None,
            old: vec![],
            picks: panel.trace_state.picks.clone(),
            active: panel.trace_state.active,
            resolution: panel.trace_state.resolution,
            added_tolerance: super::added_tolerance(&panel),
            independent_tolerances: panel.trace_state.independent_tolerances,
        });
        assert!(!result.error);
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(result).unwrap();
        panel.trace_state.preview.lock().unwrap().running = Some((key, layout, rx));
        super::update_trace(&h.app, &h.ctx, &mut panel, &c);
        h.app.tree.canvas_panel = Some(panel);
    }

    #[test]
    fn canvas_trace_preserves_the_512_px_default() {
        let h = crate::scenario::Harness::new();
        let panel = crate::browser::CanvasPanel::trace(&h.app, ObjectId::numbered(1));
        assert_eq!(panel.trace_state.resolution, super::PreparedTrace::DEFAULT_RESOLUTION);
        assert_eq!(super::PreparedTrace::DEFAULT_RESOLUTION, 512);
    }

    #[test]
    fn removing_regions_keeps_other_tolerances_and_reselects_the_nearest_row() {
        let h = crate::scenario::Harness::new();
        let mut p = crate::browser::CanvasPanel::trace(&h.app, ObjectId::numbered(1));
        p.points = vec![[1.0, 1.0], [2.0, 2.0], [3.0, 3.0]];
        p.tolerance = 35.0;
        p.trace_state.tolerances = vec![35.0; 3];
        super::activate(&mut p, 1);
        super::remove_region(&mut p, 0);
        assert_eq!(p.trace_state.active, Some(0));
        assert_eq!(p.tolerance, 35.0);
        assert_eq!(p.trace_state.tolerances, vec![35.0; 2]);
        super::remove_region(&mut p, 0);
        assert_eq!(p.tolerance, 35.0);
        super::remove_region(&mut p, 0);
        assert!(p.points.is_empty() && !p.picked_both && p.trace_state.active.is_none());
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn repeated_picks_in_one_region_keep_its_first_tolerance_and_other_regions() {
        let mut h = crate::scenario::Harness::new();
        let c = colored_canvas(&mut h);
        let prepared = std::sync::Arc::new(super::PreparedTrace::new(c.bytes(), c.orientation).unwrap());
        let placement = super::TracePlacement::new(&c, None, prepared.dimensions());
        let pixels = [(15.0, 15.0), (60.0, 20.0), (20.0, 20.0), (25.0, 15.0), (30.0, 25.0), (15.0, 25.0)];
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, c.id);
        panel.trace_state.resolution = super::PreparedTrace::DEFAULT_RESOLUTION;
        panel.points = pixels
            .into_iter()
            .map(|(x, y)| {
                let point = placement.point(super::Vec2::new(x, y));
                [point.x, point.y]
            })
            .collect();
        panel.tolerance = 35.0;
        panel.trace_state.tolerances = vec![35.0, 17.0, 0.0, 0.0, 0.0, 0.0];
        panel.trace_state.confirmed = vec![panel.points[0]];
        super::activate(&mut panel, 5);
        let regions: Vec<_> = panel.points.iter().copied().zip(panel.trace_state.tolerances.iter().copied()).collect();
        let result = super::compute_trace(
            c.clone(),
            None,
            regions.clone(),
            Some(prepared),
            vec![],
            panel.trace_state.confirmed.clone(),
            super::PreparedTrace::DEFAULT_RESOLUTION,
        );
        assert_eq!(result.duplicate_of, vec![None, None, Some(0), Some(0), Some(0), Some(0)]);
        let key = super::preview_key(&c, None, &regions, super::PreparedTrace::DEFAULT_RESOLUTION);
        let layout = super::preview_key(
            &c,
            None,
            &regions.iter().map(|(point, _)| (*point, 0.0)).collect::<Vec<_>>(),
            super::PreparedTrace::DEFAULT_RESOLUTION,
        );
        let kept = panel.points[..2].to_vec();
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(result).unwrap();
        panel.trace_state.preview.lock().unwrap().running = Some((key, layout, rx));
        super::update_trace(&h.app, &h.ctx, &mut panel, &c);
        assert_eq!(panel.points, kept);
        assert_eq!(panel.trace_state.confirmed, kept);
        assert_eq!(panel.trace_state.tolerances, vec![35.0, 17.0]);
        assert_eq!(panel.trace_state.active, Some(0));
        assert_eq!(panel.tolerance, 35.0);
        let cache = panel.trace_state.preview.lock().unwrap();
        assert_eq!(cache.masks.len(), 2);
        assert!(cache.running.is_none(), "deduplication must reuse the completed masks");
    }

    fn trace_point(c: &solidcraft_engine::doc::canvas::Canvas, x: f64, y: f64) -> [f64; 2] {
        let image = super::PreparedTrace::new(c.bytes(), c.orientation).unwrap();
        let point = super::TracePlacement::new(c, None, image.dimensions()).point(super::Vec2::new(x, y));
        [point.x, point.y]
    }

    fn pending_pick(panel: &mut crate::browser::CanvasPanel, c: &solidcraft_engine::doc::canvas::Canvas, point: [f64; 2], toggle: bool) {
        panel.trace_state.next_pick = panel.trace_state.next_pick.wrapping_add(1);
        panel.trace_state.picks.push(super::TracePick {
            point,
            toggle,
            target: None,
            serial: panel.trace_state.next_pick,
            source: super::preview_key(c, None, &[], panel.trace_state.resolution),
            focus_revision: panel.trace_state.focus_revision,
        });
    }

    fn selection_result(
        panel: &crate::browser::CanvasPanel,
        c: &solidcraft_engine::doc::canvas::Canvas,
        old: Vec<super::RegionMask>,
    ) -> super::TraceResult {
        super::compute_selection(super::SelectionRequest {
            canvas: c.clone(),
            frame: None,
            regions: panel
                .points
                .iter()
                .enumerate()
                .map(|(index, point)| (*point, panel.trace_state.tolerances.get(index).copied().unwrap_or(20.0)))
                .collect(),
            prepared: None,
            old,
            picks: panel.trace_state.picks.clone(),
            active: panel.trace_state.active,
            resolution: panel.trace_state.resolution,
            added_tolerance: super::added_tolerance(panel),
            independent_tolerances: panel.trace_state.independent_tolerances,
        })
    }

    #[test]
    fn trace_queued_additions_from_empty_use_the_initial_tolerance_only_for_the_first_independent_region() {
        let mut h = crate::scenario::Harness::new();
        let c = colored_canvas(&mut h);
        let first = trace_point(&c, 20.0, 20.0);
        let second = trace_point(&c, 60.0, 20.0);
        for (independent, second_tolerance) in [(true, 20.0), (false, 7.0)] {
            let mut panel = crate::browser::CanvasPanel::trace(&h.app, c.id);
            panel.tolerance = 7.0;
            panel.trace_state.independent_tolerances = independent;
            pending_pick(&mut panel, &c, first, true);
            pending_pick(&mut panel, &c, second, true);
            let result = selection_result(&panel, &c, vec![]);
            assert_eq!(result.selection.unwrap().regions, vec![(first, 7.0), (second, second_tolerance)]);
        }
    }

    #[test]
    fn rapid_shaded_region_toggles_follow_click_order_and_keep_other_tolerances() {
        let mut h = crate::scenario::Harness::new();
        let c = shaded_canvas(&mut h);
        let a = trace_point(&c, 15.0, 20.0);
        let b = trace_point(&c, 60.0, 20.0);
        for count in 1..=4 {
            let mut panel = crate::browser::CanvasPanel::trace(&h.app, c.id);
            panel.points = vec![a, b];
            panel.trace_state.tolerances = vec![35.0, 17.0];
            super::activate(&mut panel, 0);
            for x in [20.0, 25.0, 30.0, 16.0].into_iter().take(count) {
                pending_pick(&mut panel, &c, trace_point(&c, x, 20.0), true);
            }
            let result = selection_result(&panel, &c, vec![]);
            let selection = result.selection.unwrap();
            assert_eq!(selection.regions[0], (b, 17.0));
            assert_eq!(selection.regions.len(), if count % 2 == 0 { 2 } else { 1 });
            assert_eq!(selection.active, Some(selection.regions.len() - 1));
            if count % 2 == 0 {
                assert_eq!(selection.regions[1].1, 20.0, "re-added regions use the normal initial tolerance");
            }
        }
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, c.id);
        pending_pick(&mut panel, &c, a, false);
        pending_pick(&mut panel, &c, trace_point(&c, 20.0, 20.0), true);
        pending_pick(&mut panel, &c, trace_point(&c, 25.0, 20.0), true);
        assert_eq!(selection_result(&panel, &c, vec![]).selection.unwrap().regions.len(), 1);
    }

    #[test]
    fn toggles_identify_colours_inside_broad_masks_and_prioritise_explicit_markers() {
        let mut h = crate::scenario::Harness::new();
        let c = colored_canvas(&mut h);
        let a = trace_point(&c, 20.0, 20.0);
        let b = trace_point(&c, 60.0, 20.0);
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, c.id);
        panel.points = vec![a, b];
        panel.trace_state.tolerances = vec![100.0, 100.0];
        super::activate(&mut panel, 0);
        pending_pick(&mut panel, &c, trace_point(&c, 62.0, 20.0), true);
        assert_eq!(selection_result(&panel, &c, vec![]).selection.unwrap().regions, vec![(a, 100.0)]);
        panel.trace_state.picks.clear();
        panel.points[1] = trace_point(&c, 40.0, 20.0);
        super::activate(&mut panel, 1);
        pending_pick(&mut panel, &c, a, true);
        panel.trace_state.picks.last_mut().unwrap().target = Some(0);
        assert_eq!(selection_result(&panel, &c, vec![]).selection.unwrap().regions, vec![(panel.points[1], 100.0)]);
    }

    #[test]
    fn shared_policy_controls_toggling_including_primary_on_macos_and_shift_add_only() {
        use crate::tool_modifiers::{Held, Platform, selection_click};
        let mut h = crate::scenario::Harness::new();
        let c = colored_canvas(&mut h);
        let a = trace_point(&c, 20.0, 20.0);
        for platform in [Platform::Other, Platform::Mac] {
            let primary = if platform == Platform::Mac {
                egui::Modifiers { command: true, mac_cmd: true, ..Default::default() }
            } else {
                egui::Modifiers { ctrl: true, command: true, ..Default::default() }
            };
            let shift = egui::Modifiers { shift: true, ..Default::default() };
            for add_only in [false, true] {
                for (mods, removed) in [(primary, true), (shift, !add_only)] {
                    let (add, toggle) = selection_click(Held::new(mods, platform), add_only);
                    assert!(add);
                    let mut panel = crate::browser::CanvasPanel::trace(&h.app, c.id);
                    panel.points = vec![a];
                    panel.trace_state.tolerances = vec![35.0];
                    pending_pick(&mut panel, &c, trace_point(&c, 25.0, 20.0), toggle);
                    let selection = selection_result(&panel, &c, vec![]).selection.unwrap();
                    assert_eq!(selection.regions.is_empty(), removed, "{platform:?}, shift_add_only={add_only}, {mods:?}");
                    if !removed {
                        assert_eq!(selection.regions[0].1, 35.0);
                    }
                }
            }
        }
    }

    #[test]
    fn a_toggle_at_the_region_limit_can_still_remove_the_active_region() {
        let mut h = crate::scenario::Harness::new();
        let c = colored_canvas(&mut h);
        let a = trace_point(&c, 20.0, 20.0);
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, c.id);
        panel.points = vec![a; super::MAX_TRACE_POINTS];
        panel.trace_state.tolerances = vec![20.0; super::MAX_TRACE_POINTS];
        super::activate(&mut panel, super::MAX_TRACE_POINTS - 1);
        pending_pick(&mut panel, &c, trace_point(&c, 25.0, 20.0), true);
        let selection = selection_result(&panel, &c, vec![]).selection.unwrap();
        assert_eq!(selection.regions.len(), super::MAX_TRACE_POINTS - 1);
        assert_eq!(selection.active, Some(super::MAX_TRACE_POINTS - 2));
    }

    #[test]
    fn newer_queued_toggles_and_tolerances_reject_an_obsolete_worker_result() {
        let mut h = crate::scenario::Harness::new();
        let c = colored_canvas(&mut h);
        let a = trace_point(&c, 20.0, 20.0);
        let b = trace_point(&c, 60.0, 20.0);
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, c.id);
        panel.points = vec![a, b];
        panel.trace_state.tolerances = vec![35.0, 17.0];
        pending_pick(&mut panel, &c, trace_point(&c, 25.0, 20.0), true);
        let regions = vec![(a, 35.0), (b, 17.0)];
        let key = super::selection_key(&panel, &c, None, &regions);
        let layout = super::selection_key(&panel, &c, None, &[(a, 0.0), (b, 0.0)]);
        let old = selection_result(&panel, &c, vec![]);
        let old_masks = old.masks.clone();
        pending_pick(&mut panel, &c, trace_point(&c, 30.0, 20.0), true);
        panel.trace_state.tolerances[1] = 13.0;
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(old).unwrap();
        panel.trace_state.preview.lock().unwrap().running = Some((key, layout, rx));
        super::update_trace(&h.app, &h.ctx, &mut panel, &c);
        assert_eq!(panel.points, vec![a, b]);
        assert_eq!(panel.trace_state.tolerances, vec![35.0, 13.0]);
        assert_eq!(panel.trace_state.picks.len(), 2);
        let fresh = selection_result(&panel, &c, old_masks.clone());
        assert_eq!(fresh.masks[0].tolerance, 13.0);
        assert!(!std::sync::Arc::ptr_eq(&fresh.masks[0].pixels, &old_masks[0].pixels));
        assert_eq!(fresh.selection.unwrap().regions[0], (b, 13.0));
        h.app.tree.canvas_panel = Some(panel);
        finish_selection(&mut h);
        assert_eq!(h.app.tree.canvas_panel.as_ref().unwrap().points.len(), 2);
        assert_eq!(h.app.tree.canvas_panel.as_ref().unwrap().trace_state.tolerances, vec![13.0, 20.0]);
    }

    #[test]
    fn a_newer_row_activation_survives_completion_of_an_older_add_only_pick() {
        let mut h = crate::scenario::Harness::new();
        let c = colored_canvas(&mut h);
        let a = trace_point(&c, 20.0, 20.0);
        let b = trace_point(&c, 60.0, 20.0);
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, c.id);
        panel.points = vec![a, b];
        panel.tolerance = 17.0;
        panel.trace_state.tolerances = vec![17.0; 2];
        pending_pick(&mut panel, &c, trace_point(&c, 25.0, 20.0), false);
        let result = selection_result(&panel, &c, vec![]);
        super::activate(&mut panel, 1);
        let mut cache = super::TracePreview { masks: result.masks, ..Default::default() };
        super::apply_selection(&mut panel, &mut cache, result.selection.unwrap(), &c, None);
        assert_eq!(panel.trace_state.active, Some(1));
        assert_eq!(panel.tolerance, 17.0);
    }

    fn shaded_canvas(h: &mut crate::scenario::Harness) -> solidcraft_engine::doc::canvas::Canvas {
        // Original synthetic artwork: two disconnected pale shapes, with a gradual shade
        // across the first. JPEG encoding adds the small colour differences found in photos.
        let mut image = image::RgbImage::from_pixel(80, 40, image::Rgb([15, 20, 25]));
        for y in 10..30 {
            for x in 10..35 {
                let shade = 195 + (x - 10) as u8;
                image.put_pixel(x, y, image::Rgb([shade, shade + 1, shade + 2]));
            }
            for x in 55..70 {
                image.put_pixel(x, y, image::Rgb([207, 208, 209]));
            }
        }
        let mut jpeg = std::io::Cursor::new(Vec::new());
        image.write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
        h.app.run("canvas.insert", json!({"path": crate::scenario::image_file(jpeg.get_ref()), "width": 80})).unwrap();
        h.app.session.doc.canvases.last().unwrap().clone()
    }

    #[test]
    fn repeated_picks_in_a_shaded_jpeg_region_are_not_separate_colours() {
        let mut h = crate::scenario::Harness::new();
        let c = shaded_canvas(&mut h);
        let prepared = std::sync::Arc::new(super::PreparedTrace::new(c.bytes(), c.orientation).unwrap());
        let placement = super::TracePlacement::new(&c, None, prepared.dimensions());
        let points: Vec<_> = [15.0, 20.0, 25.0, 30.0, 60.0]
            .into_iter()
            .map(|x| {
                let point = placement.point(super::Vec2::new(x, 20.0));
                [point.x, point.y]
            })
            .collect();
        let regions = points.iter().map(|point| (*point, 20.0)).collect();
        let result = super::compute_trace(c, None, regions, Some(prepared), vec![], vec![points[0]], super::PreparedTrace::DEFAULT_RESOLUTION);
        assert_eq!(result.duplicate_of, vec![None, Some(0), Some(0), Some(0), None]);
    }

    #[test]
    fn ctrl_click_can_add_a_small_region_close_to_an_existing_marker() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let mut image = image::RgbaImage::from_pixel(80, 40, image::Rgba([255, 255, 255, 255]));
        for y in 10..30 {
            for x in [10, 11, 14, 15] {
                image.put_pixel(x, y, image::Rgba([200, 0, 0, 255]));
            }
        }
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        h.app.run("canvas.insert", json!({"path": crate::scenario::image_file(png.get_ref()), "width": 80})).unwrap();
        let c = h.app.session.doc.canvases.last().unwrap().clone();
        h.app.tree.canvas_panel = Some(crate::browser::CanvasPanel::trace(&h.app, c.id));
        h.frames(4);
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let prepared = super::PreparedTrace::new(c.bytes(), c.orientation).unwrap();
        let placement = super::TracePlacement::new(&c, None, prepared.dimensions());
        let screen = |x| {
            let point = placement.point(super::Vec2::new(x, 20.0));
            proj.to_screen(cad_values::Vec3::new(point.x, point.y, 0.0)).unwrap()
        };
        let first = screen(11.0);
        let second = screen(14.0);
        assert!(first.distance(second) < 24.0);
        assert!(super::click(&mut h.app, &proj, first, false, false));
        assert!(super::click(&mut h.app, &proj, second, true, false));
        finish_selection(&mut h);
        assert_eq!(h.app.tree.canvas_panel.as_ref().unwrap().points.len(), 2);
    }

    #[test]
    fn broad_tolerance_does_not_prevent_adding_another_source_colour() {
        let mut h = crate::scenario::Harness::new();
        let c = colored_canvas(&mut h);
        let prepared = std::sync::Arc::new(super::PreparedTrace::new(c.bytes(), c.orientation).unwrap());
        let placement = super::TracePlacement::new(&c, None, prepared.dimensions());
        let points: Vec<_> = [(20.0, 20.0), (60.0, 20.0)]
            .into_iter()
            .map(|(x, y)| {
                let point = placement.point(super::Vec2::new(x, y));
                [point.x, point.y]
            })
            .collect();
        let result = super::compute_trace(
            c,
            None,
            vec![(points[0], 100.0), (points[1], 20.0)],
            Some(prepared),
            vec![],
            vec![points[0]],
            super::PreparedTrace::DEFAULT_RESOLUTION,
        );
        assert_eq!(result.duplicate_of, vec![None, None]);
        assert_ne!(result.masks[0].pixels, result.masks[1].pixels);
    }

    #[test]
    fn changing_confirmed_tolerances_does_not_merge_existing_regions() {
        let mut h = crate::scenario::Harness::new();
        let c = colored_canvas(&mut h);
        let prepared = std::sync::Arc::new(super::PreparedTrace::new(c.bytes(), c.orientation).unwrap());
        let placement = super::TracePlacement::new(&c, None, prepared.dimensions());
        let points: Vec<_> = [(20.0, 20.0), (60.0, 20.0)]
            .into_iter()
            .map(|(x, y)| {
                let point = placement.point(super::Vec2::new(x, y));
                [point.x, point.y]
            })
            .collect();
        let regions = points.iter().map(|point| (*point, 100.0)).collect();
        let result = super::compute_trace(c, None, regions, Some(prepared), vec![], points, super::PreparedTrace::DEFAULT_RESOLUTION);
        assert_eq!(result.masks[0].pixels, result.masks[1].pixels);
        assert_eq!(result.duplicate_of, vec![None, None]);
    }

    #[test]
    fn trace_card_reactivates_a_row_and_traces_all_regions_as_one_undo_step() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "en".into();
        h.app.home.open = false;
        let c = colored_canvas(&mut h);
        let prepared = super::PreparedTrace::new(c.bytes(), c.orientation).unwrap();
        let placement = super::TracePlacement::new(&c, None, prepared.dimensions());
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, c.id);
        panel.trace_state.resolution = super::PreparedTrace::DEFAULT_RESOLUTION;
        panel.points = [super::Vec2::new(20.0, 20.0), super::Vec2::new(60.0, 20.0)]
            .map(|p| {
                let p = placement.point(p);
                [p.x, p.y]
            })
            .to_vec();
        panel.tolerance = 15.0;
        panel.trace_state.tolerances = vec![15.0; 2];
        panel.picked_both = true;
        super::activate(&mut panel, 0);
        h.app.tree.canvas_panel = Some(panel);
        h.call("ui.resize", json!({"width": 900, "height": 600}));
        h.frames(4);
        h.step(&json!({"widget": "Region 2"})).unwrap();
        h.frames(2);
        let p = h.app.tree.canvas_panel.as_ref().unwrap();
        assert_eq!(p.trace_state.active, Some(1));
        assert_eq!(p.tolerance, 15.0);
        assert_eq!(p.trace_state.tolerances, vec![15.0; 2]);
        let track = crate::scenario::rect_of("dialog:slider_track:Tolerance").unwrap();
        let start = egui::pos2(track.left() + track.width() * 0.15, track.center().y);
        let end = egui::pos2(track.left() + track.width() * 0.65, track.center().y);
        h.frame_with(vec![
            egui::Event::PointerMoved(start),
            egui::Event::PointerButton { pos: start, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() },
        ]);
        h.frame_with(vec![egui::Event::PointerMoved(end)]);
        let p = h.app.tree.canvas_panel.as_ref().unwrap();
        assert!(h.ctx.input(|i| i.pointer.primary_down()));
        assert_eq!(p.trace_state.tolerances[0], p.trace_state.tolerances[1]);
        assert!(p.trace_state.tolerances[1] > 50.0, "the active tolerance changes before the pointer is released");
        h.frame_with(vec![egui::Event::PointerButton {
            pos: end,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        }]);
        let before = h.app.session.undo.len();
        h.step(&json!({"widget": "Trace"})).unwrap();
        h.frames(2);
        assert!(h.app.tree.canvas_panel.is_none());
        assert_eq!(h.app.session.doc.features.len(), 1);
        assert_eq!(h.app.session.undo.len(), before + 1);
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(h.app.session.doc.features.is_empty());
        assert_eq!(h.app.session.doc.canvases.len(), 1);
    }
    #[test]
    fn canvas_trace_alt_wheel_changes_tolerance_without_zooming() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.smooth_wheel_zoom = true;
        h.app.home.open = false;
        h.app.preferences.language = "en".into();
        let id = canvas(&mut h);
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, id);
        panel.points = vec![[-20.0, 0.0], [20.0, 0.0]];
        panel.tolerance = 3.9;
        panel.trace_state.tolerances = vec![3.9; 2];
        super::activate(&mut panel, 0);
        h.app.tree.canvas_panel = Some(panel);
        h.app.cam.yaw = 0.0;
        h.app.cam.pitch = std::f64::consts::FRAC_PI_2 - 1e-6;
        h.app.cam.distance = 150.0;
        h.frames(6);
        let rect = h.app.viewport.rect.unwrap();
        let proj = crate::viewport::projection(&h.app, rect);
        let point = proj.to_screen(solidcraft_kernel::api::Vec3::new(-20.0, 0.0, 0.0)).unwrap();
        h.frame_with(vec![egui::Event::PointerMoved(point)]);
        let distance = h.app.cam.distance;
        let wheel = |modifiers| egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 1.0),
            modifiers,
            phase: egui::TouchPhase::Move,
        };
        assert!(!h.app.preferences.trace_tolerance_wheel);
        let mut restored = crate::scenario::Harness::new();
        restored.app.load_prefs(&h.app.prefs());
        assert!(!restored.app.preferences.trace_tolerance_wheel);

        h.frame_with_modifiers(vec![wheel(egui::Modifiers::ALT)], egui::Modifiers::ALT);
        assert_ne!(h.app.cam.distance, distance, "Alt-wheel still zooms by default");
        assert_eq!(h.app.tree.canvas_panel.as_ref().unwrap().trace_state.tolerances, vec![3.9; 2]);
        h.frames(30);

        h.app.preferences.trace_tolerance_wheel = true;
        restored.app.load_prefs(&h.app.prefs());
        assert!(restored.app.preferences.trace_tolerance_wheel);
        h.app.preferences.trace_tolerance_wheel = restored.app.preferences.trace_tolerance_wheel;
        let proj = crate::viewport::projection(&h.app, rect);
        let point = proj.to_screen(solidcraft_kernel::api::Vec3::new(-20.0, 0.0, 0.0)).unwrap();
        h.frame_with(vec![egui::Event::PointerMoved(point)]);
        let distance = h.app.cam.distance;
        h.frame_with_modifiers(vec![wheel(egui::Modifiers::ALT)], egui::Modifiers::ALT);
        assert_eq!(h.app.cam.distance, distance, "tolerance wheel must not also zoom");
        let values = &h.app.tree.canvas_panel.as_ref().unwrap().trace_state.tolerances;
        assert!((values[0] - 3.91).abs() < 1e-12);
        assert_eq!(values[1], values[0]);
        h.frames(30);
        assert_eq!(h.app.cam.distance, distance, "consumed tolerance wheel must not leave a smooth zoom tail");
        h.frame_with_modifiers(vec![wheel(egui::Modifiers::NONE)], egui::Modifiers::NONE);
        assert_ne!(h.app.cam.distance, distance, "ordinary wheel still zooms");
        let values = &h.app.tree.canvas_panel.as_ref().unwrap().trace_state.tolerances;
        assert!((values[0] - 3.91).abs() < 1e-12);
        assert_eq!(values[1], values[0]);
    }

    #[test]
    fn canvas_trace_wheel_accelerates_then_immediately_returns_to_fine_steps() {
        let h = crate::scenario::Harness::new();
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, ObjectId::numbered(1));
        panel.points = vec![[0.0, 0.0], [1.0, 1.0]];
        panel.tolerance = 3.9;
        panel.trace_state.tolerances = vec![3.9; 2];
        super::activate(&mut panel, 0);
        super::accelerated_tolerance(&mut panel, 1.0, 1.0);
        assert!((panel.tolerance - 3.91).abs() < 1e-12);
        super::accelerated_tolerance(&mut panel, 1.0, 1.05);
        assert!((panel.tolerance - 4.4).abs() < 1e-12);
        super::accelerated_tolerance(&mut panel, 1.0, 1.55);
        assert!((panel.tolerance - 4.41).abs() < 1e-12, "slowing down must immediately restore fine adjustment");
        super::accelerated_tolerance(&mut panel, -1.0, 1.56);
        assert!((panel.tolerance - 4.4).abs() < 1e-12, "reversing direction starts fine");
        assert_eq!(panel.trace_state.tolerances[1], panel.tolerance);
        super::activate(&mut panel, 1);
        assert!(panel.trace_state.wheel_last.is_none());
        super::accelerated_tolerance(&mut panel, 1.0, 1.57);
        assert!((panel.tolerance - 4.41).abs() < 1e-12, "speed must not follow another region");
        super::reset_wheel(&mut panel);
        super::accelerated_tolerance(&mut panel, 1.0, 1.58);
        assert!((panel.tolerance - 4.42).abs() < 1e-12, "leaving/re-entering restarts fine");
    }

    #[test]
    fn canvas_trace_wheel_gain_is_bounded_and_time_based() {
        assert_eq!(super::wheel_gain(None, 1.0, 1.0), 1.0);
        assert!((super::wheel_gain(Some((1.0, 1.0)), 1.0, 1.05) - 49.0).abs() < 1e-9);
        assert!((super::wheel_gain(Some((1.0, 1.0)), 0.5, 1.025) - 49.0).abs() < 1e-9);
        assert_eq!(super::wheel_gain(Some((1.0, 1.0)), 1.0, 1.00001), 500.0);
        for now in [0.0, 1.0, 1.5, f64::NAN, f64::INFINITY] {
            assert_eq!(super::wheel_gain(Some((1.0, 1.0)), 1.0, now), 1.0);
        }
        assert_eq!(super::wheel_gain(Some((1.0, 1.0)), -1.0, 1.05), 1.0);
    }

    #[test]
    fn canvas_trace_wheel_steps_hundredths_for_all_selected_regions() {
        let h = crate::scenario::Harness::new();
        let mut panel = crate::browser::CanvasPanel::trace(&h.app, ObjectId::numbered(1));
        panel.points = vec![[0.0, 0.0], [1.0, 1.0]];
        panel.tolerance = 3.9;
        panel.trace_state.tolerances = vec![3.9; 2];
        super::activate(&mut panel, 0);
        super::step_tolerance(&mut panel, 1.0);
        assert!((panel.tolerance - 3.91).abs() < 1e-12);
        assert!((panel.trace_state.tolerances[0] - 3.91).abs() < 1e-12);
        assert_eq!(panel.trace_state.tolerances[1], panel.tolerance);
        super::step_tolerance(&mut panel, -1.0);
        assert!((panel.tolerance - 3.9).abs() < 1e-12);
        super::step_tolerance(&mut panel, 0.5);
        assert!((panel.tolerance - 3.9).abs() < 1e-12);
        super::activate(&mut panel, 1);
        super::step_tolerance(&mut panel, 0.5);
        assert!((panel.tolerance - 3.9).abs() < 1e-12, "activation resets fractional movement");
        super::step_tolerance(&mut panel, 0.5);
        assert!((panel.tolerance - 3.91).abs() < 1e-12);
        super::step_tolerance(&mut panel, f64::NAN);
        assert!((panel.tolerance - 3.91).abs() < 1e-12);
        super::step_tolerance(&mut panel, 10000.0);
        assert_eq!(panel.tolerance, 100.0);
        super::step_tolerance(&mut panel, -10000.0);
        assert_eq!(panel.tolerance, 0.0);
    }
}
