//! Lazy, off-thread typeface previews for searchable font dropdowns (#35288).
//!
//! Instead of calling `egui::Context::add_font` (which drops egui's entire font atlas and galley
//! cache on every addition and keeps every scrolled font's raw file bytes resident forever), each
//! visible family name is shaped with `harfrust`, outlined with `ttf-parser`, and rasterised on a
//! single lazily spawned background worker thread into a 1-byte/px `tiny_skia::Mask`.
//!
//! Coverage is mapped through egui's own [`egui::epaint::FontColorTransferFunction`] so previews
//! match the interface's exact stem weight on both dark (`2c - c²`) and light (linear `c`) themes,
//! stored as premultiplied white-alpha pixels in a single fixed-cell 2D LRU atlas texture
//! (`<= 2048` px per side, 64 slots, 1 px transparent gutter, updated in place via `set_partial`).
//! Painting tints the atlas quad with the row's current ink token, so theme-colour, hover, and
//! selection changes require zero re-rasterisation.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use egui::epaint::FontColorTransferFunction;
use egui::{Color32, ColorImage, Context, Rect, TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2};
use solidcraft_theme::Tokens;

/// Fixed 2D atlas layout: 4 columns × 16 rows = 64 cached previews (~5–6 pages of scroll).
const ATLAS_COLS: usize = 4;
const ATLAS_ROWS: usize = 16;
const ATLAS_SLOTS: usize = ATLAS_COLS * ATLAS_ROWS;
/// Keep both atlas dimensions within the 2048 px baseline guaranteed across desktop and WebGL GPUs.
const ATLAS_MAX_SIDE: usize = 2048;
/// Transparent 1 px border on all four sides of each cell so `LINEAR` sampling never bleeds.
const CELL_GUTTER: usize = 1;
/// Maximum file size read on the preview worker thread (16 MiB covers >96% of installed fonts while
/// skipping 18–183 MiB CJK/emoji collections).
#[cfg(not(target_arch = "wasm32"))]
const MAX_PREVIEW_FONT_BYTES: u64 = 16 << 20;
/// Cap GPU sub-texture uploads per frame so bursts of completed worker jobs never hitch the UI.
const MAX_UPLOADS_PER_FRAME: usize = 8;
/// Cap negative fallback cache size to keep memory strictly bounded.
const MAX_FALLBACK_ENTRIES: usize = 2048;
/// Cap shaped glyphs per preview label against hostile or degenerate inputs.
const MAX_PREVIEW_GLYPHS: usize = 256;
/// Cap pending worker queue size.
#[cfg(not(target_arch = "wasm32"))]
const MAX_PENDING_JOBS: usize = 64;

/// Which built-in or special entries a font dropdown contains.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BuiltinFont {
    /// Sketch Text, Drawing Settings, and plugin font fields (`Liberation Sans`).
    Sketch,
    /// Preferences → Appearance → Interface font (`IBM Plex Sans`).
    Interface,
    /// Weld Symbol Look (`Default`, `Proportional`, `Monospace`, then installed families).
    Weld,
}

/// Stable cache key identifying one preview strip in the atlas.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum PreviewKey {
    BuiltinLiberation,
    BuiltinPlexSans,
    BuiltinPlexMono,
    Installed(String),
    /// A family listed by its name in the app's language, which is what the preview says.
    Renamed {
        family: String,
        shown: String,
    },
}

/// Source bytes for a preview render job.
#[derive(Clone, Debug)]
enum PreviewSource {
    Static {
        bytes: &'static [u8],
        index: u32,
    },
    #[cfg(not(target_arch = "wasm32"))]
    File {
        path: PathBuf,
        index: u32,
    },
}

/// Comparable snapshot of the atlas's physical geometry and theme transfer function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AtlasConfig {
    transfer_kind: u8,
    transfer_gamma_bits: u32,
    ppp_bits: u32,
    font_size_bits: u32,
    cell_w_px: usize,
    cell_h_px: usize,
}

impl AtlasConfig {
    fn from_ui(ui: &Ui, row_size: Vec2) -> Self {
        let transfer = ui.visuals().text_options.color_transfer_function;
        let (transfer_kind, transfer_gamma_bits) = match transfer {
            FontColorTransferFunction::Off => (0, 0),
            FontColorTransferFunction::TwoCoverageMinusCoverageSq => (1, 0),
            FontColorTransferFunction::Gamma(g) => (2, g.to_bits()),
        };
        let ppp = ui.ctx().pixels_per_point().clamp(0.5, 4.0);
        let font_size = egui::TextStyle::Button.resolve(ui.style()).size;
        let max_cell_w = ATLAS_MAX_SIDE / ATLAS_COLS - 2 * CELL_GUTTER;
        let max_cell_h = ATLAS_MAX_SIDE / ATLAS_ROWS - 2 * CELL_GUTTER;
        let wanted_h = (row_size.y.max(font_size * 1.4) * ppp).ceil() as usize;
        Self {
            transfer_kind,
            transfer_gamma_bits,
            ppp_bits: ppp.to_bits(),
            font_size_bits: font_size.to_bits(),
            // Keep cell width constant across dropdowns so switching between Edit Text, Drawing
            // Settings, Preferences, and plugin dialogs shares the same atlas without resetting it.
            cell_w_px: max_cell_w,
            cell_h_px: wanted_h.clamp(16, max_cell_h),
        }
    }

    fn transfer(self) -> FontColorTransferFunction {
        match self.transfer_kind {
            0 => FontColorTransferFunction::Off,
            1 => FontColorTransferFunction::TwoCoverageMinusCoverageSq,
            _ => FontColorTransferFunction::Gamma(f32::from_bits(self.transfer_gamma_bits)),
        }
    }

    fn ppp(self) -> f32 {
        f32::from_bits(self.ppp_bits)
    }

    fn font_size_px(self) -> f32 {
        f32::from_bits(self.font_size_bits) * self.ppp()
    }

