//! Unified companion Section Picker sheet for Frame Member: lets users pick enclosed 2D section
//! areas from sketches in the active design OR from external DXF drawings and SolidCraft
//! design/part files (`.dxf`, `.sc`, `.scprt`, `.scasm`, `.solidcraft`, `.json`).
//!
//! Displays the sketch's enclosed areas on a zoomable/pannable 2D canvas (navigated through
//! `navigation::handle`), highlights hover/selection bidirectionally with an enclosed-areas list,
//! draws live CAD overall width and height dimensions around the combined selected areas, and
//! syncs selections straight into the Frame Member dialog.

use std::collections::BTreeSet;
use std::sync::Arc;

use cad_values::{Region2, Vec2 as CadVec2};
use egui::{Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Vec2, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::cmd::frame_profile_file::{
    self, DxfUnitMode, FileSectionFormat, FileSectionSketch, InspectedSectionFile, combined_bounds, default_section_label, inspect_path,
    inspect_session_sketches,
};
use solidcraft_engine::doc::frame::{self, Anchor, ProfileSource};
use solidcraft_engine::geom::Aabb2;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::sketch::Profile;
use solidcraft_theme::Tokens;
use solidcraft_viewport::Camera;

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::dialogs_frame::Member;
use crate::selection::{SelInput, SelectionExt as _};
use crate::tool_form::{Control, Field, render};
use crate::ui_kit::{self, list_picker};

/// Where the Frame Member dialog gets its cross-section.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SectionSource {
    /// Built-in parametric profile library (Bar, Rectangular Tube, I-Beam, ...).
    #[default]
    Builtin,
    /// A sketch inside the currently open design.
    Sketch,
    /// An external DXF drawing or SolidCraft design/part file.
    File,
}

impl SectionSource {
    pub const ALL: [Self; 3] = [Self::Builtin, Self::Sketch, Self::File];

    pub fn index(self) -> usize {
        match self {
            Self::Builtin => 0,
            Self::Sketch => 1,
            Self::File => 2,
        }
    }

    pub fn from_index(i: usize) -> Self {
        match i {
            1 => Self::Sketch,
            2 => Self::File,
            _ => Self::Builtin,
        }
    }
}

/// Supported file extensions for external frame sections.
pub const SECTION_FILE_EXTENSIONS: &[&str] = &["dxf", "sc", "scprt", "scasm", "solidcraft", "json"];

/// Polyline/triangulation sampling chord tolerance for 2D preview rendering (mm).
const DRAW_TOL_MM: f64 = 0.05;
/// Padding around fitted geometry so overall width/height dimensions never clip (fraction of span).
const FIT_PAD_FACTOR: f64 = 1.65;

/// Format a length in millimetres in the active design's units, rounded to 2 decimal places.
pub(crate) fn format_dim(doc: &solidcraft_engine::doc::Document, mm: f64) -> String {
    let (scale, u) = solidcraft_engine::doc::display_units::unit_scale(crate::length_input::unit(doc));
    let v = mm * scale;
    if !v.is_finite() {
        return format!("{v} {u}");
    }
    let v = if v.abs() < 0.005 { 0.0 } else { v };
    format!("{v:.2} {u}")
}

/// Cached tessellation of one enclosed region for smooth 60fps canvas painting.
#[derive(Clone, Debug)]
struct CachedRegion {
    fill_tris: Vec<[[f64; 2]; 3]>,
    outer: Vec<[f64; 2]>,
    holes: Vec<Vec<[f64; 2]>>,
}

impl CachedRegion {
    fn of(r: &Region2) -> Self {
        let fill_tris = r.triangulate(DRAW_TOL_MM).into_iter().map(|tri| tri.map(|p| [p.x, p.y])).collect();
        let outer = r.outer.polyline(DRAW_TOL_MM).iter().map(|p| [p.x, p.y]).collect();
        let holes = r.holes.iter().map(|h| h.polyline(DRAW_TOL_MM).iter().map(|p| [p.x, p.y]).collect()).collect();
        Self { fill_tris, outer, holes }
    }
}

/// Companion Section Picker state stored on `dialogs_frame::Member` (not saved in the document).
#[derive(Clone, Debug, Default)]
pub struct SectionPicker {
    /// Whether the companion Section Picker sheet is currently visible beside the dialog.
    pub open: bool,
    /// Deferred request from the dialog form to open the OS/web file picker this frame.
    pub request_file_pick: bool,
    /// Where the companion sheet was drawn last frame (used by `shell::navigator_clears`).
    pub(crate) window_rect: Option<Rect>,
    /// 2D canvas camera (managed via `navigation::handle`; `None` triggers an auto-fit).
    cam: Option<Camera>,
    /// Independent navigation drag state for the 2D canvas.
    nav: Box<crate::navigation::ViewDrag>,
    /// Hovered enclosed area index (shared between canvas and list).
    hovered: Option<usize>,
    /// Frame number of the last processed area toggle click so a multi-pass frame never
    /// double-toggles a single user click.
    last_click_frame: Option<u64>,

    // --- Current-design Sketch mode state ---
    /// Currently selected sketch feature id in the active design.
    pub design_sketch: Option<u64>,

    // --- External File mode state ---
    /// Token that guards asynchronous file picker callbacks for this dialog instance.
    token: Arc<()>,
    /// Last picked file path (for reloading when DXF units or layer filters change).
    pub file_path: Option<String>,
    /// Last loaded external file inspection result.
    pub loaded: Option<InspectedSectionFile>,
    /// Active sketch index inside `loaded.sketches`.
    pub file_sketch_idx: usize,
    /// Selected enclosed area indices in the active sketch of `loaded`.
    pub file_selected: BTreeSet<usize>,
    /// DXF unit override mode (`From file` by default).
    pub dxf_units: DxfUnitMode,
    /// Enabled DXF layer names (`None` = all layers enabled).
    pub enabled_layers: Option<BTreeSet<String>>,
    /// Error message from loading a file, if any.
    pub error: Option<String>,
    /// True when Edit Feature could not reload the original source file or saved selection.
    pub source_missing: bool,
    /// True when Edit Feature read the source file but its areas at the saved selection are no
    /// longer the saved section: the saved section is shown and kept until the user re-picks.
    pub source_changed: bool,
    /// Original `ProfileSource` preserved during Edit Feature fallback so saving an unrelated edit
    /// (such as angle or offset) does not overwrite the source path/filter while a file is offline.
    saved_origin: Option<ProfileSource>,
    /// When true (and at least one area is selected), hide unselected areas in the canvas and list.
    /// Defaults to `false` (`All Sections` shown).
    pub show_selected_only: bool,