    fn stride_x(self) -> usize {
        self.cell_w_px + 2 * CELL_GUTTER
    }

    fn stride_y(self) -> usize {
        self.cell_h_px + 2 * CELL_GUTTER
    }

    fn atlas_size(self) -> [usize; 2] {
        [self.stride_x() * ATLAS_COLS, self.stride_y() * ATLAS_ROWS]
    }
}

/// Output of rasterising one preview string into premultiplied white-alpha pixels.
#[derive(Clone)]
pub(crate) struct RasterizedPreview {
    pub(crate) width_px: usize,
    pub(crate) height_px: usize,
    pub(crate) truncated: bool,
    pub(crate) pixels: Vec<Color32>,
}

struct AtlasSlot {
    key: Option<PreviewKey>,
    width_px: usize,
    height_px: usize,
    truncated: bool,
    last_used: u64,
}

#[cfg(not(target_arch = "wasm32"))]
struct WorkerJob {
    generation: u64,
    key: PreviewKey,
    text: String,
    path: PathBuf,
    index: u32,
    config: AtlasConfig,
}

#[cfg(not(target_arch = "wasm32"))]
struct WorkerResult {
    generation: u64,
    key: PreviewKey,
    preview: Option<RasterizedPreview>,
}

#[cfg(not(target_arch = "wasm32"))]
struct WorkerShared {
    pending: Vec<WorkerJob>,
    active: Option<(u64, PreviewKey)>,
    completed: std::collections::VecDeque<WorkerResult>,
    /// Held only while jobs are queued or running; cleared before sleeping so the worker never
    /// creates a reference cycle with `egui::Context` (whose `data` owns `WorkerHandle`).
    repaint_ctx: Option<Context>,
    closed: bool,
}

#[cfg(not(target_arch = "wasm32"))]
struct WorkerHandle {
    shared: Arc<(Mutex<WorkerShared>, std::sync::Condvar)>,
}

#[cfg(not(target_arch = "wasm32"))]
impl WorkerHandle {
    fn spawn() -> Option<Self> {
        Self::spawn_drawing(draw_job)
    }

    /// A worker that draws each job with `draw`.
    fn spawn_drawing(draw: fn(&WorkerJob) -> Option<RasterizedPreview>) -> Option<Self> {
        let shared = Arc::new((
            Mutex::new(WorkerShared {
                pending: Vec::new(),
                active: None,
                completed: std::collections::VecDeque::new(),
                repaint_ctx: None,
                closed: false,
            }),
            std::sync::Condvar::new(),
        ));
        let worker_shared = shared.clone();
        let spawned = std::thread::Builder::new().name("font-preview".into()).spawn(move || {
            worker_loop(&worker_shared, draw);
        });
        spawned.ok().map(|_| Self { shared })
    }

    fn replace_pending(&self, mut jobs: Vec<WorkerJob>, ctx: Option<Context>) {
        if let Ok(mut state) = self.shared.0.lock() {
            if let Some((active_gen, active_key)) = &state.active {
                jobs.retain(|job| !(job.generation == *active_gen && &job.key == active_key));
            }
            // Skip jobs whose completed result is already waiting to be drained.
            if !state.completed.is_empty() {
                let done = &state.completed;
                jobs.retain(|job| !done.iter().any(|r| r.generation == job.generation && r.key == job.key));
            }
            state.pending = jobs;
            if state.pending.is_empty() {
                if state.active.is_none() {
                    state.repaint_ctx = None;
                }
            } else {
                state.repaint_ctx = ctx;
                self.shared.1.notify_one();
            }
        }
    }