    /// Cached 2D rendering geometry keyed by `(source_tag, sketch_id, region_count)`.
    cache_key: Option<(u8, u64, usize, usize)>,
    cache: Vec<CachedRegion>,
}

/// Whether two sections are the same, every number within 1e-6 (an unchanged file read again).
fn same_section(a: &[Region2], b: &[Region2]) -> bool {
    fn same(a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Number(x), Value::Number(y)) => matches!((x.as_f64(), y.as_f64()), (Some(x), Some(y)) if (x - y).abs() <= 1e-6),
            (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y)),
            (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w))),
            _ => a == b,
        }
    }
    matches!((serde_json::to_value(a), serde_json::to_value(b)), (Ok(a), Ok(b)) if same(&a, &b))
}

impl SectionPicker {
    /// Load a DXF or SolidCraft file from `path` (desktop or WASM VFS) into the picker.
    /// Commits path, options, and loaded data atomically only on success so a failed browse
    /// never leaves mismatched source metadata beside the previously loaded section.
    pub fn load_file_path(&mut self, path: &str) {
        self.reload_file_with(path.to_string(), DxfUnitMode::File, None, true);
    }

    /// Re-inspect a file with candidate `(path, dxf_units, enabled_layers)`, committing all fields
    /// together on success and preserving the last consistent state on error.
    fn reload_file_with(&mut self, path: String, dxf_units: DxfUnitMode, enabled_layers: Option<BTreeSet<String>>, reset_selection: bool) {
        let layers_vec: Option<Vec<String>> = enabled_layers.as_ref().map(|set| set.iter().cloned().collect());
        match inspect_path(&path, None, dxf_units, layers_vec.as_deref()) {
            Ok(inspected) => {
                self.file_path = Some(path);
                self.dxf_units = dxf_units;
                self.enabled_layers = enabled_layers;
                self.error = None;
                self.source_missing = false;
                self.source_changed = false;
                self.saved_origin = None;
                self.show_selected_only = false;
                let first_valid = inspected.sketches.iter().position(|s| !s.profiles.is_empty()).unwrap_or(0);
                if reset_selection || self.file_sketch_idx >= inspected.sketches.len() {
                    self.file_sketch_idx = first_valid;
                }
                if reset_selection {
                    // Let the user explicitly pick which enclosed area(s) they want.
                    self.file_selected.clear();
                } else if let Some(sk) = inspected.sketches.get(self.file_sketch_idx) {
                    let count = sk.profiles.len();
                    self.file_selected.retain(|i| *i < count);
                }
                self.loaded = Some(inspected);
                self.cam = None;
                self.cache_key = None;
            }
            Err(e) => {
                self.error = Some(e.to_string());
            }
        }
    }

    /// Seed the picker from an already-saved `MemberProfile::Custom` during Edit Feature. `design` is
    /// the open design's path: the saved file path came with the design, so it is read only when
    /// [`vfs::check_design_path`](solidcraft_engine::io::vfs::check_design_path) allows it (no
    /// server that isn't allowed yet); a refused path counts as a missing source file.
    pub fn load_saved_custom(&mut self, regions: &[Region2], label: &str, source: Option<&ProfileSource>, design: Option<&str>) {
        let dxf_units = source.and_then(|s| s.units.as_deref()).and_then(DxfUnitMode::parse).unwrap_or(DxfUnitMode::File);
        let saved_layers: Option<BTreeSet<String>> = source.and_then(|s| s.layers.as_ref()).map(|v| v.iter().cloned().collect());
        let layers_vec: Option<Vec<String>> = saved_layers.as_ref().map(|set| set.iter().cloned().collect());
        self.dxf_units = dxf_units;
        self.enabled_layers = saved_layers.clone();
        self.error = None;
        self.show_selected_only = false;
        self.source_missing = false;
        self.source_changed = false;
        self.saved_origin = None;

        // When the original DXF or SolidCraft file is still readable on disk, reload with its saved
        // units and layer filter so Edit Feature offers sibling sections, but only while its areas
        // at the saved indices are still the saved section: the embedded regions are the member's
        // definition, which an edit of its path, anchor or angle must not swap.
        if let Some(path) = source.and_then(|s| s.file_path.as_deref()).filter(|p| !p.trim().is_empty())
            && solidcraft_engine::io::vfs::check_design_path(path, design).is_ok()
            && let Ok(inspected) = inspect_path(path, None, dxf_units, layers_vec.as_deref())
            && !inspected.sketches.is_empty()
        {
            let sketch_idx = source
                .and_then(|s| s.sketch_name.as_deref())
                .and_then(|name| inspected.sketches.iter().position(|sk| sk.name == name))
                .or_else(|| inspected.sketches.iter().position(|sk| !sk.profiles.is_empty()))
                .unwrap_or(0);
            let saved: &[usize] = source.map_or(&[], |s| s.regions.as_slice());
            let reread: Option<Vec<Region2>> =
                inspected.sketches.get(sketch_idx).and_then(|sk| saved.iter().map(|&i| sk.profiles.get(i).map(|p| p.region.clone())).collect());
            let restored: BTreeSet<usize> = saved.iter().copied().collect();
            // The member stores its picked areas merged into one region (`frame.member`'s
            // `profile_custom`): merge the areas read again the same way before comparing.
            let same = reread.is_some_and(|r| restored.len() == saved.len() && same_section(&solidcraft_engine::sketch::merge_regions(&r), regions));
            self.source_changed = !restored.is_empty() && !same;
            if !restored.is_empty() && same {
                self.file_path = Some(path.to_string());
                self.enabled_layers = saved_layers;
                self.file_sketch_idx = sketch_idx;
                self.file_selected = restored;
                self.loaded = Some(inspected);
                self.cam = None;
                self.cache_key = None;
                return;
            }
        }

        // Fallback when the source file moved, is offline, or its saved selection no longer maps:
        // show the embedded saved section and preserve the original ProfileSource metadata.
        let file_name = source.map(|s| s.file_name.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| label.to_string());
        let sketch_name = source.and_then(|s| s.sketch_name.clone()).unwrap_or_else(|| "Model Space".to_string());
        let profiles: Vec<Profile> = regions.iter().map(|r| Profile::from_region(r.clone())).collect();
        let depths = frame_profile_file::profile_depths(&profiles);
        let selected: BTreeSet<usize> = (0..profiles.len()).collect();
        let format = FileSectionFormat::from_name(&file_name).unwrap_or(FileSectionFormat::Dxf);
        self.file_path = None;
        self.enabled_layers = None;
        self.source_missing = source.and_then(|s| s.file_path.as_deref()).is_some();
        self.saved_origin = source.cloned();
        self.file_sketch_idx = 0;
        self.file_selected = selected;
        self.loaded = Some(InspectedSectionFile {
            file_name,
            format,
            detected_unit_mm: None,
            layers: Vec::new(),
            sketches: vec![FileSectionSketch { id: 0, name: sketch_name, component: label.to_string(), profiles, depths, disabled_reason: None }],
        });
        self.cam = None;
        self.cache_key = None;
    }

    /// The selected regions in external File mode.
    pub fn file_selected_regions(&self) -> Vec<Region2> {
        let Some(sk) = self.loaded.as_ref().and_then(|f| f.sketches.get(self.file_sketch_idx)) else {
            return Vec::new();
        };
        self.file_selected.iter().filter_map(|&i| sk.profiles.get(i).map(|p| p.region.clone())).collect()
    }

    /// Build the `profile_custom` JSON parameter for `frame.member` when in `SectionSource::File`.
    pub fn custom_profile_param(&self) -> Result<Value, String> {
        let loaded = self.loaded.as_ref().ok_or_else(|| "choose a DXF or SolidCraft file first".to_string())?;
        let sk = loaded.sketches.get(self.file_sketch_idx).ok_or_else(|| "no sketch selected in the file".to_string())?;
        let regions = self.file_selected_regions();
        if regions.is_empty() {
            return Err("select at least one enclosed area in the Section Picker".to_string());
        }
        let sketch_name = (loaded.format == FileSectionFormat::Solidcraft).then(|| sk.name.clone());
        let label = default_section_label(&loaded.file_name, sketch_name.as_deref());
        // If we fell back to embedded geometry because the source file is temporarily offline and
        // the user kept all embedded regions unchanged, preserve the original ProfileSource intact.
        let origin = if self.source_missing && self.file_selected.len() == sk.profiles.len() {
            self.saved_origin.clone().unwrap_or_else(|| ProfileSource {
                file_name: loaded.file_name.clone(),
                file_path: None,
                sketch_name,
                units: (loaded.format == FileSectionFormat::Dxf).then(|| self.dxf_units.as_str().to_string()),
                layers: None,
                regions: self.file_selected.iter().copied().collect(),
            })
        } else {
            ProfileSource {
                file_name: loaded.file_name.clone(),
                file_path: self.file_path.clone(),
                sketch_name,
                units: (loaded.format == FileSectionFormat::Dxf).then(|| self.dxf_units.as_str().to_string()),
                layers: (loaded.format == FileSectionFormat::Dxf)
                    .then(|| self.enabled_layers.as_ref().map(|set| set.iter().cloned().collect()))
                    .flatten(),
                regions: self.file_selected.iter().copied().collect(),
            }
        };
        Ok(json!({
            "regions": regions,
            "label": label,
            "origin": origin,
        }))
    }

    /// Display summary `(title, selected_count, overall_bounds)` for the Frame Member dialog card.
    pub fn summary(&self, app: &SolveApp, source: SectionSource, inputs: &[SelInput], whole: Option<u64>) -> (String, usize, Option<Aabb2>) {
        match source {
            SectionSource::Builtin => (String::new(), 0, None),
            SectionSource::Sketch => {
                let picks = crate::selection::items(inputs, 1).profiles();
                let sk_id = picks.first().map(|p| p.0).or(self.design_sketch).or(whole);
                let Some(sk_id) = sk_id else {
                    return (tr!(app, "ui.frame_section.no_sketches").to_string(), 0, None);
                };
                let name = app.session.doc.feature(sk_id).map(|f| f.name.clone()).unwrap_or_default();
                let st = app.session.model.state();
                let regions: Vec<Region2> = st
                    .sketch(sk_id)
                    .map(|ss| {
                        if picks.is_empty() && whole == Some(sk_id) {
                            let depths = frame_profile_file::profile_depths(&ss.profiles);
                            ss.profiles
                                .iter()
                                .enumerate()
                                .filter(|(i, _)| depths.get(*i).copied().unwrap_or(0) % 2 == 0)
                                .map(|(_, p)| p.region.clone())
                                .collect()
                        } else {
                            picks.iter().filter(|(s, _)| *s == sk_id).filter_map(|(_, idx)| ss.profiles.get(*idx).map(|p| p.region.clone())).collect()
                        }
                    })
                    .unwrap_or_default();
                let count = regions.len();
                (name, count, combined_bounds(&regions))
            }
            SectionSource::File => {
                let Some(loaded) = &self.loaded else {
                    return (tr!(app, "ui.frame_section.no_file").to_string(), 0, None);
                };
                let regions = self.file_selected_regions();
                let title = match loaded.format {
                    FileSectionFormat::Dxf => loaded.file_name.clone(),
                    FileSectionFormat::Solidcraft => loaded
                        .sketches
                        .get(self.file_sketch_idx)
                        .map(|sk| format!("{} · {}", loaded.file_name, sk.name))
                        .unwrap_or_else(|| loaded.file_name.clone()),
                };
                (title, regions.len(), combined_bounds(&regions))
            }
        }
    }
}

/// Where the Frame Member companion Section Picker sheet sits, if currently open.
pub(crate) fn window_rect(app: &SolveApp) -> Option<Rect> {
    match app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Frame(m)) if m.picker.open => m.picker.window_rect,
        _ => None,
    }
}

/// Open the OS/web file picker to choose a DXF or SolidCraft section file.
/// Takes the dialog's `token` directly because `dialogs::show` temporarily takes `app.dialog`
/// out of `SolveApp` while drawing the dialog and companion sheet.
pub(crate) fn start_file_pick(app: &mut SolveApp, token: Arc<()>) {
    let filter_label = tr!(app, "ui.frame_section.file_filter").to_string();
    app.pick_file(&filter_label, SECTION_FILE_EXTENSIONS, move |app, path| {
        let Some(path) = path else { return };
        let Some(Kind::Frame(m)) = app.dialog.as_mut().map(|d| &mut d.kind) else { return };
        if !Arc::ptr_eq(&m.picker.token, &token) {
            return;
        }
        m.section_source = SectionSource::File;
        m.picker.open = true;
        m.picker.load_file_path(&path);
    });
}

/// 2D screen transform for the Section Picker canvas (`[f64; 2]` sketch mm -> egui `Pos2`).
#[derive(Clone, Copy, Debug)]
struct View2D {
    scale: f32,
    pan: [f32; 2],
}

impl View2D {
    fn of(cam: &Camera, rect: Rect) -> Self {
        let scale = (f64::from(rect.height().max(1.0)) / (2.0 * cam.half_height().max(1e-9))) as f32;
        let mid = [rect.center().x, rect.center().y];
        let tgt = [cam.target.x as f32, cam.target.y as f32];
        Self { scale, pan: [mid[0] - tgt[0] * scale, mid[1] + tgt[1] * scale] }
    }