    fn drain_completed(&self, max_count: usize) -> (Vec<WorkerResult>, bool) {
        let Ok(mut state) = self.shared.0.lock() else { return (Vec::new(), false) };
        let take = state.completed.len().min(max_count);
        let mut out = Vec::with_capacity(take);
        for _ in 0..take {
            if let Some(item) = state.completed.pop_front() {
                out.push(item);
            }
        }
        (out, !state.completed.is_empty())
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for WorkerHandle {
    fn drop(&mut self) {
        if let Ok(mut state) = self.shared.0.lock() {
            state.closed = true;
            state.pending.clear();
            state.repaint_ctx = None;
            self.shared.1.notify_one();
        }
    }
}

/// Reads a job's font file and draws its name.
#[cfg(not(target_arch = "wasm32"))]
fn draw_job(job: &WorkerJob) -> Option<RasterizedPreview> {
    let bytes = solidcraft_engine::sketch::preview_font_bytes(&job.path, job.index, &job.text, MAX_PREVIEW_FONT_BYTES)?;
    rasterize_preview(
        &bytes,
        job.index,
        &job.text,
        job.config.font_size_px(),
        job.config.cell_w_px,
        job.config.cell_h_px,
        job.config.ppp(),
        job.config.transfer(),
    )
}

#[cfg(not(target_arch = "wasm32"))]
fn worker_loop(shared: &(Mutex<WorkerShared>, std::sync::Condvar), draw: fn(&WorkerJob) -> Option<RasterizedPreview>) {
    loop {
        let job = {
            let Ok(mut guard) = shared.0.lock() else { return };
            while !guard.closed && guard.pending.is_empty() {
                // Never hold a `Context` reference while waiting.
                guard.repaint_ctx = None;
                let Ok(next) = shared.1.wait(guard) else { return };
                guard = next;
            }
            if guard.closed {
                return;
            }
            // Pop from the front so visible rows (queued before overscan) rasterise first.
            let job = guard.pending.remove(0);
            guard.active = Some((job.generation, job.key.clone()));
            job
        };
        // An installed font can be damaged in a way its libraries panic on: that name stays in the
        // interface font, and the worker goes on to the next one (#39881).
        let preview = std::panic::catch_unwind(|| draw(&job)).ok().flatten();
        let repaint = {
            let Ok(mut guard) = shared.0.lock() else { return };
            guard.active = None;
            if guard.closed {
                guard.repaint_ctx = None;
                return;
            }
            guard.completed.push_back(WorkerResult { generation: job.generation, key: job.key, preview });
            if guard.pending.is_empty() { guard.repaint_ctx.take() } else { guard.repaint_ctx.clone() }
        };
        if let Some(ctx) = repaint {
            ctx.request_repaint();
        }
    }
}

struct FontPreviewState {
    config: Option<AtlasConfig>,
    generation: u64,
    tick: u64,
    texture: Option<TextureHandle>,
    slots: Vec<AtlasSlot>,
    by_key: HashMap<PreviewKey, usize>,
    fallbacks: HashSet<PreviewKey>,
    #[cfg(not(target_arch = "wasm32"))]
    worker: Option<WorkerHandle>,
    #[cfg(not(target_arch = "wasm32"))]
    worker_failed: bool,
}

impl Default for FontPreviewState {
    fn default() -> Self {
        Self {
            config: None,
            generation: 0,
            tick: 0,
            texture: None,
            slots: (0..ATLAS_SLOTS).map(|_| AtlasSlot { key: None, width_px: 0, height_px: 0, truncated: false, last_used: 0 }).collect(),
            by_key: HashMap::new(),
            fallbacks: HashSet::new(),
            #[cfg(not(target_arch = "wasm32"))]
            worker: None,
            #[cfg(not(target_arch = "wasm32"))]
            worker_failed: false,
        }
    }
}

impl FontPreviewState {
    fn ensure_config(&mut self, config: AtlasConfig) {
        if self.config == Some(config) {
            return;
        }
        self.config = Some(config);
        self.generation = self.generation.wrapping_add(1);
        self.texture = None;
        self.by_key.clear();
        self.fallbacks.clear();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(worker) = &self.worker {
            worker.replace_pending(Vec::new(), None);
        }
        for slot in &mut self.slots {
            slot.key = None;
            slot.width_px = 0;
            slot.height_px = 0;
            slot.truncated = false;
            slot.last_used = 0;
        }
    }

    fn ensure_texture(&mut self, ctx: &Context, config: AtlasConfig) -> &mut TextureHandle {
        self.texture.get_or_insert_with(|| {
            let image = ColorImage::filled(config.atlas_size(), Color32::TRANSPARENT);
            ctx.load_texture("solidcraft_font_preview_atlas", image, TextureOptions::LINEAR)
        })
    }

    fn insert_preview(&mut self, ctx: &Context, config: AtlasConfig, key: PreviewKey, preview: RasterizedPreview) -> Option<usize> {
        let slot_index = if let Some(&existing) = self.by_key.get(&key) {
            existing
        } else if let Some(empty) = self.slots.iter().position(|slot| slot.key.is_none()) {
            empty
        } else {
            let (evict_idx, _) = self.slots.iter().enumerate().min_by_key(|(_, slot)| slot.last_used)?;
            if let Some(old_key) = self.slots.get(evict_idx).and_then(|s| s.key.clone()) {
                self.by_key.remove(&old_key);
            }
            evict_idx
        };

        let stride_x = config.stride_x();
        let stride_y = config.stride_y();
        let copy_w = preview.width_px.min(config.cell_w_px);
        let copy_h = preview.height_px.min(config.cell_h_px);
        let mut cell_pixels = vec![Color32::TRANSPARENT; stride_x.saturating_mul(stride_y)];
        for y in 0..copy_h {
            let src_start = y * preview.width_px;
            let dst_start = (y + CELL_GUTTER) * stride_x + CELL_GUTTER;
            if let (Some(src), Some(dst)) = (preview.pixels.get(src_start..src_start + copy_w), cell_pixels.get_mut(dst_start..dst_start + copy_w)) {
                dst.copy_from_slice(src);
            }
        }
        let cell = ColorImage::new([stride_x, stride_y], cell_pixels);
        let col = slot_index % ATLAS_COLS;
        let row = slot_index / ATLAS_COLS;
        let texture = self.ensure_texture(ctx, config);
        texture.set_partial([col * stride_x, row * stride_y], cell, TextureOptions::LINEAR);

        self.tick = self.tick.wrapping_add(1);
        if let Some(slot) = self.slots.get_mut(slot_index) {
            slot.key = Some(key.clone());
            slot.width_px = copy_w;
            slot.height_px = copy_h;
            slot.truncated = preview.truncated || preview.width_px > config.cell_w_px;
            slot.last_used = self.tick;
        }
        self.by_key.insert(key, slot_index);
        Some(slot_index)
    }

    fn record_fallback(&mut self, key: PreviewKey) {
        if self.fallbacks.len() >= MAX_FALLBACK_ENTRIES {
            self.fallbacks.clear();
        }
        self.fallbacks.insert(key);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn drain_worker(&mut self, ctx: &Context, config: AtlasConfig) {
        let Some(worker) = &self.worker else { return };
        let (results, more) = worker.drain_completed(MAX_UPLOADS_PER_FRAME);
        for result in results {
            if result.generation != self.generation {
                continue;
            }
            match result.preview {
                Some(preview) => {
                    self.insert_preview(ctx, config, result.key, preview);
                }
                None => {
                    self.record_fallback(result.key);
                }
            }
        }
        if more {
            ctx.request_repaint();
        }
    }

    fn lookup_uv(&mut self, config: AtlasConfig, key: &PreviewKey) -> Option<(egui::TextureId, Rect, Vec2, bool)> {
        let &slot_index = self.by_key.get(key)?;
        self.tick = self.tick.wrapping_add(1);
        let slot = self.slots.get_mut(slot_index)?;
        slot.last_used = self.tick;
        let texture_id = self.texture.as_ref()?.id();
        let [atlas_w, atlas_h] = config.atlas_size();
        if atlas_w == 0 || atlas_h == 0 || slot.width_px == 0 || slot.height_px == 0 {
            return None;
        }
        let col = slot_index % ATLAS_COLS;
        let row = slot_index / ATLAS_COLS;
        let x0 = (col * config.stride_x() + CELL_GUTTER) as f32 / atlas_w as f32;
        let y0 = (row * config.stride_y() + CELL_GUTTER) as f32 / atlas_h as f32;
        let x1 = (col * config.stride_x() + CELL_GUTTER + slot.width_px) as f32 / atlas_w as f32;
        let y1 = (row * config.stride_y() + CELL_GUTTER + slot.height_px) as f32 / atlas_h as f32;
        let ppp = config.ppp();
        let size_pt = vec2(slot.width_px as f32 / ppp, slot.height_px as f32 / ppp);
        Some((texture_id, Rect::from_min_max(pos2(x0, y0), pos2(x1, y1)), size_pt, slot.truncated))
    }
}

fn cache_id() -> egui::Id {
    egui::Id::unique("solidcraft_font_preview_cache")
}

fn shared_state(ctx: &Context) -> Arc<Mutex<FontPreviewState>> {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Arc<Mutex<FontPreviewState>>>(cache_id()).clone())
}

/// Per-frame dropdown preview painter passed into `ui_kit::searchable_dropdown*`.
pub(crate) struct FontDropdownPreview {
    builtin: BuiltinFont,
    /// The family in use, as it is saved (empty: the built-in font): two families may be shown by
    /// one name.
    current: String,
    state: Arc<Mutex<FontPreviewState>>,
    config: Option<AtlasConfig>,
    #[cfg(not(target_arch = "wasm32"))]
    wanted_visible: Vec<(PreviewKey, String, PathBuf, u32)>,
    #[cfg(not(target_arch = "wasm32"))]
    wanted_prefetch: Vec<(PreviewKey, String, PathBuf, u32)>,
}

impl FontDropdownPreview {
    pub(crate) fn new(ctx: &Context, builtin: BuiltinFont, current: &str) -> Self {
        Self {
            builtin,
            current: current.to_owned(),
            state: shared_state(ctx),
            config: None,
            #[cfg(not(target_arch = "wasm32"))]
            wanted_visible: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            wanted_prefetch: Vec::new(),
        }
    }

    fn resolve_option(&self, option: &crate::ui_kit::SearchOption<'_>) -> Option<(PreviewKey, &'static str, PreviewSource)> {
        let builtin_sketch = solidcraft_engine::sketch::DEFAULT_FONT_FAMILY;
        if option.value.is_empty() {
            return match self.builtin {
                BuiltinFont::Sketch => {
                    let bytes = solidcraft_engine::sketch::default_font_bytes();
                    Some((PreviewKey::BuiltinLiberation, builtin_sketch, PreviewSource::Static { bytes, index: 0 }))
                }
                BuiltinFont::Interface => {
                    Some((PreviewKey::BuiltinPlexSans, "IBM Plex Sans", PreviewSource::Static { bytes: solidcraft_look::fonts::PLEX_SANS, index: 0 }))
                }
                BuiltinFont::Weld => None,
            };
        }
        if self.builtin == BuiltinFont::Weld {
            if option.value == "Proportional" {
                return None;
            }
            if option.value == "Monospace" {
                return Some((
                    PreviewKey::BuiltinPlexMono,
                    "Monospace",
                    PreviewSource::Static { bytes: solidcraft_look::fonts::PLEX_MONO, index: 0 },
                ));
            }
        }
        if option.value == builtin_sketch {
            let bytes = solidcraft_engine::sketch::default_font_bytes();
            return Some((PreviewKey::BuiltinLiberation, builtin_sketch, PreviewSource::Static { bytes, index: 0 }));
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let family = crate::sketch_text::installed_family(option.value)?;
            let key = if option.label == option.value {
                PreviewKey::Installed(option.value.to_owned())
            } else {
                PreviewKey::Renamed { family: option.value.to_owned(), shown: option.label.to_owned() }
            };
            Some((key, "", PreviewSource::File { path: family.path.clone(), index: family.index }))
        }
        #[cfg(target_arch = "wasm32")]
        None
    }

    fn resolve_or_enqueue(
        &mut self,
        ctx: &Context,
        key: PreviewKey,
        text: &str,
        source: PreviewSource,
        visible: bool,
    ) -> Option<(egui::TextureId, Rect, Vec2, bool)> {
        let config = self.config?;
        let Ok(mut state) = self.state.lock() else { return None };
        if let Some(hit) = state.lookup_uv(config, &key) {
            return Some(hit);
        }
        if state.fallbacks.contains(&key) {
            return None;
        }
        match source {
            PreviewSource::Static { bytes, index } => {
                // Built-in fonts (1–2 faces total) rasterise immediately from static bytes on both
                // desktop and wasm32, then live in the atlas for the rest of the session.
                match rasterize_preview(
                    bytes,
                    index,
                    text,
                    config.font_size_px(),
                    config.cell_w_px,
                    config.cell_h_px,
                    config.ppp(),
                    config.transfer(),
                ) {
                    Some(preview) => {
                        state.insert_preview(ctx, config, key.clone(), preview);
                        state.lookup_uv(config, &key)
                    }
                    None => {
                        state.record_fallback(key);
                        None
                    }
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            PreviewSource::File { path, index } => {
                let target = if visible { &mut self.wanted_visible } else { &mut self.wanted_prefetch };
                if !target.iter().any(|(k, _, _, _)| k == &key) {
                    target.push((key, text.to_owned(), path, index));
                }
                None
            }
        }
    }
}

impl crate::ui_kit::SearchRowPainter for FontDropdownPreview {
    fn is_current(&self, option: &crate::ui_kit::SearchOption<'_>) -> Option<bool> {
        Some(option.value == self.current)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn also_found(&self, option: &crate::ui_kit::SearchOption<'_>, query: &str) -> bool {
        crate::sketch_text::installed_family(option.value).is_some_and(|family| family.is_called(query))
    }

    fn begin(&mut self, ui: &Ui, row_size: Vec2) {
        let config = AtlasConfig::from_ui(ui, row_size);
        self.config = Some(config);
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.wanted_visible.clear();
            self.wanted_prefetch.clear();
        }
        if let Ok(mut state) = self.state.lock() {
            state.ensure_config(config);
            #[cfg(not(target_arch = "wasm32"))]
            state.drain_worker(ui.ctx(), config);
        }
    }

    fn paint_row(&mut self, ui: &mut Ui, rect: Rect, option: &crate::ui_kit::SearchOption<'_>, ink: Color32) -> crate::ui_kit::SearchRowPaint {
        use crate::ui_kit::SearchRowPaint;
        let Some((key, static_sample, source)) = self.resolve_option(option) else {
            return SearchRowPaint::Fallback;
        };
        let sample = if static_sample.is_empty() { option.label } else { static_sample };
        let Some((texture_id, uv, preview_size, raster_truncated)) = self.resolve_or_enqueue(ui.ctx(), key, sample, source, true) else {
            return SearchRowPaint::Fallback;
        };
        let ppp = ui.ctx().pixels_per_point().clamp(0.5, 4.0);
        let snap = |v: f32| (v * ppp).round() / ppp;
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
        let (preview_w, preview_h) = (preview_size.x, preview_size.y);
        let quad_top = snap(rect.center().y - preview_h * 0.5);

        // When a built-in label carries a localized prefix/suffix (for example,
        // `Liberation Sans (built-in)` or `Liberation Sans（内蔵）`), render the family name in its
        // own typeface and keep the surrounding localized tag in the crisp UI font.
        if !static_sample.is_empty()
            && option.label != static_sample
            && let Some(pos) = option.label.find(static_sample)
        {
            let prefix = &option.label[..pos];
            let suffix = &option.label[pos + static_sample.len()..];
            let ui_font = egui::TextStyle::Button.resolve(ui.style());
            let mut cursor_x = rect.left();
            if !prefix.is_empty() {
                let prefix_galley = ui.painter().layout_no_wrap(prefix.to_owned(), ui_font.clone(), ink);
                let prefix_w = prefix_galley.size().x;
                let prefix_rect = Rect::from_min_max(pos2(cursor_x, rect.top()), pos2((cursor_x + prefix_w).min(rect.right()), rect.bottom()));
                crate::ui_kit::paint_text(ui, prefix_rect, prefix, ui_font.clone(), ink, false);
                cursor_x += prefix_w;
            }
            let min = pos2(snap(cursor_x), quad_top);
            let quad = Rect::from_min_size(min, preview_size);
            painter.image(texture_id, quad, uv, ink);
            cursor_x += preview_w;
            let mut truncated = raster_truncated || cursor_x > rect.right() + 0.5;
            if !suffix.is_empty() {
                if cursor_x < rect.right() {
                    let suffix_w = ui.painter().layout_no_wrap(suffix.to_owned(), ui_font.clone(), ink).size().x;
                    truncated |= cursor_x + suffix_w > rect.right() + 0.5;
                    let suffix_rect = Rect::from_min_max(pos2(cursor_x, rect.top()), pos2(rect.right(), rect.bottom()));
                    crate::ui_kit::paint_text(ui, suffix_rect, suffix, ui_font, ink, false);
                } else {
                    truncated = true;
                }
            }
            return if truncated { SearchRowPaint::PaintedTruncated } else { SearchRowPaint::Painted };
        }

        let min = pos2(snap(rect.left()), quad_top);
        let quad = Rect::from_min_size(min, preview_size);
        painter.image(texture_id, quad, uv, ink);
        if raster_truncated || preview_w > rect.width() + 0.5 { SearchRowPaint::PaintedTruncated } else { SearchRowPaint::Painted }
    }

    fn prefetch(&mut self, option: &crate::ui_kit::SearchOption<'_>) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((key, static_sample, PreviewSource::File { path, index })) = self.resolve_option(option) {
            let sample = if static_sample.is_empty() { option.label } else { static_sample };
            let Ok(state) = self.state.lock() else { return };
            if !state.by_key.contains_key(&key)
                && !state.fallbacks.contains(&key)
                && !self.wanted_visible.iter().any(|(k, _, _, _)| k == &key)
                && !self.wanted_prefetch.iter().any(|(k, _, _, _)| k == &key)
            {
                self.wanted_prefetch.push((key, sample.to_owned(), path, index));
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = option;
    }

    fn end(&mut self, ctx: &Context) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Some(config) = self.config else { return };
            if self.wanted_visible.is_empty() && self.wanted_prefetch.is_empty() {
                return;
            }
            let Ok(mut state) = self.state.lock() else { return };
            if state.worker.is_none() && !state.worker_failed {
                match WorkerHandle::spawn() {
                    Some(handle) => state.worker = Some(handle),
                    None => {
                        state.worker_failed = true;
                        return;
                    }
                }
            }
            let generation = state.generation;
            let mut jobs = Vec::with_capacity((self.wanted_visible.len() + self.wanted_prefetch.len()).min(MAX_PENDING_JOBS));
            let mut queued = HashSet::new();
            for (key, text, path, index) in self.wanted_visible.drain(..).chain(self.wanted_prefetch.drain(..)) {
                if jobs.len() >= MAX_PENDING_JOBS {
                    break;
                }
                if state.by_key.contains_key(&key) || state.fallbacks.contains(&key) || !queued.insert(key.clone()) {
                    continue;
                }
                jobs.push(WorkerJob { generation, key, text, path, index, config });
            }
            if let Some(worker) = &state.worker {
                let notify_ctx = (!jobs.is_empty()).then(|| ctx.clone());
                worker.replace_pending(jobs, notify_ctx);
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = ctx;
    }
}

/// Collects `ttf_parser` glyph outlines directly into a `tiny_skia::PathBuilder`, flipping Y from
/// font space (Y-up) into screen space (Y-down).
struct OutlineCollector {
    builder: tiny_skia::PathBuilder,
    ox: f32,
    oy: f32,
}

impl ttf_parser::OutlineBuilder for OutlineCollector {
    fn move_to(&mut self, x: f32, y: f32) {
        self.builder.move_to(self.ox + x, self.oy - y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.builder.line_to(self.ox + x, self.oy - y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.builder.quad_to(self.ox + x1, self.oy - y1, self.ox + x, self.oy - y);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.builder.cubic_to(self.ox + x1, self.oy - y1, self.ox + x2, self.oy - y2, self.ox + x, self.oy - y);
    }

    fn close(&mut self) {
        self.builder.close();
    }
}

/// Shapes `text` with `harfrust`, outlines it with `ttf_parser`, and rasterises a single
/// anti-aliased premultiplied white-alpha preview strip using `tiny_skia::Mask` and egui's
/// `transfer` function. Returns `None` for symbol-only, non-covering, degenerate, or malformed
/// fonts so callers fall back cleanly to the UI font.
#[allow(clippy::too_many_arguments)]
pub(crate) fn rasterize_preview(
    bytes: &[u8],
    index: u32,
    text: &str,
    font_size_px: f32,
    max_w_px: usize,
    cell_h_px: usize,
    ppp: f32,
    transfer: FontColorTransferFunction,
) -> Option<RasterizedPreview> {
    if text.trim().is_empty() || !font_size_px.is_finite() || font_size_px <= 0.0 || max_w_px == 0 || cell_h_px == 0 || !ppp.is_finite() || ppp <= 0.0
    {
        return None;
    }
    if !solidcraft_engine::sketch::face_suitable_for_preview(bytes, index, text) {
        return None;
    }
    let mut face = ttf_parser::Face::parse(bytes, index).ok()?;
    let upem = f32::from(face.units_per_em());
    if !upem.is_finite() || upem <= 0.0 {
        return None;
    }

    // Normalise variable fonts to upright Regular (wght=400, ital=0, slnt=0) so faces whose default
    // coordinate is Thin or Hairline remain legible in the picker.
    let mut hr_variations: Vec<(harfrust::Tag, f32)> = Vec::new();
    let axes: Vec<_> = face.variation_axes().into_iter().collect();
    for axis in axes {
        let target: Option<f32> = match &axis.tag.to_bytes() {
            b"wght" => Some(400.0_f32),
            b"ital" | b"slnt" => Some(0.0_f32),
            _ => None,
        };
        if let Some(want) = target {
            let clamped = want.clamp(axis.min_value, axis.max_value);
            if face.set_variation(axis.tag, clamped).is_some() {
                hr_variations.push((harfrust::Tag::new(&axis.tag.to_bytes()), clamped));
            }
        }
    }

    let hr_font = harfrust::FontRef::from_index(bytes, index).ok()?;
    let shaper_data = harfrust::ShaperData::new(&hr_font);
    let instance = (!hr_variations.is_empty()).then(|| harfrust::ShaperInstance::from_variations(&hr_font, hr_variations.iter().copied()));
    let shaper = shaper_data.shaper(&hr_font).instance(instance.as_ref()).build();
    let mut buffer = harfrust::UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();
    let shaped = shaper.shape(buffer, harfrust::ShapeOptions::default());

    let infos = shaped.glyph_infos();
    let positions = shaped.glyph_positions();
    if infos.is_empty() || infos.len() > MAX_PREVIEW_GLYPHS {
        return None;
    }

    let mut collector = OutlineCollector { builder: tiny_skia::PathBuilder::new(), ox: 0.0, oy: 0.0 };
    let mut pen_x = 0.0_f32;
    let mut pen_y = 0.0_f32;
    for (info, pos) in infos.iter().zip(positions) {
        if info.glyph_id == 0 {
            return None;
        }
        let gid = ttf_parser::GlyphId(u16::try_from(info.glyph_id).ok()?);
        collector.ox = pen_x + pos.x_offset as f32;
        collector.oy = -(pen_y + pos.y_offset as f32);
        let _ = face.outline_glyph(gid, &mut collector);
        pen_x += pos.x_advance as f32;
        pen_y += pos.y_advance as f32;
    }

    let path = collector.builder.finish()?;
    let bounds = path.bounds();
    if !bounds.width().is_finite() || !bounds.height().is_finite() || bounds.width() <= 0.0 || bounds.height() <= 0.0 {
        return None;
    }

    let usable_h = (cell_h_px as f32 - 2.0).max(1.0);
    let base_scale = font_size_px / upem;
    // Measure actual ink ascender above the baseline (and x-height when present): multi-script
    // faces (e.g. Arabic-primary fonts like Jomhuria or Katibeh) often draw Latin capitals at only
    // 40-50% of `upem` with a low lowercase x-height, making them look tiny at raw
    // `font_size_px / upem`. Boost undersized faces toward a comfortable optical height while
    // keeping standard Latin faces proportional and clamping to the cell's usable height.
    let actual_asc = (-bounds.top()).max(0.0);
    let x_height = face.x_height().filter(|&h| h > 0).map(f32::from);
    let low_x_ratio = x_height.is_some_and(|xh| actual_asc > 0.0 && xh / actual_asc < 0.72);
    let mut scale = if actual_asc > 0.0 && actual_asc < upem * 0.60 {
        let target_cap_px = font_size_px * if low_x_ratio { 0.85 } else { 0.78 };
        (target_cap_px / actual_asc).clamp(base_scale, base_scale * 2.4)
    } else {
        base_scale
    };
    if bounds.height() * scale > usable_h {
        scale = usable_h / bounds.height();
    }
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }

    // Optically centre the ink's cap height inside the cell (matching `ui_kit::paint_text`),
    // clamping so tall swash/script faces never clip vertically.
    let cap_h = if actual_asc > 0.0 {
        actual_asc.min(face.capital_height().filter(|&h| h > 0).map(f32::from).unwrap_or(actual_asc))
    } else {
        face.capital_height().filter(|&h| h > 0).map(f32::from).unwrap_or(upem * 0.7)
    };
    let mut baseline_y = (cell_h_px as f32 + cap_h * scale) * 0.5;
    let top_min = 1.0 - bounds.top() * scale;
    let bottom_max = (cell_h_px as f32 - 1.0) - bounds.bottom() * scale;
    if top_min <= bottom_max {
        baseline_y = baseline_y.clamp(top_min, bottom_max);
    } else {
        baseline_y = (top_min + bottom_max) * 0.5;
    }
    baseline_y = baseline_y.round();

    let origin_x = (-bounds.left() * scale).max(0.0).ceil();
    let content_w = (origin_x + bounds.right().max(pen_x) * scale).ceil();
    if !content_w.is_finite() || content_w <= 0.0 {
        return None;
    }
    let content_w_px = content_w as usize;
    let overflow = content_w_px > max_w_px;
    let out_w = content_w_px.clamp(1, max_w_px);

    let mut mask = tiny_skia::Mask::new(u32::try_from(out_w).ok()?, u32::try_from(cell_h_px).ok()?)?;
    let transform = tiny_skia::Transform::from_scale(scale, scale).post_translate(origin_x, baseline_y);
    mask.fill_path(&path, tiny_skia::FillRule::Winding, true, transform);

    let fade_px = if overflow { ((Tokens::get().space_12 * ppp).round() as usize).clamp(4, out_w) } else { 0 };
    let data = mask.data();
    let mut pixels = Vec::with_capacity(out_w.checked_mul(cell_h_px)?);
    for row in 0..cell_h_px {
        let row_offset = row * out_w;
        for col in 0..out_w {
            let cov_u8 = *data.get(row_offset + col)?;
            let mut cov = f32::from(cov_u8) / 255.0;
            if fade_px > 0 && col + fade_px >= out_w {
                let remaining = out_w - col;
                cov *= (remaining as f32 / fade_px as f32).clamp(0.0, 1.0);
            }
            pixels.push(transfer.color_from_coverage(cov));
        }
    }
    Some(RasterizedPreview { width_px: out_w, height_px: cell_h_px, truncated: overflow, pixels })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_builtin_fonts_rasterize_cleanly_in_both_themes() {
        let liberation = solidcraft_engine::sketch::default_font_bytes();
        let plex = solidcraft_look::fonts::PLEX_SANS;
        let mono = solidcraft_look::fonts::PLEX_MONO;
        for (label, bytes) in [("Liberation Sans", liberation), ("IBM Plex Sans", plex), ("Monospace", mono)] {
            for transfer in [FontColorTransferFunction::DARK_MODE_DEFAULT, FontColorTransferFunction::LIGHT_MODE_DEFAULT] {
                let out = rasterize_preview(bytes, 0, label, 24.0, 510, 48, 2.0, transfer)
                    .unwrap_or_else(|| panic!("{label} should rasterize with {transfer:?}"));
                assert!(out.width_px > 10 && out.width_px <= 510);
                assert_eq!(out.height_px, 48);
                assert_eq!(out.pixels.len(), out.width_px * out.height_px);
                assert!(out.pixels.iter().any(|p| p.a() > 200), "{label} must draw visible ink");
            }
        }
    }

    #[test]
    fn dark_transfer_function_boosts_mid_coverage_over_light_mode() {
        let bytes = solidcraft_engine::sketch::default_font_bytes();
        let dark = rasterize_preview(bytes, 0, "Liberation Sans", 24.0, 510, 48, 2.0, FontColorTransferFunction::DARK_MODE_DEFAULT).unwrap();
        let light = rasterize_preview(bytes, 0, "Liberation Sans", 24.0, 510, 48, 2.0, FontColorTransferFunction::LIGHT_MODE_DEFAULT).unwrap();
        let dark_sum: u64 = dark.pixels.iter().map(|p| u64::from(p.a())).sum();
        let light_sum: u64 = light.pixels.iter().map(|p| u64::from(p.a())).sum();
        assert!(dark_sum > light_sum, "dark mode transfer (2c - c^2) should boost anti-aliased edge coverage: {dark_sum} vs {light_sum}");
    }

    #[test]
    fn malformed_and_missing_glyph_inputs_fall_back_without_panicking() {
        let bytes = solidcraft_engine::sketch::default_font_bytes();
        assert!(rasterize_preview(b"not a font", 0, "Arial", 24.0, 200, 48, 2.0, FontColorTransferFunction::Off).is_none());
        assert!(rasterize_preview(bytes, 99, "Liberation Sans", 24.0, 200, 48, 2.0, FontColorTransferFunction::Off).is_none());
        assert!(rasterize_preview(bytes, 0, "", 24.0, 200, 48, 2.0, FontColorTransferFunction::Off).is_none());
        assert!(rasterize_preview(bytes, 0, "Liberation Sans", f32::NAN, 200, 48, 2.0, FontColorTransferFunction::Off).is_none());
        assert!(rasterize_preview(bytes, 0, "Liberation Sans", 24.0, 0, 48, 2.0, FontColorTransferFunction::Off).is_none());
        // Characters Liberation Sans does not cover must fall back cleanly instead of drawing tofu.
        assert!(rasterize_preview(bytes, 0, "日本語フォント", 24.0, 200, 48, 2.0, FontColorTransferFunction::Off).is_none());
    }

    #[test]
    fn long_name_fades_smoothly_at_the_right_edge_without_overflowing_cell() {
        let bytes = solidcraft_engine::sketch::default_font_bytes();
        let out =
            rasterize_preview(bytes, 0, "An Extraordinarily Long Font Family Name", 24.0, 100, 48, 1.0, FontColorTransferFunction::Off).unwrap();
        assert_eq!(out.width_px, 100);
        assert!(out.truncated, "overflowed raster strip must record truncation for hover tooltip");
        // Rightmost column must be strongly faded compared to interior ink.
        let right_max = (0..out.height_px).map(|y| out.pixels[y * out.width_px + (out.width_px - 1)].a()).max().unwrap_or(0);
        assert!(right_max <= 40, "rightmost column should fade out, got alpha={right_max}");
    }

    #[test]
    fn undersized_cap_height_fonts_normalize_up_to_readable_proportion() {
        // The height of the capital H drawn from `bytes`, in pixels of a 48 px cell.
        let ink_height = |bytes: &[u8]| {
            let out = rasterize_preview(bytes, 0, "H", 24.0, 510, 48, 2.0, FontColorTransferFunction::Off).unwrap();
            let inked: Vec<usize> = (0..out.height_px).filter(|y| (0..out.width_px).any(|x| out.pixels[y * out.width_px + x].a() > 64)).collect();
            assert!(inked[0] > 0 && inked[inked.len() - 1] < out.height_px - 1, "the letter is cut off");
            inked.len() as f32
        };
        // Liberation Sans, and the same letters in a font whose em is that much larger that the
        // capital H reaches only 40% of it (as in Arabic-primary faces like Jomhuria).
        let bytes = solidcraft_engine::sketch::default_font_bytes();
        let face = ttf_parser::Face::parse(bytes, 0).unwrap();
        let cap = f32::from(face.glyph_bounding_box(face.glyph_index('H').unwrap()).unwrap().y_max);
        let upem = (cap / 0.4).round() as u16;
        let head = face.raw_face().table(ttf_parser::Tag::from_bytes(b"head")).unwrap();
        let units_per_em = head.as_ptr() as usize - bytes.as_ptr() as usize + 18;
        let mut small = bytes.to_vec();
        small[units_per_em..units_per_em + 2].copy_from_slice(&upem.to_be_bytes());
        assert_eq!(ttf_parser::Face::parse(&small, 0).unwrap().units_per_em(), upem);
        // Drawn at its own size it would be 40% of 24 px high, which is hard to read.
        let (unscaled, drawn, normal) = (0.4 * 24.0, ink_height(&small), ink_height(bytes));
        assert!(drawn > unscaled * 1.5, "{drawn} px is hardly more than the {unscaled} px of its own size");
        assert!(drawn < normal * 1.3, "{drawn} px stands out beside the {normal} px of Liberation Sans");
    }

    /// #39881: a font whose drawing panics stays in the interface font, and the worker still draws
    /// the next one in its own typeface.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_font_that_panics_leaves_the_next_ones_their_previews() {
        let path = std::env::temp_dir().join(format!("solidcraft-font-preview-{}.ttf", std::process::id()));
        let bytes = solidcraft_engine::sketch::default_font_bytes();
        std::fs::write(&path, bytes).unwrap();
        let config = AtlasConfig {
            transfer_kind: 0,
            transfer_gamma_bits: 0,
            ppp_bits: 1.0_f32.to_bits(),
            font_size_bits: 12.0_f32.to_bits(),
            cell_w_px: 200,
            cell_h_px: 24,
        };
        let job = |name: &str| WorkerJob {
            generation: 1,
            key: PreviewKey::Installed(name.to_owned()),
            text: name.to_owned(),
            path: path.clone(),
            index: 0,
            config,
        };
        let worker = WorkerHandle::spawn_drawing(|job| if job.text == "Damaged" { panic!("a damaged font") } else { draw_job(job) }).unwrap();
        worker.replace_pending(vec![job("Damaged"), job("Liberation Sans")], None);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let mut results = Vec::new();
        while results.len() < 2 && std::time::Instant::now() < until {
            results.extend(worker.drain_completed(2).0);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let _ = std::fs::remove_file(&path);
        assert_eq!(results.len(), 2, "the worker stopped at the damaged font");
        assert!(results[0].key == PreviewKey::Installed("Damaged".into()) && results[0].preview.is_none());
        let want = rasterize_preview(bytes, 0, "Liberation Sans", 12.0, 200, 24, 1.0, FontColorTransferFunction::Off).unwrap();
        assert!(results[1].preview.as_ref().is_some_and(|p| p.pixels == want.pixels), "drawn in its own typeface");
    }

    #[test]
    fn lru_atlas_evicts_least_recently_used_slot_when_full() {
        let ctx = Context::default();
        let mut state = FontPreviewState::default();
        let config = AtlasConfig {
            transfer_kind: 0,
            transfer_gamma_bits: 0,
            ppp_bits: 1.0_f32.to_bits(),
            font_size_bits: 12.0_f32.to_bits(),
            cell_w_px: 32,
            cell_h_px: 16,
        };
        state.ensure_config(config);
        let dummy = || RasterizedPreview { width_px: 8, height_px: 8, truncated: false, pixels: vec![Color32::TRANSPARENT; 64] };
        for i in 0..ATLAS_SLOTS {
            state.insert_preview(&ctx, config, PreviewKey::Installed(format!("Font {i}")), dummy());
        }
        // Touch Font 0 so Font 1 becomes the least recently used entry.
        assert!(state.lookup_uv(config, &PreviewKey::Installed("Font 0".into())).is_some());
        state.insert_preview(&ctx, config, PreviewKey::Installed("Font New".into()), dummy());
        assert_eq!(state.by_key.len(), ATLAS_SLOTS);
        assert!(state.by_key.contains_key(&PreviewKey::Installed("Font 0".into())));
        assert!(!state.by_key.contains_key(&PreviewKey::Installed("Font 1".into())), "LRU entry should be evicted");
        assert!(state.by_key.contains_key(&PreviewKey::Installed("Font New".into())));
    }
}