    fn screen(&self, p: [f64; 2]) -> Pos2 {
        pos2(self.pan[0] + p[0] as f32 * self.scale, self.pan[1] - p[1] as f32 * self.scale)
    }

    fn sketch(&self, at: Pos2) -> CadVec2 {
        let px = [at.x, at.y];
        CadVec2::new(f64::from((px[0] - self.pan[0]) / self.scale), f64::from((self.pan[1] - px[1]) / self.scale))
    }
}

fn fit_camera(bounds: Aabb2, rect: Rect) -> Camera {
    let mut cam = Camera::default();
    cam.set_view(solidcraft_viewport::StandardView::Top);
    cam.fov = 0.0;
    cam.up = solidcraft_viewport::UpAxis::Z;
    let centre = bounds.center();
    let sz = bounds.size();
    let aspect = f64::from((rect.width() / rect.height().max(1.0)).max(0.1));
    let half_h = (sz.y * 0.5 * FIT_PAD_FACTOR).max(sz.x * 0.5 * FIT_PAD_FACTOR / aspect).max(1.0);
    cam.target = cad_values::Vec3::new(centre.x, centre.y, 0.0);
    cam.distance = half_h / 0.4;
    cam
}

fn navigate(app: &mut SolveApp, ui: &mut egui::Ui, rect: Rect, response: &egui::Response, cam: &mut Camera, drag: &mut crate::navigation::ViewDrag) {
    let shown = rect.intersect(ui.clip_rect());
    let own = ui
        .input(|i| {
            (i.pointer.any_down() || i.pointer.any_released()).then(|| drag.active() || i.pointer.press_origin().is_some_and(|p| shown.contains(p)))
        })
        .unwrap_or_else(|| response.contains_pointer());
    if !own {
        *drag = Default::default();
        return;
    }
    let mouse = app.viewport.mouse;
    drag.swap(app);
    crate::navigation::with_camera(app, cam, |app| {
        crate::navigation::handle(app, ui, rect, response, crate::navigation::NavCaps { orbit: false, pick: false });
    });
    drag.swap(app);
    app.viewport.mouse = mouse;
    // The wheel zooms the canvas: the sheet around it doesn't scroll as well.
    if response.contains_pointer() {
        crate::navigation::claim_wheel(ui.ctx());
    }
}

/// Show the companion Section Picker sheet docked immediately to the left of the Frame Member dialog.
/// With the dialog in its own window (`own_window`, #12266) no card stands in the view, and the sheet
/// takes the view's right edge instead, as the Edit Plate window does.
pub fn show_window(app: &mut SolveApp, ctx: &egui::Context, m: &mut Member, inputs: &mut [SelInput], own_window: bool) {
    if std::mem::take(&mut m.picker.request_file_pick) {
        start_file_pick(app, Arc::clone(&m.picker.token));
    }
    let active_mode = matches!(m.section_source, SectionSource::Sketch | SectionSource::File);
    let dialog = app.viewport.dialog_rect.filter(|_| !own_window);
    if !m.picker.open || !active_mode || (dialog.is_none() && !own_window) {
        m.picker.window_rect = None;
        return;
    }

    let t = Tokens::get();
    let vp = crate::agent_chat::tool_space(app, crate::shell::content_rect(app, app.viewport.rect.unwrap_or_else(|| ctx.content_rect())));
    let mut bounds = crate::shell::bottom_readout_rect(app, crate::shell::tool_drag_rect(app, vp));
    let gap = ui_kit::Container::new(ctx, ui_kit::Surface::Feature).gap();
    const MIN_W: f32 = 220.0;
    const TARGET_W: f32 = 410.0;
    let base_left = bounds.left();
    let right = dialog.map_or(bounds.right(), |dialog| dialog.left());
    if let Some(browser) = app.shell.browser.filter(|b| app.ui.show_browser && b.right() < right) {
        let beside_browser = browser.right() + gap;
        // Prefer clearing the browser, but on narrow windows allow the picker to use full left space.
        if (right - gap) - beside_browser >= MIN_W {
            bounds.min.x = bounds.left().max(beside_browser);
        } else {
            bounds.min.x = base_left;
        }
    }
    bounds.max.x = (right - gap).max(bounds.left());
    let view = app.viewport.rect.unwrap_or_else(|| ctx.content_rect());
    let reserve = crate::viewport::navigator(app, ctx, view).extent() + 2.0 * t.space_4;
    if crate::navigation_bar_view::canvas_caps(app).orbit && bounds.width() - reserve >= MIN_W {
        bounds.min.x += reserve;
    }
    // Aim for a comfortable companion sheet width (~410 pt), capped to available space.
    let desired_w = TARGET_W.min(bounds.width()).max(MIN_W.min(bounds.width()));
    bounds.min.x = bounds.left().max(bounds.right() - desired_w);
    if !bounds.is_finite() || bounds.width() < MIN_W || bounds.height() < 260.0 {
        m.picker.window_rect = None;
        return;
    }

    let side = crate::frame::Side::Right;
    let title = tr!(app, "ui.frame_section.picker_title");
    let frame = ui_kit::Panel::feature_frame(ctx, app.ui.layout, side);
    let panel = ui_kit::Panel::new(title, egui::Id::unique("frame_section_picker"), pos2(bounds.right(), bounds.top()), bounds, side, frame)
        .width(bounds.width());
    let margin = panel.positioned_frame(ctx).total_margin().sum();
    let size = vec2((bounds.width() - margin.x).max(0.0), (bounds.height() - gap - margin.y).max(0.0));

    let mut close = false;
    let mut pick_file_clicked = false;
    let response = panel.window(ctx).fixed_size(size).show(ctx, |ui| {
        ui_kit::panel::header(ui, "frame_member", title, || close = true);
        ui.add_space(t.space_4);

        let pad = t.space_8;
        let avail = ui.available_rect_before_wrap();
        let inner_rect = Rect::from_min_max(
            pos2(avail.left() + pad, avail.top()),
            pos2((avail.right() - pad).max(avail.left() + pad + 120.0), avail.bottom().max(avail.top() + 120.0)),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner_rect), |ui| {
            ui.set_width(inner_rect.width());
            // As a tool panel: its form styling (spacing, label column, control borders), and the
            // whole sheet scrolls when the window is too short for it.
            egui::ScrollArea::vertical().id_salt("frame_section_sheet").auto_shrink([false, false]).show(ui, |ui| {
                ui_kit::scope(ui, |ui| match m.section_source {
                    SectionSource::Sketch => show_design_sketch_sheet(app, ui, m, inputs, &t),
                    SectionSource::File => {
                        pick_file_clicked = show_file_sheet(app, ui, m, &t);
                    }
                    SectionSource::Builtin => {}
                })
            });
        });
    });

    if close {
        m.picker.open = false;
    }
    m.picker.window_rect = response.map(|r| r.response.rect);
    if let Some(rect) = m.picker.window_rect {
        crate::scenario::publish_rect("frame_section:window", rect);
    }
    if pick_file_clicked {
        start_file_pick(app, Arc::clone(&m.picker.token));
    }
}

/// Companion sheet body when `SectionSource::Sketch` (sketches inside the current design).
fn show_design_sketch_sheet(app: &mut SolveApp, ui: &mut egui::Ui, m: &mut Member, inputs: &mut [SelInput], t: &Tokens) {
    // Identify the active path sketch so we don't offer it as its own section.
    let path_sketch = crate::selection::items(inputs, 0).iter().find_map(|s| match s {
        Sel::ExternalSketchCurve { sketch, .. } | Sel::SketchCurve { sketch: Some(sketch), .. } => Some(*sketch),
        _ => None,
    });
    let sketches = {
        let st = app.session.model.state();
        inspect_session_sketches(&app.session.doc, &st, path_sketch)
    };
    let selectable: Vec<usize> = sketches.iter().enumerate().filter(|(_, s)| s.disabled_reason.is_none()).map(|(i, _)| i).collect();

    // Sync active design sketch with any 3D viewport picks in inputs[1].
    let picked_sketch = crate::selection::items(inputs, 1).profiles().first().map(|p| p.0);
    if let Some(id) = picked_sketch {
        m.picker.design_sketch = Some(id);
    }
    if m.picker.design_sketch.is_none_or(|id| !sketches.iter().any(|s| s.id == id && s.disabled_reason.is_none())) {
        m.picker.design_sketch = selectable.first().and_then(|&i| sketches.get(i).map(|s| s.id));
    }

    if sketches.is_empty() || selectable.is_empty() {
        render(ui, [Field::warning("frame_section_no_sketches", tr!(app, "ui.frame_section.no_sketches"))]);
        return;
    }

    let labels: Vec<String> = sketches
        .iter()
        .map(|s| match s.disabled_reason.as_deref() {
            Some("path") => format!("{} ({})", s.name, tr!(app, "ui.frame_section.path_sketch_suffix")),
            Some("empty") => format!("{} ({})", s.name, tr!(app, "ui.frame_section.no_closed_areas_suffix")),
            _ => format!("{} ({})", s.name, s.profiles.len()),
        })
        .collect();
    let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let mut chosen = m.picker.design_sketch.and_then(|id| sketches.iter().position(|s| s.id == id)).unwrap_or(selectable[0]);
    let prev = chosen;
    render(ui, [Field::choice("frame_section_design_sketch", tr!(app, "ui.frame_section.design_sketch"), &mut chosen, &label_refs)]);
    if chosen != prev
        && let Some(sk) = sketches.get(chosen)
        && sk.disabled_reason.is_none()
    {
        m.picker.design_sketch = Some(sk.id);
        m.whole = None;
        m.picker.cam = None;
        m.picker.cache_key = None;
        // Let the user pick which enclosed area(s) they want in the newly chosen sketch.
        if let Some(slot) = inputs.get_mut(1) {
            slot.items.clear();
        }
    }

    let Some(active_sk) = m.picker.design_sketch.and_then(|id| sketches.iter().find(|s| s.id == id)) else {
        return;
    };

    // Build current selection set from inputs[1] (or `whole` if set).
    let mut selected: BTreeSet<usize> =
        crate::selection::items(inputs, 1).profiles().into_iter().filter(|(s, _)| *s == active_sk.id).map(|(_, idx)| idx).collect();
    if selected.is_empty() && m.whole == Some(active_sk.id) {
        selected = active_sk.depths.iter().enumerate().filter(|(_, d)| *d % 2 == 0).map(|(i, _)| i).collect();
    }

    let anchor = crate::dialogs_frame::anchor_at(m.anchor).unwrap_or(Anchor::Origin);
    let before = selected.clone();
    show_sketch_canvas_and_list(app, ui, &mut m.picker, 1, active_sk, &mut selected, anchor, t);
    if selected != before {
        m.whole = None;
        if let Some(slot) = inputs.get_mut(1) {
            slot.items = selected.iter().map(|&index| Sel::Profile { sketch: active_sk.id, index }).collect();
        }
    }
}

/// Companion sheet body when `SectionSource::File` (DXF / SolidCraft design or part file).
/// Returns `true` when the user clicked the file chooser button.
fn show_file_sheet(app: &mut SolveApp, ui: &mut egui::Ui, m: &mut Member, t: &Tokens) -> bool {
    let mut pick_clicked = false;
    let btn_label = if m.picker.loaded.is_some() { tr!(app, "ui.frame_section.change_file") } else { tr!(app, "ui.frame_section.choose_file") };
    let file_name = m.picker.loaded.as_ref().map_or_else(|| tr!(app, "ui.frame_section.no_file").to_string(), |l| l.file_name.clone());
    let mut fields = vec![
        Field::labeled_action("frame_section_browse", &file_name, btn_label, true, &mut pick_clicked).target("dialog:frame_section:sheet_browse"),
    ];
    if let Some(err) = &m.picker.error {
        fields.push(Field::warning("frame_section_error", err));
    } else if m.picker.source_changed {
        fields.push(Field::warning("frame_section_source_changed", tr!(app, "ui.frame_section.source_changed")));
    } else if m.picker.source_missing {
        fields.push(Field::status("frame_section_source_missing", tr!(app, "ui.frame_section.source_unavailable")));
    }
    render(ui, fields);

    let Some(format) = m.picker.loaded.as_ref().map(|l| l.format) else {
        return pick_clicked;
    };

    // Format-specific controls: DXF units & layers, OR SolidCraft sketch switcher.
    match format {
        FileSectionFormat::Dxf => {
            if m.picker.file_path.is_some() {
                let unit_labels = [
                    tr!(app, "ui.frame_section.units_file"),
                    tr!(app, "ui.frame_section.units_mm"),
                    tr!(app, "ui.frame_section.units_in"),
                    tr!(app, "ui.frame_section.units_cm"),
                ];
                let mut u_idx = DxfUnitMode::ALL.iter().position(|u| *u == m.picker.dxf_units).unwrap_or(0);
                let prev = u_idx;
                render(ui, [Field::choice("frame_section_dxf_units", tr!(app, "ui.frame_section.dxf_units"), &mut u_idx, &unit_labels)]);
                if u_idx != prev
                    && let Some(&mode) = DxfUnitMode::ALL.get(u_idx)
                    && let Some(path) = m.picker.file_path.clone()
                {
                    let layers = m.picker.enabled_layers.clone();
                    m.picker.reload_file_with(path, mode, layers, false);
                }

                let layers: Vec<(String, usize)> = m.picker.loaded.as_ref().map(|l| l.layers.clone()).unwrap_or_default();
                if layers.len() > 1 {
                    let was: Vec<bool> =
                        layers.iter().map(|(name, _)| m.picker.enabled_layers.as_ref().is_none_or(|set| set.contains(name))).collect();
                    let mut on = was.clone();
                    let ids: Vec<String> = layers.iter().map(|(name, _)| format!("dxf_layer_{name}")).collect();
                    let texts: Vec<String> = layers.iter().map(|(name, count)| format!("{name} ({count})")).collect();
                    let toggles = ids.iter().zip(&texts).zip(on.iter_mut()).map(|((id, text), on)| Field::toggle(id, text, on)).collect();
                    render(ui, [Field::section("frame_section_layers", tr!(app, "ui.frame_section.layers"), true, toggles)]);
                    let toggled = layers.iter().zip(was.iter().zip(&on)).find(|(_, (a, b))| a != b).map(|((name, _), _)| name.clone());
                    if let Some(name) = toggled
                        && let Some(path) = m.picker.file_path.clone()
                    {
                        let mut next_layers = m.picker.enabled_layers.clone().unwrap_or_else(|| layers.iter().map(|(n, _)| n.clone()).collect());
                        if !next_layers.remove(&name) {
                            next_layers.insert(name);
                        }
                        let units = m.picker.dxf_units;
                        // Clear selection on layer changes because region indices shift across layers.
                        m.picker.reload_file_with(path, units, Some(next_layers), true);
                    }
                }
            }
        }
        FileSectionFormat::Solidcraft => {
            let sketch_labels: Vec<String> = m
                .picker
                .loaded
                .as_ref()
                .map(|l| l.sketches.iter().map(|s| format!("{} ({})", s.name, s.profiles.len())).collect())
                .unwrap_or_default();
            if sketch_labels.len() > 1 {
                let refs: Vec<&str> = sketch_labels.iter().map(String::as_str).collect();
                let prev = m.picker.file_sketch_idx;
                render(
                    ui,
                    [Field::choice("frame_section_file_sketch", tr!(app, "ui.frame_section.file_sketch"), &mut m.picker.file_sketch_idx, &refs)],
                );
                if m.picker.file_sketch_idx != prev {
                    m.picker.file_selected.clear();
                    m.picker.cam = None;
                    m.picker.cache_key = None;
                }
            }
        }
    }

    let Some(active_sk) = m.picker.loaded.as_ref().and_then(|l| l.sketches.get(m.picker.file_sketch_idx)).cloned() else {
        return pick_clicked;
    };

    if active_sk.profiles.is_empty() {
        render(ui, [Field::warning("frame_section_no_sketches", tr!(app, "ui.frame_section.no_sketches"))]);
        return pick_clicked;
    }

    let anchor = crate::dialogs_frame::anchor_at(m.anchor).unwrap_or(Anchor::Origin);
    let mut selected = m.picker.file_selected.clone();
    show_sketch_canvas_and_list(app, ui, &mut m.picker, 2, &active_sk, &mut selected, anchor, t);
    m.picker.file_selected = selected;
    pick_clicked
}

/// Shared 2D interactive enclosed-area canvas, action bar, overall W×H dimensions, and region list.
#[allow(clippy::too_many_arguments)]
fn show_sketch_canvas_and_list(
    app: &mut SolveApp,
    ui: &mut egui::Ui,
    picker: &mut SectionPicker,
    source_tag: u8,
    sketch: &FileSectionSketch,
    selected: &mut BTreeSet<usize>,
    anchor: Anchor,
    t: &Tokens,
) {
    // Refresh cached tessellation whenever the sketch changes.
    let key = (source_tag, sketch.id, sketch.profiles.len(), picker.file_sketch_idx);
    if picker.cache_key != Some(key) {
        picker.cache = sketch.profiles.iter().map(|p| CachedRegion::of(&p.region)).collect();
        picker.cache_key = Some(key);
    }

    // Toolbar above the 2D canvas.
    let (mut fit, mut outer, mut all, mut clear) = (false, false, false, false);
    let mut show_all = !picker.show_selected_only;
    let mut fields = vec![Field::control(
        "frame_section_area_actions",
        Control::Actions {
            buttons: vec![
                ("dialog:frame_section:fit", tr!(app, "ui.fit"), true, &mut fit),
                ("dialog:frame_section:outer_only", tr!(app, "ui.frame_section.outer_only"), true, &mut outer),
                ("dialog:frame_section:select_all", tr!(app, "ui.frame_section.select_all"), true, &mut all),
                ("dialog:frame_section:clear", tr!(app, "ui.frame_section.clear"), true, &mut clear),
            ],
        },
    )];
    if sketch.profiles.len() > 1 {
        fields.push(Field::toggle("frame_section_all_sections", tr!(app, "ui.frame_section.all_sections"), &mut show_all));
    }
    render(ui, fields);
    if fit {
        picker.cam = None;
    }
    if outer {
        *selected = sketch.depths.iter().enumerate().filter(|(_, d)| *d % 2 == 0).map(|(i, _)| i).collect();
    }
    if all {
        *selected = (0..sketch.profiles.len()).collect();
    }
    if clear {
        selected.clear();
    }
    if show_all == picker.show_selected_only {
        picker.show_selected_only = !show_all;
        picker.cam = None;
    }

    ui.add_space(t.space_4);

    // Filter to selected areas only when the user toggled "All Sections" off and has a selection.
    let filter_selected = picker.show_selected_only && !selected.is_empty();
    let visible_indices: Vec<usize> = (0..sketch.profiles.len()).filter(|i| !filter_selected || selected.contains(i)).collect();

    // 2D interactive enclosed-area canvas (proportioned to leave maximum room for the areas list).
    let canvas_w = ui.available_width().max(160.0);
    let canvas_h = (ui.clip_rect().height() * 0.42).clamp(170.0, 270.0);
    let (rect, response) = ui.allocate_exact_size(vec2(canvas_w, canvas_h), Sense::click_and_drag());
    crate::scenario::publish_rect("frame_section:canvas", rect);

    let visible_regions: Vec<Region2> = visible_indices.iter().filter_map(|&i| sketch.profiles.get(i).map(|p| p.region.clone())).collect();
    let all_bounds = combined_bounds(&visible_regions).unwrap_or(Aabb2 { min: CadVec2::new(-20.0, -20.0), max: CadVec2::new(20.0, 20.0) });
    let cam = picker.cam.get_or_insert_with(|| fit_camera(all_bounds, rect));
    navigate(app, ui, rect, &response, cam, &mut picker.nav);
    let view = View2D::of(cam, rect);

    // Hit-test pointer against visible exact profiles (smallest area wins so inner cavities are clickable).
    let ptr = response.hover_pos().or_else(|| response.clicked().then(|| response.interact_pointer_pos()).flatten());
    let mut canvas_hover: Option<usize> = None;
    if let Some(ptr) = ptr {
        let pt = view.sketch(ptr);
        canvas_hover = visible_indices
            .iter()
            .copied()
            .filter_map(|i| sketch.profiles.get(i).map(|p| (i, p)))
            .filter(|(_, p)| p.contains(pt))
            .min_by(|(_, a), (_, b)| a.area.total_cmp(&b.area))
            .map(|(i, _)| i);
    }
    let active_canvas_hover = response.hovered().then_some(canvas_hover).flatten();
    if active_canvas_hover.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let paint_hover = active_canvas_hover.or(picker.hovered);
    let frame_nr = ui.ctx().cumulative_frame_nr();
    if response.clicked()
        && picker.last_click_frame != Some(frame_nr)
        && let Some(hit) = canvas_hover
    {
        picker.last_click_frame = Some(frame_nr);
        if !selected.remove(&hit) {
            selected.insert(hit);
        }
    }

    let selected_regions: Vec<Region2> = selected.iter().filter_map(|&i| sketch.profiles.get(i).map(|p| p.region.clone())).collect();
    let sel_bounds = combined_bounds(&selected_regions);
    paint_canvas(
        app,
        ui.painter(),
        rect,
        &view,
        sketch,
        &visible_indices,
        &picker.cache,
        selected,
        paint_hover,
        &selected_regions,
        sel_bounds,
        anchor,
        t,
    );

    ui.add_space(t.space_4);

    // Overall combined Width, Height, and Net Area readout strip, in the design's units.
    let net_area: f64 = selected.iter().filter_map(|&i| sketch.profiles.get(i).map(|p| p.area)).sum();
    if let Some(bb) = sel_bounds {
        let sz = bb.size();
        let w_text = format_dim(&app.session.doc, sz.x);
        let h_text = format_dim(&app.session.doc, sz.y);
        let summary = format!(
            "{}: {}   ·   {}: {}   ·   {}: {}",
            tr!(app, "ui.frame_section.overall_width"),
            w_text,
            tr!(app, "ui.frame_section.overall_height"),
            h_text,
            tr!(app, "ui.frame_section.net_area"),
            crate::prefs::show_mm(app, net_area, 2)
        );
        render(ui, [Field::hint("frame_section_overall", &summary)]);
    } else {
        render(ui, [Field::warning("frame_section_none_selected", tr!(app, "ui.frame_section.none_selected"))]);
    }

    ui.add_space(t.space_4);

    // Enclosed Areas list: every row, scrolled with the rest of the sheet.
    let list_heading = tr!(app, "ui.frame_section.enclosed_areas", count = &visible_indices.len().to_string());
    ui_kit::text(ui, &list_heading, ui_kit::Text::Inline);
    let mut list_hover = None;
    for &i in &visible_indices {
        let Some(pr) = sketch.profiles.get(i) else { continue };
        let is_sel = selected.contains(&i);
        let depth = sketch.depths.get(i).copied().unwrap_or(0);
        let kind = if depth % 2 == 1 {
            tr!(app, "ui.frame_section.kind_cavity")
        } else if !pr.region.holes.is_empty() {
            tr!(app, "ui.frame_section.kind_wall")
        } else {
            tr!(app, "ui.frame_section.kind_face")
        };
        let title = tr!(app, "ui.frame_section.area_item", n = &(i + 1).to_string());
        let row_text = format!("{title} — {kind}  ({})", crate::prefs::show_mm(app, pr.area, 2));
        let resp = list_picker(ui, &format!("frame_section_region_{i}"), &row_text, is_sel);
        if resp.hovered() {
            list_hover = Some(i);
        }
        if resp.clicked() && picker.last_click_frame != Some(frame_nr) {
            picker.last_click_frame = Some(frame_nr);
            if !selected.remove(&i) {
                selected.insert(i);
            }
        }
    }
    // Derive hover unconditionally from current canvas and list responses and request a repaint
    // whenever it changes so leaving both surfaces clears the canvas highlight immediately.
    let next_hover = active_canvas_hover.or(list_hover);
    if picker.hovered != next_hover {
        picker.hovered = next_hover;
        ui.ctx().request_repaint();
    }

    ui.add_space(t.space_4);
    render(ui, [Field::hint("frame_section_hint", tr!(app, "ui.frame_section.hint"))]);
}

#[allow(clippy::too_many_arguments)]
fn paint_canvas(
    app: &SolveApp,
    painter: &egui::Painter,
    rect: Rect,
    view: &View2D,
    sketch: &FileSectionSketch,
    visible: &[usize],
    cache: &[CachedRegion],
    selected: &BTreeSet<usize>,
    hovered: Option<usize>,
    selected_regions: &[Region2],
    sel_bounds: Option<Aabb2>,
    anchor: Anchor,
    t: &Tokens,
) {
    painter.rect_filled(rect, t.control_radius, t.dialog_footer);
    painter.rect_stroke(rect, t.control_radius, Stroke::new(1.0, t.control_border), egui::StrokeKind::Inside);
    let painter = painter.with_clip_rect(rect.shrink(1.0).intersect(painter.clip_rect()));

    // Origin crosshairs (sketch X and Y axes).
    let o = view.screen([0.0, 0.0]);
    let axis_x = Stroke::new(1.0, t.axis_x.gamma_multiply(0.55));
    let axis_y = Stroke::new(1.0, t.axis_y.gamma_multiply(0.55));
    painter.line_segment([pos2(rect.left(), o.y), pos2(rect.right(), o.y)], axis_x);
    painter.line_segment([pos2(o.x, rect.top()), pos2(o.x, rect.bottom())], axis_y);

    // Draw largest areas first so inner cavities sit on top.
    let mut order: Vec<usize> = visible.to_vec();
    order.sort_by(|&a, &b| {
        let aa = sketch.profiles.get(a).map_or(0.0, |p| p.area);
        let ab = sketch.profiles.get(b).map_or(0.0, |p| p.area);
        ab.total_cmp(&aa)
    });

    for i in order {
        let Some(cached) = cache.get(i) else { continue };
        let is_sel = selected.contains(&i);
        let is_hov = hovered == Some(i);
        let is_cavity = sketch.depths.get(i).copied().unwrap_or(0) % 2 == 1;

        let fill = if is_sel && is_hov {
            t.accent.gamma_multiply(0.45)
        } else if is_sel {
            t.accent.gamma_multiply(0.32)
        } else if is_hov {
            t.form_accent.gamma_multiply(0.28)
        } else if is_cavity {
            t.control_fill.gamma_multiply(0.15)
        } else {
            t.form_dim.gamma_multiply(0.12)
        };

        let mut mesh = egui::Mesh::default();
        for tri in &cached.fill_tris {
            let base = u32::try_from(mesh.vertices.len()).unwrap_or(0);
            for p in tri {
                mesh.colored_vertex(view.screen(*p), fill);
            }
            mesh.add_triangle(base, base.saturating_add(1), base.saturating_add(2));
        }
        if !mesh.indices.is_empty() {
            painter.add(Shape::mesh(mesh));
        }

        let stroke = if is_sel {
            Stroke::new(1.8, t.accent)
        } else if is_hov {
            Stroke::new(1.8, t.form_accent)
        } else if is_cavity {
            Stroke::new(1.0, t.form_dim)
        } else {
            Stroke::new(1.2, t.form_ink.gamma_multiply(0.85))
        };

        paint_loop(&painter, view, &cached.outer, stroke, is_cavity && !is_sel, rect);
        for hole in &cached.holes {
            paint_loop(&painter, view, hole, stroke, false, rect);
        }
    }

    // Overall combined Width & Height CAD dimension annotations around all selected enclosed areas.
    if let Some(bb) = sel_bounds {
        paint_overall_dimensions(app, &painter, rect, view, bb, t);
    }

    // Anchor marker dot on the active selected section.
    if !selected_regions.is_empty() {
        let ap = frame::anchor_point(selected_regions, anchor);
        let pt = view.screen([ap.x, ap.y]);
        painter.circle_filled(pt, 4.5, t.accent);
        painter.circle_stroke(pt, 4.5, Stroke::new(1.5, t.dialog_bg));
    }
}

fn paint_loop(painter: &egui::Painter, view: &View2D, pts: &[[f64; 2]], stroke: Stroke, dashed: bool, rect: Rect) {
    if pts.len() < 2 {
        return;
    }
    let mut screen: Vec<Pos2> = pts.iter().map(|p| view.screen(*p)).collect();
    if let Some(&first) = screen.first() {
        screen.push(first);
    }
    if dashed {
        painter.extend(ui_kit::dashed_line(&screen, rect, stroke, 4.0, 3.0));
    } else {
        painter.add(Shape::line(screen, stroke));
    }
}

/// Paint overall combined Width (horizontal, above) and Height (vertical, right) CAD dimensions.
fn paint_overall_dimensions(app: &SolveApp, painter: &egui::Painter, rect: Rect, view: &View2D, bb: Aabb2, t: &Tokens) {
    let sz = bb.size();
    let tl = view.screen([bb.min.x, bb.max.y]);
    let br = view.screen([bb.max.x, bb.min.y]);
    let box_rect = Rect::from_min_max(tl, br);
    let dim_col = t.dimension;
    let ext_stroke = Stroke::new(0.9, dim_col.gamma_multiply(0.7));
    let line_stroke = Stroke::new(1.2, dim_col);

    // Subtle dashed overall bounding rectangle.
    let outline = [box_rect.left_top(), box_rect.right_top(), box_rect.right_bottom(), box_rect.left_bottom(), box_rect.left_top()];
    painter.extend(ui_kit::dashed_line(&outline, rect, Stroke::new(0.9, dim_col.gamma_multiply(0.48)), 3.5, 3.0));

    let gap = 16.0_f32;
    let ext_gap = 3.0_f32;
    let ext_over = 4.0_f32;
    let font = FontId::monospace(t.font_small);

    // Horizontal Overall Width dimension (clamped inside canvas so it stays readable when zoomed).
    let w_y = (box_rect.top() - gap).max(rect.top() + 14.0);
    let w_left = pos2(box_rect.left(), w_y);
    let w_right = pos2(box_rect.right(), w_y);
    painter.line_segment([pos2(box_rect.left(), box_rect.top() - ext_gap), pos2(box_rect.left(), w_y - ext_over)], ext_stroke);
    painter.line_segment([pos2(box_rect.right(), box_rect.top() - ext_gap), pos2(box_rect.right(), w_y - ext_over)], ext_stroke);
    painter.line_segment([w_left, w_right], line_stroke);
    if box_rect.width() >= 14.0 {
        paint_arrow(painter, w_left, vec2(-1.0, 0.0), dim_col);
        paint_arrow(painter, w_right, vec2(1.0, 0.0), dim_col);
    }
    let w_label = format_dim(&app.session.doc, sz.x);
    paint_dim_pill(painter, pos2(box_rect.center().x, w_y), &w_label, font.clone(), dim_col, t);

    // Vertical Overall Height dimension (to the right of the combined section).
    let h_x = (box_rect.right() + gap).min(rect.right() - 34.0);
    let h_top = pos2(h_x, box_rect.top());
    let h_bot = pos2(h_x, box_rect.bottom());
    painter.line_segment([pos2(box_rect.right() + ext_gap, box_rect.top()), pos2(h_x + ext_over, box_rect.top())], ext_stroke);
    painter.line_segment([pos2(box_rect.right() + ext_gap, box_rect.bottom()), pos2(h_x + ext_over, box_rect.bottom())], ext_stroke);
    painter.line_segment([h_top, h_bot], line_stroke);
    if box_rect.height() >= 14.0 {
        paint_arrow(painter, h_top, vec2(0.0, -1.0), dim_col);
        paint_arrow(painter, h_bot, vec2(0.0, 1.0), dim_col);
    }
    let h_label = format_dim(&app.session.doc, sz.y);
    paint_dim_pill(painter, pos2(h_x, box_rect.center().y), &h_label, font, dim_col, t);
}

fn paint_arrow(painter: &egui::Painter, tip: Pos2, dir: Vec2, ink: Color32) {
    let side = vec2(-dir.y, dir.x) * 2.5;
    painter.add(Shape::convex_polygon(vec![tip, tip - dir * 7.0 + side, tip - dir * 7.0 - side], ink, Stroke::NONE));
}

fn paint_dim_pill(painter: &egui::Painter, center: Pos2, text: &str, font: FontId, ink: Color32, t: &Tokens) {
    let galley = painter.layout_no_wrap(text.to_string(), font, ink);
    let size = galley.size() + vec2(8.0, 3.0);
    let pill = Rect::from_center_size(center, size);
    painter.rect_filled(pill, t.radius_sm, t.dialog_bg);
    painter.rect_stroke(pill, t.radius_sm, Stroke::new(0.8, ink), egui::StrokeKind::Inside);
    painter.galley(pill.center() - galley.size() * 0.5, galley, ink);
}
