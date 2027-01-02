//! The sheet page (#4894 W16-3 and W16-4; section 1.3 of the 30 Oct list on #5349): the open
//! drawing's sheet in the Drawing workspace's centre, as the sheet scene provider last drew it
//! (`drawing_scene::extract` each frame), while [`crate::drawing_jobs::tick`] brings the views out
//! of date up to date beside the window.
//!
//! - **What it draws is the scene**, nothing of its own: the border, images, views, dimensions and
//!   title block. Strokes are flattened within a fifth of a pixel and stroked at their paper width
//!   (never under a pixel), unless the line-width switch beside Home is on ideal width: then each
//!   stroke is its paper width at 100 % true size, still never under a pixel, and the zoom no longer
//!   thickens it. Fills, and text as its glyphs' outlines, are triangulated, a glyph at a
//!   time. The page keeps each group's marks for a zoom octave ([`Marks`]) and reuses them while
//!   the group's inputs stay the same. A frame moves and scales the marks and skips what lies off
//!   the canvas. A picture (a shaded view's) shows the pixels the provider drew for it, uploaded
//!   once each ([`PictureTextures`]). Until it has them, the page shows its frame.
//! - **Pan and zoom** are the shared navigation with orbit off, on the page's own camera, so the
//!   Design camera stays where it was. Zoom stays between 5 % and 3200 %.
//! - **100 % is true size**: one paper millimetre is (96 / 25.4) × calibration / UI zoom points, so
//!   the UI scale never changes it ([`true_size`]). The calibration is a preference, set against a
//!   100 mm bar ([`calibration_bar`]).
//! - **Sheet colour** (White unless chosen: Follows the theme, Blueprint, Prussian Blue) is a screen preference
//!   (D25 of `docs/design/drawing-ui/decisions.md`). The paper keeps its colour on a neutral stage
//!   that moves away from it to stand off ([`stage_and_paper`]), and has a very slight rounded corner
//!   (D29). Nothing here
//!   reaches the design, undo or a file: print and export are always white.
//! - **A view's state shows in words and shape**, never colour alone (D26): needs update (dashed),
//!   nothing to draw (dotted) and can't be drawn (a cross), each with its words beside the view's
//!   boundary.
//! - **Hover and selection** look as they do in a sketch: what the pointer is over, and what is
//!   selected, is drawn in the accent colour, with no box round it.

use cad_geom::det::DetMath;

pub(crate) mod auto_marks;

mod centre_ends;
mod cut_line;
mod detail_region;
mod grips;
mod symbol_grips;
pub(crate) mod text_snap;
mod view_tools;
pub(crate) use view_tools::table_snap_lines;

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use cad_values::{Loop2, Region2, Seg2, Vec2};
use egui::{Color32, Pos2, Rect, Sense, Stroke, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_engine::drawing_scene::{self, SheetObject, SheetPicture, Status};
use solidcraft_engine::geom::paper::text::TextRun;
use solidcraft_engine::geom::paper::{Clip, Dashes, Group, Item, ObjectKind, Prepared, Scene};
use solidcraft_engine::geom::pixel_grid::{GridWindow, PixelGrid};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::geom::{Aabb2, Region2Geom, Seg2Geom};
use solidcraft_engine::io::paper::{LineRole, SheetLines, line_role};
use solidcraft_engine::schema::drawing_export::LineColours;
use solidcraft_viewport::Camera;

use crate::SolveApp;
use crate::ui_kit;
use solidcraft_theme::Tokens;

/// How the open sheet draws stroke width on screen. Screen only: never a preference, and print
/// and export ignore it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineWidthDisplay {
    /// Paper millimetres times the current zoom.
    Paper,
    /// Paper millimetres times true size (100 %), at least one physical pixel, at every zoom.
    Ideal,
}

/// Whether the open sheet is drawing ideal width.
pub(crate) fn line_width_is_ideal(app: &SolveApp) -> bool {
    app.drawing_workspace.page.line_width == LineWidthDisplay::Ideal
}

/// Switch the open sheet between paper width and ideal width.
pub(crate) fn toggle_line_width(app: &mut SolveApp) {
    let page = &mut app.drawing_workspace.page;
    page.line_width = if page.line_width == LineWidthDisplay::Ideal { LineWidthDisplay::Paper } else { LineWidthDisplay::Ideal };
}

/// The open sheet's ideal-width scale, as a share of paper width (1 is 100 %).
pub(crate) fn line_width_scale_now(app: &SolveApp) -> f64 {
    line_width_scale(app.drawing_workspace.page.line_width_scale)
}

/// Set the open sheet's ideal-width scale. A value outside 25 %…400 % stays at 100 %.
pub(crate) fn set_line_width_scale(app: &mut SolveApp, scale: f64) {
    app.drawing_workspace.page.line_width_scale = line_width_scale(scale);
}

// Points per paper millimetre used for stroke width while ideal width is on. Zero follows the zoom.
std::thread_local! {
    static IDEAL_PEN_PER_MM: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
}

fn set_ideal_pen(per_mm: Option<f64>) {
    IDEAL_PEN_PER_MM.with(|cell| cell.set(per_mm.unwrap_or(0.0)));
}

fn ideal_pen() -> Option<f64> {
    IDEAL_PEN_PER_MM.with(|cell| {
        let per_mm = cell.get();
        (per_mm.is_finite() && per_mm > 0.0).then_some(per_mm)
    })
}

/// Share of the paper width used while ideal width is on: 1 is the width at 100 % true size.
/// Values outside 25 %…400 % are 100 %.
pub(crate) fn line_width_scale(value: f64) -> f64 {
    if value.is_finite() && (0.25..=4.0).contains(&value) { value } else { 1.0 }
}

/// Screen points of a stroke `width_mm` wide at `zoom_per_mm` points per paper millimetre, or at the
/// ideal pen when that is set, never thicker than the zoom's own width. Never thinner than `hair`
/// (one physical pixel, in points).
pub(crate) fn stroke_width_points(width_mm: f64, zoom_per_mm: f64, hair: f32) -> f32 {
    // Ideal width is the paper width at 100 % true size, but never thicker than the paper width
    // at the current zoom: below 100 % it thins with the drawing, down to one pixel.
    let per_mm = ideal_pen().map_or(zoom_per_mm, |ideal| ideal.min(zoom_per_mm));
    let width = (width_mm * per_mm) as f32;
    if width.is_finite() { width.max(hair) } else { hair }
}

/// The least and most the page zooms, as a share of true size.
pub const ZOOM: std::ops::RangeInclusive<f64> = 0.05..=32.0;
/// The calibration Preferences accepts.
pub const CALIBRATION: std::ops::RangeInclusive<f32> = 0.5..=2.0;
/// Most points a sheet's marks may flatten to before the page draws them coarser.
const MAX_POINTS: usize = 1 << 22;
/// How far from a mark's true path its flattened lines may stray, in physical pixels.
const TOLERANCE_PX: f64 = 0.2;
/// How close the pointer must come to an object's box to be over it, in points.
pub(crate) const HOVER_BAND: f64 = 6.0;
/// How close a table's side, or the placing tool's pointer, must come to a line to snap onto it, in
/// points: twice the hover band, as a corner is easier to reach than an edge.
const TABLE_SNAP_BAND: f64 = 2.0 * HOVER_BAND;
/// The paper's corner radius on screen, in points: very slight (D29).
const PAPER_CORNER: u8 = 4;

/// The sheet's colour on screen (Preferences › Design › Drawings › Sheet colour). White unless
/// another is chosen: paper is white, whatever the theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SheetColour {
    /// Follows the theme: White in a light theme, the theme's dark paper in a dark one (a theme
    /// file may set it: the Blueprint theme's is blueprint blue).
    Auto,
    White,
    /// White paper with every line in its ink, as before each kind of line had its colour (#18989).
    WhiteOneInk,
    Blueprint,
    /// Prussian Blue (Historical): a deeper blue with softer light lines.
    PrussianBlue,
}

impl SheetColour {
    /// In the order Preferences lists them.
    pub const ALL: [SheetColour; 5] =
        [SheetColour::Auto, SheetColour::White, SheetColour::WhiteOneInk, SheetColour::Blueprint, SheetColour::PrussianBlue];

    /// The colour stored as `s`. `auto` was the default's name while the default followed the
    /// theme: a setting saved then was never chosen, and reads as today's default, White.
    pub fn parse(s: &str) -> Option<SheetColour> {
        if s == "auto" {
            return Some(SheetColour::White);
        }
        SheetColour::ALL.into_iter().find(|c| c.id() == s)
    }

    /// Its stored name.
    pub fn id(self) -> &'static str {
        match self {
            SheetColour::Auto => "theme",
            SheetColour::White => "white",
            SheetColour::WhiteOneInk => "white_one_ink",
            SheetColour::Blueprint => "blueprint",
            SheetColour::PrussianBlue => "prussian_blue",
        }
    }

    fn label(self) -> &'static str {
        match self {
            SheetColour::Auto => "ui.sheet_page.colour.auto",
            SheetColour::White => "ui.sheet_page.colour.white",
            SheetColour::WhiteOneInk => "ui.sheet_page.colour.white_one_ink",
            SheetColour::Blueprint => "ui.sheet_page.colour.blueprint",
            SheetColour::PrussianBlue => "ui.sheet_page.colour.prussian_blue",
        }
    }

    /// The paper and its ink in a theme (`dark`), before the paper stands off the backdrop.
    pub fn paper(self, t: &Tokens, dark: bool) -> (Color32, Color32) {
        match self {
            SheetColour::Auto if dark => (t.paper_dark, t.paper_dark_ink),
            SheetColour::Auto | SheetColour::White | SheetColour::WhiteOneInk => (t.paper_white, t.paper_ink),
            SheetColour::Blueprint => (t.paper_blueprint, t.paper_blueprint_ink),
            SheetColour::PrussianBlue => (t.paper_prussian_blue, t.paper_prussian_blue_ink),
        }
    }

    /// The colours of each kind of line on this sheet in a theme (`dark`), in `PaperLine` order, or
    /// `None` when every line is the paper's one ink, as a blueprint is.
    pub fn lines(self, t: &Tokens, dark: bool) -> Option<[Color32; 5]> {
        match self {
            SheetColour::Auto if dark => Some(t.paper_dark_lines),
            SheetColour::Auto | SheetColour::White => Some(t.paper_lines),
            SheetColour::WhiteOneInk | SheetColour::Blueprint | SheetColour::PrussianBlue => None,
        }
    }
}

/// How light a colour looks, 0 to 1 (Rec. 709 weights on its sRGB values).
fn lightness(c: Color32) -> f32 {
    (0.2126 * f32::from(c.r()) + 0.7152 * f32::from(c.g()) + 0.0722 * f32::from(c.b())) / 255.0
}

/// How far apart in [`lightness`] the paper and the backdrop must be for the sheet's edge to show.
pub const STAND_OFF: f32 = 0.06;

/// The lightest colour; as a picture's tint, it keeps the picture's own colours.
const WHITE: Color32 = Color32::WHITE;

/// Lightest and darkest: what the stage, or failing that the paper, moves toward.
const ENDS: [Color32; 2] = [WHITE, Color32::BLACK];

/// The first of twenty steps from `from` toward `to`, at most `steps` of them, that stands off `other`.
fn toward(from: Color32, to: Color32, other: Color32, steps: u8) -> Option<Color32> {
    (1..=steps.min(20)).map(|k| from.lerp_to_gamma(to, f32::from(k) / 20.0)).find(|c| (lightness(*c) - lightness(other)).abs() >= STAND_OFF)
}

/// `paper` as shown on `backdrop`: as it is when the two are [`STAND_OFF`] apart, else moved
/// lighter where that's enough, else darker.
pub fn stand_off(paper: Color32, backdrop: Color32) -> Color32 {
    if (lightness(paper) - lightness(backdrop)).abs() >= STAND_OFF {
        return paper;
    }
    toward(paper, ENDS[0], backdrop, 20).or_else(|| toward(paper, ENDS[1], backdrop, 20)).unwrap_or(paper)
}

/// The stage behind the sheet and the paper on it (the design's "neutral stage with the paper on
/// it"): the paper keeps its colour and the stage moves away from it, darker behind a light sheet and
/// lighter behind a dark one, by at most two fifths of the way, until the two stand
/// [`STAND_OFF`] apart. Only when that isn't enough does the paper move instead ([`stand_off`]).
pub fn stage_and_paper(paper: Color32, backdrop: Color32) -> (Color32, Color32) {
    if (lightness(paper) - lightness(backdrop)).abs() >= STAND_OFF {
        return (backdrop, paper);
    }
    let away = if lightness(paper) >= 0.5 { ENDS[1] } else { ENDS[0] };
    match toward(backdrop, away, paper, 8) {
        Some(stage) => (stage, paper),
        None => (backdrop, stand_off(paper, backdrop)),
    }
}

/// The stage and paper the page draws on, now, and the colours it draws each kind of line in: ink,
/// hidden, centre, line and text ([`Marks::paint`]).
pub fn sheet_colours(app: &SolveApp) -> (Color32, Color32, [Color32; 5]) {
    let t = Tokens::get();
    let dark = solidcraft_theme::is_dark();
    let colour = SheetColour::parse(&app.preferences.drawing_sheet_colour).unwrap_or(SheetColour::White);
    let (paper, ink) = colour.paper(&t, dark);
    let (stage, paper) = stage_and_paper(paper, t.viewport_top);
    let [hidden, centre, line, text] = line_colours(&app.preferences, &t, colour, dark).unwrap_or([ink; 4]);
    (stage, paper, [ink, hidden, centre, line, text])
}

/// The colours you chose for each kind of line (Preferences › Design › Drawings), as exports and
/// Print take them.
pub fn chosen_line_colours(prefs: &crate::prefs::Prefs) -> LineColours {
    LineColours {
        hidden: prefs.drawing_hidden_line_colour,
        centre: prefs.drawing_centre_line_colour,
        line: prefs.drawing_dimension_line_colour,
        text: prefs.drawing_dimension_text_colour,
    }
}

/// The colour of each kind of line on a sheet of `colour` in a theme (`dark`): hidden, centre, line
/// and text, or `None` when every line is the paper's one ink. Yours where you chose one, else the
/// theme's: a theme file's `paper_lines` or `paper_dark_lines`, else SolidCraft's ([`SheetLines`]).
/// A note is drawn as a dimension is (its words as text, its leader as a line), so the theme's note
/// colour isn't read.
pub fn line_colours(prefs: &crate::prefs::Prefs, t: &Tokens, colour: SheetColour, dark: bool) -> Option<[Color32; 4]> {
    let [hidden, centre, line, text, _note] = colour.lines(t, dark)?.map(|c| [c.r(), c.g(), c.b()]);
    let theme = SheetLines { hidden, centre, line, text };
    Some(theme.with(chosen_line_colours(prefs).all()).all().map(crate::theme::model_color))
}

/// Points per paper millimetre at 100 %: (96 / 25.4) × `calibration` / `zoom_factor` (the UI scale),
/// so a millimetre measures a millimetre whatever the UI scale.
pub fn true_size(calibration: f32, zoom_factor: f32) -> f64 {
    let calibration = if CALIBRATION.contains(&calibration) { calibration } else { 1.0 };
    let zoom_factor = if zoom_factor.is_finite() && zoom_factor > 0.0 { zoom_factor } else { 1.0 };
    96.0 / 25.4 * f64::from(calibration) / f64::from(zoom_factor)
}

fn true_size_now(app: &SolveApp, ctx: &egui::Context) -> f64 {
    true_size(app.preferences.drawing_calibration, ctx.zoom_factor())
}

/// The page's view of its sheet, kept between frames and never saved.
pub struct Page {
    /// Its own camera, looking down on the paper (x right, y up, millimetres): the shared
    /// navigation moves it while the page has the pointer.
    cam: Camera,
    /// Points per paper millimetre: the zoom, kept as the canvas changes size.
    scale: f64,
    /// Host zoom used to calibrate the paper on the last sheet frame.
    host_zoom: f32,
    /// The sheet and the size it was last fitted to: Fit sheet again when either changes.
    fitted: Option<(u64, [u64; 2])>,
    /// The canvas size the sheet was fitted on, while nothing has moved it since: the sheet is
    /// fitted again when the canvas changes size (a window resized, a panel opened).
    fitted_on: Option<egui::Vec2>,
    /// The sheet shown, when the drawing still has it.
    sheet: Option<u64>,
    drawing: Option<(u64, u64)>,
    marks: Option<Marks>,
    /// The sheet's pictures' pixels on the GPU: they change apart from the marks, as each is drawn.
    pictures: PictureTextures,
    view_tools: view_tools::State,
    /// The automatic centre marks and lines the last frame drew, and the one picked (#34859).
    auto_marks: auto_marks::State,
    /// The object under the pointer on the last frame, as the selection names it: what a
    /// right-click's menu is about.
    hover: Option<solidcraft_engine::Sel>,
    /// The parts list under the pointer on the last frame. A table is not one of the selection's
    /// objects, so a right-click's menu finds it here ([`parts_list_under`]).
    parts_list: Option<u64>,
    /// What the last frame drew, in paint order: Select Other lists what is under the
    /// pointer from it ([`everything_under`]).
    objects: Arc<[SheetObject]>,
    /// What was chosen from that list last, and the list: a right-click that finds the same objects
    /// again is about it.
    chosen: Option<(Vec<Under>, Under)>,
    /// The sheet the last frame drew and where its paper was on screen: a right-click's menu finds
    /// the model line under the pointer with it ([`line_under`]).
    drawn_at: Option<(u64, OnScreen)>,
    /// What the last frame showed, for `ui.inspect`.
    shown: Option<Value>,
    /// On-screen stroke width for this sheet view. Never saved. Paper is the start.
    line_width: LineWidthDisplay,
    /// Ideal width as a share of paper width at true size. 1 is 100 %.
    line_width_scale: f64,
}

impl Default for Page {
    fn default() -> Self {
        let cam = Camera { yaw: 0.0, pitch: std::f64::consts::FRAC_PI_2, fov: 0.0, distance: 1000.0, ..Camera::default() };
        Page {
            cam,
            scale: true_size(1.0, 1.0),
            host_zoom: 1.0,
            fitted: None,
            fitted_on: None,
            sheet: None,
            drawing: None,
            marks: None,
            pictures: PictureTextures::default(),
            view_tools: Default::default(),
            auto_marks: Default::default(),
            hover: None,
            parts_list: None,
            objects: Arc::from([]),
            chosen: None,
            drawn_at: None,
            shown: None,
            line_width: LineWidthDisplay::Paper,
            line_width_scale: 1.0,
        }
    }
}

/// Load one view's camera/cache without copying its authored sheet or selection.
pub(crate) fn activate_view(app: &mut SolveApp, id: u64) {
    let open: Vec<_> = crate::view_windows::layout_views(app)
        .into_iter()
        .filter(|(_, view)| view.kind == solidcraft_views::ViewKind::Sheet)
        .map(|(_, view)| view.id)
        .collect();
    let mut sheets: Vec<_> = crate::view_windows::layout_views(app)
        .into_iter()
        .filter(|(_, view)| view.kind == solidcraft_views::ViewKind::Sheet)
        .filter_map(|(_, view)| crate::sheet_views::resolve_for_session(&app.session, view.subject.as_deref()))
        .collect();
    if app.drawing_workspace.page_view == 0
        && let Some(((_, drawing), sheet)) = app.drawing_workspace.page.drawing.zip(app.drawing_workspace.page.sheet)
    {
        sheets.push((drawing, sheet));
    }
    let state = &mut app.drawing_workspace;
    if state.page_view != id {
        let outgoing = std::mem::take(&mut state.page);
        state.pages.insert(state.page_view, outgoing);
        state.page = state.pages.remove(&id).unwrap_or_default();
        state.page_view = id;
    }
    state.pages.retain(|view, _| *view == 0 || open.contains(view));
    state.sheet_selection.retain(|key, _| sheets.contains(key));
    state.sheet_picks.retain(|key, _| sheets.contains(key));
}

pub(crate) fn retire_closed(app: &mut SolveApp) {
    let current = app.drawing_workspace.page_view;
    let survives = current == 0
        || crate::view_windows::layout_views(app).into_iter().any(|(_, view)| view.id == current && view.kind == solidcraft_views::ViewKind::Sheet);
    activate_view(app, if survives { current } else { 0 });
}

/// Scope passive painting to an exact sheet. Focus, history and the command receiver return intact.
pub(crate) fn show_view(app: &mut SolveApp, ui: &mut egui::Ui, id: u64) -> bool {
    let descriptor = crate::view_windows::layout_views(app)
        .into_iter()
        .find(|(_, view)| view.id == id && view.kind == solidcraft_views::ViewKind::Sheet)
        .map(|(_, view)| view.clone());
    let Some(descriptor) = descriptor else {
        message(ui, ui.max_rect(), tr!(app, "sheet_views.missing"), Tokens::get().error);
        return true;
    };
    // New drawing… closed the drawing this focused Sheet shows: the setup page takes its place.
    if app.session.view_context.focused() == id && crate::drawing_workspace::left_for_new(app).is_some() {
        crate::drawing_workspace::show_setup(app, ui);
        return true;
    }
    let subject = descriptor.subject;
    let (drawing, sheet) = match crate::sheet_views::resolve(app, subject.as_deref()) {
        Ok(owner) => owner,
        Err(error) => {
            message(ui, ui.max_rect(), &error, Tokens::get().error);
            return true;
        }
    };
    let previous = (
        app.drawing_workspace.page_view,
        app.session.open_drawing,
        app.ui.tab.clone(),
        app.session.model_focus,
        app.ui.ribbon_context.clone(),
        app.ui.mode_return_tab.clone(),
    );
    // Navigation is still a command, and its receiver prunes foreign drawing picks.
    // Only the actual focused view may change the authoritative selection.
    let focused_selection = (app.session.view_context.focused() != id).then(|| app.session.selection.clone());
    activate_view(app, id);
    app.session.open_drawing = Some(drawing);
    app.session.model_focus = false;
    select_sheet(app, sheet);
    if !crate::drawing_workspace::active(app) {
        app.ui.tab = "DRAWING LAYOUT".into();
    }
    if focused_selection.is_none() {
        // The focused view's selected object shows its options, as on the classic Drawing canvas.
        crate::drawing_workspace::follow_selection(app);
    }
    let shown = show(app, ui);
    app.session.open_drawing = previous.1;
    app.session.model_focus = previous.3;
    app.ui.tab = previous.2;
    app.ui.ribbon_context = previous.4;
    app.ui.mode_return_tab = previous.5;
    if let Some(selection) = focused_selection {
        app.session.selection = selection;
    }
    activate_view(app, previous.0);
    shown
}

pub(crate) fn view_badge(app: &SolveApp, id: u64, ctx: &egui::Context) -> Option<(String, String)> {
    let view = app.docs.views.get(id).filter(|view| view.kind == solidcraft_views::ViewKind::Sheet)?;
    let (drawing, sheet) = crate::sheet_views::resolve(app, view.subject.as_deref()).ok()?;
    let sheet = app.session.doc.drawing(drawing)?.sheets.iter().find(|record| record.id == sheet)?;
    let paper = match sheet.sheet.size {
        solidcraft_engine::geom::drawing_sheet::SheetSize::Standard(size) => format!("{size:?}"),
        solidcraft_engine::geom::drawing_sheet::SheetSize::Custom { sides_mm } => format!("{} × {}", sides_mm[0], sides_mm[1]),
    };
    let page = if app.drawing_workspace.page_view == id { Some(&app.drawing_workspace.page) } else { app.drawing_workspace.pages.get(&id) };
    let state = match page {
        Some(page) if page.fitted_on.is_none() && page.fitted.is_some() => {
            tr!("sheet_views.zoom", value = &shown_percent(page.scale / true_size_now(app, ctx)).to_string())
        }
        _ => tr!(app, "sheet_views.fit").to_owned(),
    };
    Some((paper, state))
}

/// The canvas sheet, also used by actions that need a default sheet.
pub(crate) fn active_sheet(app: &SolveApp) -> Option<u64> {
    let drawing = app.session.drawing(drawing_scene::CMD).ok()?;
    let page = &app.drawing_workspace.page;
    page.sheet
        .filter(|id| page.drawing == Some((app.session.uid, drawing.id)) && drawing.sheets.iter().any(|s| s.id == *id))
        .or_else(|| drawing.sheets.first().map(|s| s.id))
}

pub(crate) fn select_sheet(app: &mut SolveApp, sheet: u64) {
    let Ok(drawing) = app.session.drawing(drawing_scene::CMD) else { return };
    if !drawing.sheets.iter().any(|s| s.id == sheet) {
        return;
    }
    let page = &mut app.drawing_workspace.page;
    let owner = (app.session.uid, drawing.id);
    if page.drawing != Some(owner) || page.sheet != Some(sheet) {
        page.drawing = Some(owner);
        page.sheet = Some(sheet);
        page.fitted = None;
        page.fitted_on = None;
        page.marks = None;
        page.pictures = PictureTextures::default();
        page.view_tools = Default::default();
        page.hover = None;
        page.parts_list = None;
        page.drawn_at = None;
        page.shown = None;
    }
}

/// The object of the open drawing under the pointer on the last frame, as the selection names it.
pub(crate) fn hovered(app: &SolveApp) -> Option<solidcraft_engine::Sel> {
    app.drawing_workspace.page.hover.clone()
}

/// The parts list under the pointer on the last frame: a right-click's menu offers Renumber for it.
pub(crate) fn parts_list_under(app: &SolveApp) -> Option<u64> {
    app.drawing_workspace.page.parts_list
}

/// Something under the pointer on the sheet, as Select Other lists it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Under {
    /// An object of the drawing, by its id.
    Object(u64),
    /// An automatic centre mark, or centre line: part of its view, picked on its own.
    AutoMark(auto_marks::Which),
}

impl Under {
    /// Whether it is selected, or for an automatic mark picked.
    fn is_selected(&self, app: &SolveApp) -> bool {
        match self {
            Self::Object(id) => app.session.selection.iter().any(|sel| matches!(sel, solidcraft_engine::Sel::Drawing { object, .. } if object == id)),
            Self::AutoMark(which) => auto_marks::is_picked(app, which),
        }
    }
}

/// One row of Select Other on a sheet.
#[derive(Clone, Debug)]
pub(crate) struct Listed {
    pub under: Under,
    /// Its name in the browser.
    pub label: String,
    pub icon: &'static str,
}

/// Everything under screen point `at` on the sheet the last frame drew: what a click there selects
/// first, then what lies beneath it. An automatic centre mark or line comes before the view it is
/// part of and after what is placed over that; beneath a table, which isn't selected, none is found.
pub(crate) fn everything_under(app: &SolveApp, at: Pos2) -> Vec<Under> {
    let page = &app.drawing_workspace.page;
    let (Some((_, on_screen)), Ok(drawing)) = (page.drawn_at, app.session.drawing(drawing_scene::CMD)) else { return Vec::new() };
    let point = on_screen.paper(at);
    let hits = drawing_scene::hits(&page.objects, point, HOVER_BAND / on_screen.scale);
    let covered = hits.first().is_some_and(|hit| matches!(hit.kind, ObjectKind::PartsList | ObjectKind::RevisionTable));
    let mut all: Vec<_> = hits.into_iter().map(|hit| hit.object).filter(|object| drawing.has_object(*object)).collect();
    let beneath = all.split_off(all.iter().take_while(|object| drawing.view(**object).is_none()).count());
    let marks = if covered { Vec::new() } else { auto_marks::all_at(app, point, on_screen) };
    let marks = marks.iter().map(|mark| Under::AutoMark(auto_marks::Which::of(mark)));
    let all = all.into_iter().map(Under::Object).chain(marks).chain(beneath.into_iter().map(Under::Object));
    // A click on a section's cutting line selects the section ([`drawing_scene::hit_sheet`]).
    let cut = auto_marks::cut_at(app, point, on_screen).map(Under::Object);
    cut.iter().cloned().chain(all.filter(|under| Some(under) != cut.as_ref())).collect()
}

/// The rows of Select Other at screen point `at`: [`everything_under`] it, by name.
pub(crate) fn listed_under(app: &SolveApp, at: Pos2) -> Vec<Listed> {
    let Some(sheet) = active_sheet(app) else { return Vec::new() };
    let row = |under: Under| {
        let (label, icon) = match &under {
            Under::Object(id) => crate::drawing_workspace::browser::object_name(app, sheet, *id)?,
            Under::AutoMark(mark) if mark.line => (tr!(app, "ui.drawing_panel.center_line").to_owned(), "drawing_centre_line"),
            Under::AutoMark(_) => (tr!(app, "ui.drawing_panel.center_mark").to_owned(), "drawing_centre_mark"),
        };
        Some(Listed { under, label, icon })
    };
    everything_under(app, at).into_iter().filter_map(row).collect()
}

/// Select `under`, chosen in Select Other opened at `at`: with `add` beside what is selected, with
/// `toggle` out of it if it is in. An automatic mark takes the selection's place.
pub(crate) fn choose(app: &mut SolveApp, at: Pos2, under: Under, add: bool, toggle: bool) {
    let list = everything_under(app, at);
    match &under {
        Under::Object(object) => {
            let Ok(drawing) = app.session.drawing(drawing_scene::CMD).map(|drawing| drawing.id) else { return };
            crate::viewport::select(app, Some(solidcraft_engine::Sel::Drawing { drawing, object: *object }), add, toggle);
        }
        Under::AutoMark(which) => {
            if let Some(mark) = auto_marks::find(app, which) {
                auto_marks::pick(app, mark);
            }
        }
    }
    app.drawing_workspace.page.chosen = Some((list, under));
}

/// What was chosen from the things in `list` last, while it is still selected: the menu opened on
/// the same things again is about it, not about what covers it. Of two marks as near the pointer,
/// either may come first, so their order says nothing.
pub(crate) fn chosen_from(app: &SolveApp, list: &[Under]) -> Option<Under> {
    let (of, chosen) = app.drawing_workspace.page.chosen.as_ref()?;
    let same = of.len() == list.len() && of.iter().all(|under| list.contains(under));
    (same && chosen.is_selected(app)).then(|| chosen.clone())
}

/// The model line under screen point `at` on the sheet the last frame drew, within the band the
/// page's hover uses: the view it is in and the body that drew it. Returns `None` over empty
/// canvas or before the sheet has been drawn.
pub(crate) fn line_under(app: &mut SolveApp, at: Pos2) -> Option<(u64, solidcraft_engine::drawing_view::Shown)> {
    let (sheet, on_screen) = app.drawing_workspace.page.drawn_at?;
    let point = on_screen.paper(at);
    let band = HOVER_BAND / on_screen.scale;
    drawing_scene::line_at(&mut app.session, sheet, point, band).ok().flatten().map(|hit| (hit.view, hit.body))
}

/// The sheet shown and the point on its paper under screen point `at`, as the page last drew it.
pub(crate) fn paper_under(app: &SolveApp, at: Pos2) -> Option<(u64, Vec2)> {
    let (sheet, on_screen) = app.drawing_workspace.page.drawn_at?;
    Some((sheet, on_screen.paper(at)))
}

/// Fit Sheet: the sheet is framed again on the next frame.
pub fn fit(app: &mut SolveApp) {
    app.drawing_workspace.page.fitted = None;
    // Discard the previous wheel gesture's smoothing tail. Shared navigation still
    // applies fresh wheel events and restores the user's smoothing choice at idle.
    app.viewport.wheel_zoom_raw_until_idle = true;
}

/// Clear the selected view or cancel its drag.
pub(crate) fn clear_view_selection(app: &mut SolveApp) -> bool {
    view_tools::clear(app) || auto_marks::clear(app)
}

/// Whether the pointer was on something placed on a view, or beside one, on the last frame: it
/// covers the view's automatic centre marks and lines (#34859).
pub(crate) fn over_placed(app: &SolveApp) -> bool {
    match &app.drawing_workspace.page.hover {
        Some(solidcraft_engine::Sel::Drawing { object, .. }) => {
            app.session.drawing(drawing_scene::CMD).ok().is_none_or(|drawing| drawing.view(*object).is_none())
        }
        _ => false,
    }
}

/// The sheet's selected drawing view, shared by every camera that shows that sheet.
pub(crate) fn selected_drawing_view(app: &SolveApp) -> Option<u64> {
    let sheet = active_sheet(app)?;
    let drawing = app.session.drawing(drawing_scene::CMD).ok()?;
    match app.session.selection.as_slice() {
        [solidcraft_engine::Sel::Drawing { drawing: owner, object }]
            if *owner == drawing.id && drawing.view(*object).is_some_and(|view| view.sheet == sheet) =>
        {
            Some(*object)
        }
        _ => None,
    }
}

/// The sheet at true size, about the canvas's centre.
pub fn actual_size(app: &mut SolveApp, ctx: &egui::Context) {
    set_zoom(app, ctx, 1.0);
}

/// The sheet at `zoom` (1 is 100 %), about the canvas's centre, within [`ZOOM`].
pub fn set_zoom(app: &mut SolveApp, ctx: &egui::Context, zoom: f64) {
    set_zoom_at(app, ctx.zoom_factor(), zoom);
}

fn set_zoom_at(app: &mut SolveApp, host_zoom: f32, zoom: f64) {
    if zoom.is_finite() {
        app.drawing_workspace.page.fitted_on = None;
        app.drawing_workspace.page.scale = true_size(app.preferences.drawing_calibration, host_zoom) * zoom.clamp(*ZOOM.start(), *ZOOM.end());
    }
}

pub(crate) fn set_navigation_zoom(app: &mut SolveApp, zoom: f64) {
    set_zoom_at(app, app.drawing_workspace.page.host_zoom, zoom);
}

pub(crate) fn navigation_percent(app: &SolveApp) -> f32 {
    let page = &app.drawing_workspace.page;
    shown_percent(page.scale / true_size(app.preferences.drawing_calibration, page.host_zoom))
}

/// The current zoom readout, measured against the calibrated paper scale.
pub(crate) fn zoom_percent(app: &SolveApp, ctx: &egui::Context) -> f32 {
    shown_percent(app.drawing_workspace.page.scale / true_size_now(app, ctx))
}

/// What the page showed on its last frame (`ui.inspect`'s `sheet_page`): null while no sheet is shown.
pub fn inspect(app: &SolveApp) -> Value {
    if crate::drawing_workspace::active(app) { app.drawing_workspace.page.shown.clone().unwrap_or(Value::Null) } else { Value::Null }
}

/// The paper's camera drives the shared navigation for a frame: the Design camera, its animation
/// and pending framing are left as they were (as the Render result's camera does).
fn with_sheet_camera(app: &mut SolveApp, navigate: impl FnOnce(&mut SolveApp)) {
    let mut cam = app.drawing_workspace.page.cam;
    crate::navigation::with_camera(app, &mut cam, navigate);
    app.drawing_workspace.page.cam = cam;
}

/// Where paper millimetres land on the canvas, and back.
#[derive(Clone, Copy, Debug)]
pub(crate) struct OnScreen {
    centre: Pos2,
    target: Vec2,
    scale: f64,
}

impl OnScreen {
    /// A sheet shown one point a millimetre round its origin, for a tool's test.
    #[cfg(test)]
    pub(crate) fn for_test() -> OnScreen {
        OnScreen { centre: Pos2::ZERO, target: Vec2::ZERO, scale: 1.0 }
    }

    fn of(cam: &Camera, canvas: Rect) -> OnScreen {
        let scale = f64::from(canvas.height().max(1.0)) / (2.0 * cam.half_height());
        OnScreen { centre: canvas.center(), target: Vec2::new(cam.target.x, cam.target.y), scale }
    }

    pub(crate) fn screen(self, p: Vec2) -> Pos2 {
        let x = f64::from(self.centre.x) + (p.x - self.target.x) * self.scale;
        let y = f64::from(self.centre.y) - (p.y - self.target.y) * self.scale;
        pos2(x as f32, y as f32)
    }

    fn paper(self, p: Pos2) -> Vec2 {
        let x = self.target.x + f64::from(p.x - self.centre.x) / self.scale;
        let y = self.target.y - f64::from(p.y - self.centre.y) / self.scale;
        Vec2::new(x, y)
    }

    fn rect(&self, b: &Aabb2) -> Rect {
        Rect::from_two_pos(self.screen(b.min), self.screen(b.max))
    }

    pub(crate) fn paint_preview(self, painter: &egui::Painter, marks: &Marks, position: Vec2, ink: Color32) {
        let shifted = Self { centre: self.screen(position), target: Vec2::ZERO, scale: self.scale };
        let clip = painter.clip_rect();
        // A preview shows the frames of its pictures: its pixels aren't drawn until it is placed.
        marks.paint(painter, &shifted, shifted.visible(clip), [ink; 5], painter.ctx().pixels_per_point(), &PictureTextures::default());
    }

    fn visible(&self, canvas: Rect) -> Aabb2 {
        let mut b = Aabb2::EMPTY;
        b.add(self.paper(canvas.min));
        b.add(self.paper(canvas.max));
        b
    }
}

/// The camera that shows `size` paper millimetres whole in `area`, a part of `canvas`, within
/// [`ZOOM`] of `true_size`: its target and the scale, in points per millimetre.
fn framed(canvas: Rect, area: Rect, size: Vec2, true_size: f64) -> (Vec2, f64) {
    let margin = Tokens::get().space_24;
    let (_, scale) = sheet_fit(area, size, None, true_size, margin).unwrap_or((Vec2::ZERO, true_size.max(1e-9)));
    let x = size.x / 2.0 - f64::from(area.center().x - canvas.center().x) / scale;
    let y = size.y / 2.0 + f64::from(area.center().y - canvas.center().y) / scale;
    (Vec2::new(x, y), scale)
}

/// Pure cell fit; manual pan/zoom is preserved. Fitted paper may shrink below manual zoom limits.
pub(crate) fn sheet_fit(cell: Rect, paper: Vec2, manual: Option<(Vec2, f64)>, true_size: f64, padding: f32) -> Option<(Vec2, f64)> {
    if !cell.is_finite()
        || !cell.is_positive()
        || !paper.x.is_finite()
        || !paper.y.is_finite()
        || paper.x <= 0.0
        || paper.y <= 0.0
        || !true_size.is_finite()
        || true_size <= 0.0
        || !padding.is_finite()
        || padding < 0.0
    {
        return None;
    }
    if let Some((target, scale)) = manual {
        return (target.x.is_finite() && target.y.is_finite() && scale.is_finite() && scale > 0.0).then_some((target, scale));
    }
    let padding = padding.min(cell.width().min(cell.height()) * 0.25);
    let scale =
        (f64::from(cell.width() - 2.0 * padding) / paper.x).min(f64::from(cell.height() - 2.0 * padding) / paper.y).min(true_size * ZOOM.end());
    (scale.is_finite() && scale > 0.0).then_some((paper * 0.5, scale))
}

/// The part of the canvas no ribbon, Browser, History or navigation bar covers.
fn free_area(app: &SolveApp, canvas: Rect) -> Rect {
    let mut area = crate::shell::workspace_content(app, crate::shell::content_rect(app, canvas));
    // The ribbon, the Browser and the History float over the canvas in the classic layout: the
    // sheet is framed beside them, not under them (#19070). Each takes the side that costs the paper the least room.
    let around = area;
    for cover in app.shell.cards.iter().copied().chain(app.shell.browser.filter(|_| app.ui.show_browser)).chain(app.shell.history) {
        if !cover.is_finite() || !cover.is_positive() || !cover.intersects(area) {
            continue;
        }
        // The cover takes the side that costs the paper the least room, whatever its shape: a
        // short or folded side Browser is wider than tall, yet still takes the left, and the
        // ribbon, which reaches the right edge too, takes the top.
        let cost = [
            (cover.right() - area.min.x).max(0.0) * area.height(),
            (area.max.x - cover.left()).max(0.0) * area.height(),
            (cover.bottom() - area.min.y).max(0.0) * area.width(),
            (area.max.y - cover.top()).max(0.0) * area.width(),
        ];
        let nearest = (0..4).min_by(|&a, &b| cost[a].total_cmp(&cost[b])).unwrap_or(0);
        match nearest {
            0 => area.min.x = area.min.x.max(cover.right()),
            1 => area.max.x = area.max.x.min(cover.left()),
            2 => area.min.y = area.min.y.max(cover.bottom()),
            _ => area.max.y = area.max.y.min(cover.top()),
        }
    }
    if !area.is_positive() {
        area = around;
    }
    // Nor the navigation bar: Fit sheet puts the paper above it (below it when the bar is at the
    // top), as the design's layout board does. The compass's corner stays free: the sheet has none.
    let Some(bar) = app.viewport.layout.as_ref().map(|l| l.navigation).filter(|r| r.is_positive() && r.intersects(area)) else {
        return area;
    };
    let mut free = area;
    if bar.center().y > area.center().y {
        free.max.y = free.max.y.min(bar.top());
    } else {
        free.min.y = free.min.y.max(bar.bottom());
    }
    if free.is_positive() { free } else { area }
}

/// The camera's distance that shows `scale` points per millimetre on a canvas `height` tall.
fn distance_for(scale: f64, height: f32) -> f64 {
    (f64::from(height.max(1.0)) / (2.0 * scale.max(1e-9) * 0.4)).clamp(1e-3, 1e7)
}

/// Selects this sheet for the worker, then reads the scene after its tick. The final synchronous
/// step can finish with no work left, so painting the earlier scene would miss its new marks.
fn scene_for_frame(app: &mut SolveApp, sheet: u64) -> solidcraft_engine::Result<(drawing_scene::SheetView, bool)> {
    drawing_scene::extract(&mut app.session, sheet)?;
    let working = crate::drawing_jobs::tick(app);
    let view = drawing_scene::extract(&mut app.session, sheet)?;
    Ok((view, working))
}

/// Draws the sheet of the drawing open, and says whether there was one to draw: without a drawing
/// open the workspace shows its own message.
pub fn show(app: &mut SolveApp, ui: &mut egui::Ui) -> bool {
    app.drawing_workspace.page.shown = None;
    let Ok(drawing) = app.session.drawing(drawing_scene::CMD).cloned() else {
        if crate::drawing_workspace::placing_view(app) || crate::drawing_workspace::placing_break(app) {
            crate::drawing_workspace::close_panel(app);
        }
        app.drawing_workspace.page = Page::default();
        return false;
    };
    let Some(sheet) = active_sheet(app) else {
        return false;
    };
    select_sheet(app, sheet);
    crate::drawing_workspace::say_other_projection(app, ui.ctx(), &drawing);
    let t = Tokens::get();
    let canvas = ui.max_rect();
    let (stage, paper, colours) = sheet_colours(app);
    ui.painter().rect_filled(canvas, 0.0, stage);
    app.viewport.rect = Some(canvas);
    crate::viewport::refresh_layout(app, ui.ctx());
    // While Select Other is open, a press beside it only closes it, and only its row lights up.
    let listing = crate::select_other::is_open(app);
    let response = ui.allocate_rect(canvas, if listing { Sense::hover() } else { Sense::click_and_drag() });
    let (view, working) = match scene_for_frame(app, sheet) {
        Ok(view) => view,
        Err(e) => {
            message(ui, canvas, &e.to_string(), t.error);
            return true;
        }
    };
    auto_marks::keep(app, view.auto_marks.clone(), view.cuts.clone());
    // A view worked out beside the window, or text waiting for its font: look again soon.
    if working || view.waiting_for_fonts {
        ui.ctx().request_repaint_after(Duration::from_millis(16));
    }
    let size = view.scene.size_mm;
    let base = true_size_now(app, ui.ctx());
    let owns_tools = app.drawing_workspace.page_view == 0 || app.session.view_context.focused() == app.drawing_workspace.page_view;
    let key = (sheet, [size.x.to_bits(), size.y.to_bits()]);
    let page = &mut app.drawing_workspace.page;
    page.host_zoom = ui.ctx().zoom_factor();
    if page.fitted_on.is_some_and(|size| size != canvas.size()) {
        page.fitted = None;
    }
    if page.fitted != Some(key) {
        let area = free_area(app, canvas);
        let (target, scale) = framed(canvas, area, size, base);
        let page = &mut app.drawing_workspace.page;
        page.cam.target.x = target.x;
        page.cam.target.y = target.y;
        page.scale = scale;
        page.fitted = Some(key);
        page.fitted_on = Some(canvas.size());
    }
    let framed_as = (app.drawing_workspace.page.cam.target, app.drawing_workspace.page.scale);
    let page = &mut app.drawing_workspace.page;
    page.cam.distance = distance_for(page.scale, canvas.height());
    let before_navigation = OnScreen::of(&page.cam, canvas);
    // As in the model, a primary drag the navigation does not take is a box selection.
    let mut box_free = true;
    if !owns_tools
        || !view_tools::owns_drag(app, &response, before_navigation, &drawing, &view.objects, &view.cuts, &view.stale, &view.balloons, &view.centres)
    {
        with_sheet_camera(app, |app| {
            let input = crate::navigation::handle(app, ui, canvas, &response, crate::navigation::NavCanvas::DrawingSheet);
            box_free = input.primary_nav.is_none() && input.mode.is_none();
        });
    } else {
        box_free = false;
    }
    let page = &mut app.drawing_workspace.page;
    let scale = OnScreen::of(&page.cam, canvas).scale;
    page.scale = if scale.is_finite() && scale > 0.0 {
        if page.fitted_on.is_some() {
            scale.min(base * ZOOM.end())
        } else {
            // A tiny cell can fit below the manual zoom floor. Panning must retain that scale.
            scale.clamp(page.scale.min(base * ZOOM.start()), base * ZOOM.end())
        }
    } else {
        base
    };
    page.cam.distance = distance_for(page.scale, canvas.height());
    // Moved by the user, not only worked out again from its distance.
    if page.cam.target != framed_as.0 || (page.scale / framed_as.1 - 1.0).abs() > 1e-9 {
        page.fitted_on = None;
    }
    let at = OnScreen::of(&page.cam, canvas);
    let ppp = f64::from(ui.ctx().pixels_per_point().max(0.1));
    // One flattening per zoom octave: finer than a fifth of a pixel at its most zoomed out.
    let wanted = (TOLERANCE_PX / (at.scale * ppp)).max(1e-5);
    let tolerance = 2f64.det_powi(wanted.det_log2().floor() as i32);
    let detail = canvas.width() >= 160.0;
    if page.marks.as_ref().is_none_or(|m| m.generation != view.generation || m.tolerance != tolerance || m.detail != detail) {
        page.marks = Some(Marks::for_sheet(&view.scene, view.generation, tolerance, detail, page.marks.take()));
    }
    let max_side = ui.ctx().input(|i| i.max_texture_side);
    page.pictures.sync(ui.ctx(), &view.pictures, max_side);
    let painter = ui.painter().with_clip_rect(canvas.intersect(ui.clip_rect()));
    let sheet_rect = at.rect(&Aabb2 { min: Vec2::ZERO, max: size });
    // A very slight rounded corner, on screen only (D29): an export stays square.
    let mut shadow = ui_kit::Container::popup_frame(&ui.ctx().global_style()).shadow;
    shadow.color = shadow.color.gamma_multiply(0.3);
    painter.add(shadow.as_shape(sheet_rect, PAPER_CORNER));
    painter.rect_filled(sheet_rect, PAPER_CORNER, paper);
    painter.rect_stroke(sheet_rect, PAPER_CORNER, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
    let visible = at.visible(canvas);
    // A dimension a sheet drag lays out where it goes isn't drawn where it was, nor lit there.
    let live = crate::dim_view::preview().map(|(items, way, _)| view_tools::live_dimensions(&drawing, &items, way)).unwrap_or_default();
    let page = &app.drawing_workspace.page;
    let ideal = page.line_width == LineWidthDisplay::Ideal;
    let pen_scale = line_width_scale(page.line_width_scale);
    set_ideal_pen(ideal.then(|| true_size_now(app, ui.ctx()) * pen_scale));
    if let Some(marks) = &page.marks {
        marks.paint_with(&painter, &at, visible, colours, ppp as f32, &page.pictures, &live, app.mesh_pictures.as_ref());
    }
    crate::scenario::publish_rect("sheet:paper", sheet_rect);
    if app.drawing_workspace.page_view != 0 {
        crate::scenario::publish_rect(&format!("sheet:paper:{}", app.drawing_workspace.page_view), sheet_rect);
    }
    let hover_screen = response.hover_pos().filter(|p| !listing && !crate::shell::covered(app, *p));
    // Views and annotations use sheet coordinates throughout the unobstructed canvas.
    // Preview them with the same clip as their ink. Images and the title block stay on paper.
    let hover = hover_screen.map(|p| at.paper(p)).filter(|p| p.is_finite());
    let on_paper = hover.filter(|p| (0.0..=size.x).contains(&p.x) && (0.0..=size.y).contains(&p.y));
    let placing = owns_tools && crate::drawing_workspace::placement::on_sheet(app, &painter, at, &drawing, sheet, hover, response.clicked());
    // Each tool's hold on the click is read before it runs: Detail and Section put themselves away
    // on the click that makes their view, and that click is still theirs, never a pick.
    let placing_detail = owns_tools && crate::drawing_workspace::placing_detail(app);
    if placing_detail {
        crate::drawing_workspace::detail::follow_sheet(app, sheet);
        if let Some(point) = hover {
            crate::drawing_workspace::detail::on_sheet(app, &painter, at, &view.objects, sheet, point, response.clicked());
        }
    }
    let placing_section = owns_tools && crate::drawing_workspace::placing_section(app);
    if placing_section {
        crate::drawing_workspace::section::follow_sheet(app, sheet);
        if let Some(point) = hover {
            let drawn = crate::drawing_workspace::section::Drawn { objects: &view.objects, marks: &view.mark_middles };
            crate::drawing_workspace::section::on_sheet(app, &painter, at, drawn, sheet, point, response.clicked());
        }
    }
    let placing_break = owns_tools && crate::drawing_workspace::placing_break(app);
    if placing_break {
        crate::drawing_workspace::breaks::on_sheet(app, &painter, at, &view, sheet, hover, response.clicked() && !response.double_clicked());
    }
    let placing_note = owns_tools && crate::drawing_workspace::placing_note(app);
    if placing_note && let Some(point) = hover {
        crate::drawing_workspace::note::on_sheet(app, &painter, at, point, sheet, response.clicked());
    }
    // Read before the tool runs, as the note's: the click that places a table (and opens a list's
    // panel) isn't the sheet's own click too.
    let placing_table = owns_tools && crate::drawing_workspace::placing_parts_list(app);
    if placing_table && let Some(point) = hover {
        // The suppress-snap keys held: the table goes where the pointer has it, as when it is dragged.
        let off = crate::prefs::suppress_sketch_snap_held(app, ui.input(|input| input.modifiers));
        let band = if off { 0.0 } else { TABLE_SNAP_BAND / at.scale };
        crate::drawing_workspace::table_place::on_sheet(app, &painter, at, &drawing, &view.objects, sheet, point, band, response.clicked());
    }
    // A GD&T tool picks what it controls, then places it; an open editor draws its changes.
    let gdt_open = owns_tools && crate::drawing_workspace::gdt_open(app);
    let gdt_clicks = gdt_open && crate::drawing_workspace::gdt_takes_clicks(app);
    if gdt_open {
        let clicked = gdt_clicks && response.clicked() && !response.double_clicked();
        crate::drawing_workspace::gdt::on_sheet(app, &painter, at, sheet, hover, HOVER_BAND / at.scale, &view.objects, clicked);
    }
    let placing_dimension = owns_tools && crate::drawing_workspace::placing_dimension(app);
    // What is placed on the sheet under the pointer (a dimension's text, a note, a GD&T frame, a
    // table…) comes before the tool's pick, as a sketch dimension's text does: it lights up and
    // drags, and nothing under it is picked. Not once the picks are made, when a click anywhere
    // places the new dimension.
    let band = HOVER_BAND / at.scale;
    let annotation = hover
        .filter(|_| placing_dimension && !crate::drawing_workspace::dimension::has_picks(app))
        .and_then(|p| drawing_scene::hit(&view.objects, p, band).map(|hit| (p, hit)))
        .filter(|(_, hit)| view_tools::placed(hit.kind))
        .filter(|(p, hit)| hit.kind != ObjectKind::Dimension || view_tools::over_text(app, hit.object, *p, band))
        .map(|(_, hit)| hit);
    if placing_dimension
        && annotation.is_none()
        && !view_tools::dragging_dimension()
        && let Some(point) = hover
    {
        // The second click of a double-click is not a click of the tool's: it would place the
        // dimension where the first click picked its edge, on top of the edge.
        let clicks = crate::drawing_workspace::dimension::Clicks::of_frame(response.clicked(), response.double_clicked());
        crate::drawing_workspace::dimension::on_sheet(app, &painter, at, sheet, point, HOVER_BAND / at.scale, clicks);
    }
    let placing_balloon = owns_tools && crate::drawing_workspace::placing_balloon(app);
    if placing_balloon && let Some(point) = hover {
        // As the Dimension tool's: the second click of a double-click is not one of the tool's.
        let clicked = response.clicked() && !response.double_clicked();
        crate::drawing_workspace::balloon::on_sheet(app, &painter, at, sheet, point, band, clicked);
    }
    let placing_image = owns_tools && crate::drawing_workspace::placing_image(app);
    if placing_image && let Some(point) = on_paper {
        let image_painter = painter.with_clip_rect(sheet_rect.intersect(painter.clip_rect()));
        crate::drawing_workspace::insert_image::on_sheet(app, &image_painter, at, sheet, point, response.clicked());
    }
    let placing_centre_mark = owns_tools && crate::drawing_workspace::placing_centre_mark(app);
    if placing_centre_mark && let Some(point) = hover {
        // One mark for a double-click, not one for each of its clicks.
        let clicked = response.clicked() && !response.double_clicked();
        crate::drawing_workspace::centre_mark::on_sheet(app, &painter, at, &view.objects, sheet, point, band, clicked);
    }
    let placing_centre_line = owns_tools && crate::drawing_workspace::placing_centre_line(app);
    if placing_centre_line && let Some(point) = hover {
        // One pick for a double-click, not a pick and a drop.
        let clicked = response.clicked() && !response.double_clicked();
        crate::drawing_workspace::centre_line::on_sheet(app, &painter, at, &view.objects, sheet, point, band, clicked);
    }
    let placing_tag = owns_tools && crate::drawing_workspace::placing_revision_tag(app);
    if placing_tag && let Some(point) = hover {
        // One tag for a double-click, not one for each of its clicks.
        let clicked = response.clicked() && !response.double_clicked();
        crate::drawing_workspace::revision_tag::on_sheet(app, &painter, at, point, sheet, clicked);
    }
    // With the tool in hand a double-click on a placed dimension's text edits it where it is, as
    // the sketch's Dimension tool does, and the tool stays in hand; anywhere else it changes nothing.
    if response.double_clicked()
        && let Some(hit) = annotation.filter(|hit| hit.kind == ObjectKind::Dimension)
        && let Some(pointer) = response.interact_pointer_pos()
    {
        crate::drawing_workspace::edit_in_place(app, hit.object, pointer);
    }
    let placing = placing
        || placing_detail
        || placing_section
        || placing_break
        || placing_note
        || placing_table
        || placing_dimension
        || placing_balloon
        || placing_image
        || placing_centre_mark
        || placing_centre_line
        || placing_tag
        || gdt_clicks;
    let refused = view_tools::Canvas {
        interactive: owns_tools,
        at,
        painter: &painter,
        response: &response,
        drawing: &drawing,
        sheet,
        objects: &view.objects,
        cuts: &view.cuts,
        stale: &view.stale,
        balloons: &view.balloons,
        centres: &view.centres,
        free: free_area(app, canvas),
    }
    .show(app, ui, placing);
    if owns_tools {
        view_tools::box_select(app, ui, &painter, &response, at, &drawing, &view.objects, &view.balloons, canvas, box_free && !placing);
    }
    let selected_balloon = view_tools::sole_selected_balloon(app, &drawing);
    let hovered_balloon_tip = hover_screen.filter(|_| !placing).and_then(|p| view_tools::balloon_tip_at(&view.balloons, selected_balloon, p, at));
    let hit = hover.filter(|_| !placing).and_then(|p| drawing_scene::hit_sheet(&view.objects, &view.cuts, p, HOVER_BAND / at.scale)).or(annotation);
    // An automatic centre mark or line lights under the pointer inside its view, not over what sits on it.
    let hovered_mark = hover
        .filter(|_| owns_tools && !placing && hovered_balloon_tip.is_none() && hit.is_none_or(|hit| hit.kind == ObjectKind::View))
        .and_then(|p| auto_marks::at(app, p, at));
    let hovered_object = hovered_balloon_tip.map(|(id, _)| id).or_else(|| hit.map(|hit| hit.object));
    app.drawing_workspace.page.hover =
        hovered_object.filter(|object| drawing.has_object(*object)).map(|object| solidcraft_engine::Sel::Drawing { drawing: drawing.id, object });
    // The parts list under the pointer, for its menu's Renumber: only while it is what the hover is,
    // not a balloon's tip drawn over it.
    app.drawing_workspace.page.parts_list =
        hit.filter(|hit| hit.kind == ObjectKind::PartsList && hovered_object == Some(hit.object)).map(|hit| hit.object);
    app.drawing_workspace.page.drawn_at = Some((sheet, at));
    app.drawing_workspace.page.objects = view.objects.clone();
    // A choice from Select Other ends with its selection: selecting the same object again later,
    // on its own, says nothing about what covers it elsewhere.
    if app.drawing_workspace.page.chosen.as_ref().is_some_and(|(_, chosen)| !chosen.is_selected(app)) {
        app.drawing_workspace.page.chosen = None;
    }
    // A right-click, as in the model and a sketch: it finishes the tool in hand, keeping its work as
    // the card's Finish does, or else opens the menu on what is under the pointer.
    if owns_tools
        && response.secondary_clicked()
        && !crate::mouse_gesture::took_press(app)
        && let Some(point) = response.interact_pointer_pos().filter(|point| !crate::shell::covered(app, *point))
    {
        if placing {
            crate::drawing_workspace::finish_tool(app);
        } else {
            let held = crate::tool_modifiers::Held::from_modifiers(ui.input(|input| input.modifiers));
            crate::context_menu::open(app, point, held);
        }
    }
    // A double-click on an arrow of a section's cutting line flips the section (#32740); elsewhere on
    // the line it opens the section's options, as a double-click on the section does.
    let sheet_grips = grips::Sheet { drawing: &drawing, objects: &view.objects, cuts: &view.cuts, centres: &view.centres, stale: &view.stale };
    let flipped = owns_tools
        && response.double_clicked()
        && !placing
        && response.interact_pointer_pos().is_some_and(|screen| cut_line::flip_at(app, at, sheet_grips, screen));
    if owns_tools
        && response.double_clicked()
        && !placing
        && !flipped
        && let Some(hit) = hit
    {
        let opens = crate::drawing_workspace::kinds::double_click_opens(hit.kind);
        let kind = opens.then(|| crate::drawing_workspace::page_for(&drawing, hit.object)).flatten();
        // A dimension's or a note's text is edited where it is, as a sketch dimension's value is.
        let at = response.interact_pointer_pos().or_else(|| response.hover_pos());
        if let Some(kind) = kind
            && !at.is_some_and(|at| crate::drawing_workspace::edit_in_place(app, hit.object, at))
        {
            crate::drawing_workspace::edit_object(app, kind, hit.object);
        }
    }
    // A text cell of the title block likewise: what it shows is typed where it is.
    if owns_tools
        && response.double_clicked()
        && !placing
        && !hit.is_some_and(|hit| drawing.has_object(hit.object) || crate::drawing_workspace::kinds::covers_title_cells(hit.kind))
        && let (Some(point), Some(at)) = (on_paper, response.interact_pointer_pos())
    {
        crate::drawing_workspace::edit_title_cell(app, sheet, point, at);
    }
    if owns_tools {
        crate::dim_view::show_sheet_editor(app, ui.ctx());
    }
    let (states, state_words) = view_states(&painter, &at, &view.views, &view.stale, &view.objects);
    // What is hovered or selected is drawn again in the accent colour, as a sketch draws its
    // hovered and selected dimensions and curves: no box round it. Between the views' state boxes
    // and their words, so a view that can't be drawn shows its accent box over its red one, and
    // its words stay readable over a lit label.
    // Anything that drags lights up under the pointer, a table or revision tag too.
    let mut lit = view_tools::selected(app, drawing.id);
    if let Some((balloon_id, _)) = hovered_balloon_tip {
        lit.push(balloon_id);
    }
    lit.extend(hit.filter(|hit| drawing.has_object(hit.object) || view_tools::placed(hit.kind)).map(|hit| hit.object));
    // Select Other lights what its row stands for, and nothing else, to tell it from what covers it.
    let listed = crate::select_other::hovered_on_sheet(app).cloned();
    match &listed {
        Some(Under::Object(object)) => lit = vec![*object],
        Some(Under::AutoMark(_)) => lit.clear(),
        None => {}
    }
    lit.retain(|object| !live.contains(object));
    if !lit.is_empty()
        && let Some(marks) = &app.drawing_workspace.page.marks
    {
        marks.paint_lit(&painter, &at, visible, ppp as f32, &app.drawing_workspace.page.pictures, &view.objects, &lit, t.accent);
    }
    match &listed {
        Some(Under::Object(_)) => {}
        Some(Under::AutoMark(which)) => auto_marks::paint_listed(app, &painter, at, which),
        None => auto_marks::paint_lit(app, &painter, at, hovered_mark.as_ref()),
    }
    for (r, text, colour, view) in state_words {
        say(&painter, r, text, colour, view);
    }
    if let Some((pointer, words)) = refused {
        view_tools::say_beside(app, &painter, free_area(app, canvas), pointer, &words);
    }
    if owns_tools {
        view_tools::set_balloon_tip_cursor(ui, hovered_balloon_tip.is_some());
    }
    // Only asked where a view has no lines yet: a held drawing opened from its file (#41094).
    let undrawn = undrawn_views(&view);
    let held = !undrawn.is_empty() && app.session.drawing_is_held();
    say_undrawn(&painter, &at, &drawing, &undrawn, held);
    // Views a deferred drawing holds stay out of date without being worked on: their words say so.
    let waiting = view.stale.len() + view.stale_dimensions.len();
    if working {
        let count = waiting.max(1).to_string();
        let text = match crate::drawing_jobs::percent(app) {
            Some(percent) => tr!("ui.sheet_page.working_percent", count = &count, percent = &percent.to_string()),
            None => tr!("ui.sheet_page.working", count = &count),
        };
        hint(&painter, free_area(app, canvas), &text);
    }
    let area = free_area(app, canvas);
    if paint_offscreen_arrow(ui, &painter, area, sheet_rect, &t) {
        let page = &mut app.drawing_workspace.page;
        let offset = area.center() - canvas.center();
        page.cam.target.x = size.x * 0.5 - f64::from(offset.x) / at.scale;
        page.cam.target.y = size.y * 0.5 + f64::from(offset.y) / at.scale;
        page.fitted_on = None;
        ui.ctx().request_repaint();
    }
    crate::navigation_bar_view::show(app, ui, canvas);
    let encode = solidcraft_engine::doc::ids::encode;
    let paper_mm = at.visible(canvas);
    app.drawing_workspace.page.shown = Some(json!({
        "drawing": encode(drawing.id),
        "sheet": encode(sheet),
        "size_mm": [size.x, size.y],
        "zoom": at.scale / base,
        "points_per_mm": at.scale,
        "true_size_points_per_mm": base,
        "visible_mm": [paper_mm.min.x, paper_mm.min.y, paper_mm.max.x, paper_mm.max.y],
        "sheet_colour": app.preferences.drawing_sheet_colour,
        "stage": hex(stage),
        "paper": hex(paper),
        "ink": hex(colours[0]),
        "lines": colours[1..].iter().copied().map(hex).collect::<Vec<_>>(),
        "generation": view.generation,
        "views": states,
        "waiting_views": undrawn.iter().copied().map(encode).collect::<Vec<_>>(),
        "waiting_for_update": held,
        "pictures": app.drawing_workspace.page.pictures.inspect(),
        "working": working,
        "hover": hit.map(|h| json!({"object": encode(h.object), "kind": kind_name(h.kind), "on_edge": h.on_edge, "lit": lit.contains(&h.object)})),
        "error": app.drawing_workspace.page.marks.as_ref().and_then(|m| m.error.clone()),
    }));
    // The operations under way, with their X, in the focused view only: a card beside it leaves
    // them to that view. The sheet draws no frame-rate readout for the panel to stack on.
    if !app.viewport.card {
        app.frame_rate.top = None;
        crate::select_other::show(app, ui.ctx());
        crate::operations::show(app, ui, canvas);
    }
    // The shared toasts, as the model and render pages show them: what a command or an export or
    // print just said, which the sheet would otherwise leave unseen.
    crate::viewport::transient_messages(app, ui, canvas, None);
    true
}

/// Intersect the ray towards the paper's centre with the usable viewport edge. Inset the
/// arrow's centre enough to keep the whole arrow inside the viewport.
fn offscreen_arrow(area: Rect, sheet: Rect, margin: f32) -> Option<(Pos2, egui::Vec2)> {
    let inset = area.shrink(margin);
    if !inset.is_positive() || !sheet.is_finite() || !sheet.is_positive() || area.intersects(sheet) {
        return None;
    }
    let centre = inset.center();
    let toward = sheet.center() - centre;
    let distance = (inset.width() * 0.5 / toward.x.abs()).min(inset.height() * 0.5 / toward.y.abs());
    Some((centre + toward * distance, toward.normalized()))
}

fn paint_offscreen_arrow(ui: &mut egui::Ui, painter: &egui::Painter, area: Rect, sheet: Rect, t: &Tokens) -> bool {
    let diameter = t.space_24 * 2.5;
    let Some((centre, direction)) = offscreen_arrow(area, sheet, diameter * 0.5 + t.space_8) else { return false };
    let rect = Rect::from_center_size(centre, egui::Vec2::splat(diameter));
    let response = ui.interact(rect, ui.make_persistent_id("sheet:offscreen_arrow"), Sense::click());
    let label = tr!("ui.drawing_offscreen.recenter");
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let clicked = response.clicked();

    let normal = egui::vec2(-direction.y, direction.x);
    let tip = centre + direction * t.space_16;
    let head = tip - direction * t.space_12;
    let stroke = Stroke::new(t.space_2, if response.hovered() { t.accent } else { t.text });
    painter.line_segment([centre - direction * t.space_16, tip], stroke);
    painter.line_segment([head + normal * t.space_8, tip], stroke);
    painter.line_segment([tip, head - normal * t.space_8], stroke);
    crate::ui_kit::BackingTooltipExt::backing_on_hover_text(response.on_hover_cursor(egui::CursorIcon::PointingHand), label);
    crate::scenario::publish_rect("sheet:offscreen_arrow", rect);
    clicked
}

fn hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

fn kind_name(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::View => "view",
        ObjectKind::Sketch => "sketch",
        ObjectKind::Fill => "fill",
        ObjectKind::PlacedSymbol => "placed_symbol",
        ObjectKind::Dimension => "dimension",
        ObjectKind::Note => "note",
        ObjectKind::CentreMark => "centre_mark",
        ObjectKind::CentreLine => "centre_line",
        ObjectKind::ViewLabel => "view_label",
        ObjectKind::Balloon => "balloon",
        ObjectKind::RevisionTag => "revision_tag",
        ObjectKind::TitleBlock => "title_block",
        ObjectKind::PartsList => "parts_list",
        ObjectKind::RevisionTable => "revision_table",
        ObjectKind::SheetImage => "sheet_image",
        ObjectKind::SheetBorder => "sheet_border",
        ObjectKind::DrawingBorder => "drawing_border",
        ObjectKind::FeatureFrame => "feature_frame",
        ObjectKind::DatumFeature => "datum_feature",
        ObjectKind::WeldAnnotation => "weld_annotation",
        ObjectKind::Provenance => "provenance",
    }
}

fn message(ui: &egui::Ui, canvas: Rect, text: &str, colour: Color32) {
    let t = Tokens::get();
    let galley = ui.painter().layout(text.to_owned(), egui::FontId::proportional(t.font_body), colour, (canvas.width() - t.space_24 * 2.0).max(40.0));
    ui.painter().galley(canvas.center() - galley.size() / 2.0, galley, colour);
}

/// The words for each view whose state isn't simply drawn and current, drawn beside its boundary
/// with the boundary's shape: dashed when it needs an update, dotted when there's nothing to draw,
/// crossed when it can't be drawn. Returns each view's state for `ui.inspect`, and the words with
/// where and how [`say`] writes them, for the caller to write over what it draws after the boxes.
fn view_states(
    painter: &egui::Painter,
    at: &OnScreen,
    views: &[drawing_scene::ViewState],
    stale: &[u64],
    objects: &[SheetObject],
) -> (Vec<Value>, Vec<(Rect, String, Color32, u64)>) {
    let t = Tokens::get();
    let mut out = Vec::new();
    let mut said = Vec::new();
    for state in views {
        let out_of_date = stale.contains(&state.view);
        let mut words = words(&state.status, state.left_out.as_ref(), out_of_date);
        if let Status::Drawn = &state.status
            && let Some(parts) = &state.uncut_bodies
        {
            words.push(tr!("ui.sheet_page.uncut_warning", count = &parts.count.to_string(), names = &parts.names));
        }
        let colour = match &state.status {
            Status::Drawn => t.warning,
            Status::Placeholder(_) => t.text_dim,
            Status::Failed(_) => t.error,
        };
        out.push(json!({
            "view": solidcraft_engine::doc::ids::encode(state.view),
            "status": state.status.name(),
            "out_of_date": out_of_date,
            "words": words,
        }));
        let Some(object) = objects.iter().find(|o| o.kind == ObjectKind::View && o.object == state.view) else { continue };
        if words.is_empty() {
            continue;
        }
        let r = at.rect(&object.boundary_mm.unwrap_or(object.bounds_mm));
        if matches!(state.status, Status::Drawn) && state.left_out.is_none() && !out_of_date {
            // The section is current and whole. Keep the warning above its title, without D26's
            // dashed Needs update outline. A cutting-line label has a boundary of its own.
            if r.intersects(painter.clip_rect()) {
                let mut visible = r.intersect(painter.clip_rect());
                for label in objects.iter().filter(|o| o.kind == ObjectKind::ViewLabel && o.object == state.view && o.boundary_mm.is_none()) {
                    visible.min.y = visible.min.y.min(at.rect(&label.bounds_mm).top() - t.space_4);
                }
                said.push((visible, words.join(" · "), colour, state.view));
            }
            continue;
        }
        let stroke = Stroke::new(t.space_2 * 0.75, colour);
        let corners = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
        match &state.status {
            Status::Failed(_) => {
                painter.rect_stroke(r, 0.0, stroke, egui::StrokeKind::Middle);
                painter.line_segment([r.left_top(), r.right_bottom()], stroke);
                painter.line_segment([r.right_top(), r.left_bottom()], stroke);
            }
            Status::Placeholder(_) if !out_of_date => {
                painter.extend(egui::Shape::dotted_line(&corners, colour, t.space_8, t.space_2 * 0.75));
            }
            _ => {
                painter.extend(egui::Shape::dashed_line(&corners, stroke, t.space_8, t.space_4));
            }
        }
        // D26's shape for Needs update, ahead of the words.
        let mark = if out_of_date { "⟳ " } else { "" };
        said.push((r, format!("{mark}{}", words.join(" · ")), colour, state.view));
    }
    (out, said)
}

/// A view's state in words on a chip above its box `r`, for every state alike.
fn say(painter: &egui::Painter, r: Rect, text: String, colour: Color32, view: u64) {
    let t = Tokens::get();
    // A backend diagnostic can be wider than the space to the right of this view.
    let clip = painter.clip_rect().shrink(t.space_4);
    let galley = painter.layout(text, egui::FontId::proportional(t.font_label), colour, clip.width().max(1.0));
    let mut at = r.left_top() + vec2(t.space_4, -(galley.size().y + t.space_8));
    if r.intersects(clip) {
        at.x = at.x.min(clip.right() - galley.size().x).max(clip.left());
        if at.y < clip.top() && r.bottom() + t.space_8 + galley.size().y <= clip.bottom() {
            at.y = r.bottom() + t.space_8;
        }
        // Even zoomed into the view, keep the words within the visible sheet area.
        at.y = at.y.max(clip.top());
    }
    let chip = Rect::from_min_size(at, galley.size()).expand2(vec2(t.space_4, t.space_2));
    painter.rect_filled(chip, chip.height() / 2.0, t.panel);
    painter.galley(at, galley, colour);
    crate::scenario::publish_rect(&format!("sheet:view:{}:state", solidcraft_engine::doc::ids::encode(view)), chip);
}

/// The views placed on the sheet that have no lines yet. Their ids, for `ui.inspect` too.
fn undrawn_views(view: &drawing_scene::SheetView) -> Vec<u64> {
    view.stale.iter().copied().filter(|id| !view.objects.iter().any(|o| o.kind == ObjectKind::View && o.object == *id)).collect()
}

/// Each of the `undrawn` views says "Projecting…" at its place on the sheet, from the frame it is
/// placed, so a view that takes long is never silence. In a deferred drawing that is `held`, nobody
/// is working on it: it says Needs update, as a held view that has its last lines does
/// ([`view_states`]). Where it says so is the view's centre, which the drawing has without
/// measuring anything: the window never works a view's extents out for it.
fn say_undrawn(painter: &egui::Painter, at: &OnScreen, drawing: &solidcraft_engine::doc::drawing::Drawing, undrawn: &[u64], held: bool) {
    let t = Tokens::get();
    let (text, colour) = if held {
        (format!("⟳ {}", tr!("ui.sheet_page.needs_update")), t.warning)
    } else {
        (tr!("ui.sheet_page.projecting").to_owned(), t.text_dim)
    };
    for id in undrawn {
        let Ok(centre) = drawing.view_centre(*id) else { continue };
        // The words alone, on the chip the other states use: no outline round an empty place.
        let place = Rect::from_center_size(at.screen(centre), egui::Vec2::ZERO);
        say(painter, place, text.clone(), colour, *id);
    }
}

/// What is missing from a view, why it draws nothing, and whether it needs an update.
fn words(status: &Status, left_out: Option<&drawing_scene::ViewOmission>, out_of_date: bool) -> Vec<String> {
    let mut words = Vec::new();
    match status {
        Status::Drawn => match left_out {
            Some(drawing_scene::ViewOmission::Tessellation(why)) => {
                words.push(tr!("ui.sheet_page.left_out", reason = &crate::i18n::tr_diagnostic(why)))
            }
            Some(drawing_scene::ViewOmission::PerforationLimit(count)) => {
                words.push(tr!("ui.sheet_page.perforation_limit", count = &count.to_string()))
            }
            Some(drawing_scene::ViewOmission::Perforations(_)) => words.push(tr!("ui.sheet_page.perforations_invalid").to_owned()),
            None => {}
        },
        Status::Placeholder(why) => words.push(tr!("ui.sheet_page.placeholder", reason = &why.to_string())),
        Status::Failed(why) => words.push(tr!("ui.sheet_page.failed", reason = &crate::i18n::tr_diagnostic(why))),
    }
    if out_of_date {
        words.push(tr!("ui.sheet_page.needs_update").to_owned());
    }
    words
}

/// The "views still being drawn" hint, at the top of the free canvas.
fn hint(painter: &egui::Painter, area: Rect, text: &str) {
    let t = Tokens::get();
    let galley = painter.layout_no_wrap(text.to_owned(), egui::FontId::proportional(t.font_label), t.text);
    let at = pos2(area.center().x - galley.size().x / 2.0, area.top() + t.space_8 * 7.0);
    let chip = Rect::from_min_size(at, galley.size()).expand(t.space_4);
    painter.rect_filled(chip, t.space_4, t.panel);
    painter.galley(at, galley, t.text);
    crate::scenario::publish_rect("sheet:working", chip);
}

/// The zoom as the navigation bar shows it, in percent: whole above 10 %, to a tenth below.
pub(crate) fn shown_percent(zoom: f64) -> f32 {
    let percent = zoom * 100.0;
    let shown = if percent < 10.0 { (percent * 10.0).round() / 10.0 } else { percent.round() };
    shown as f32
}

/// What older versions could draw on the stage round the sheet: nothing is drawn there now, ever
/// (it didn't zoom with the sheet). The preference is still read, so a saved one still loads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SheetBackdrop {
    DatumCloud,
    Grid,
    #[default]
    None,
}

impl SheetBackdrop {
    const ALL: [(Self, &str, &str); 3] = [
        (Self::DatumCloud, "datum_cloud", "ui.drawing_backdrop.datum_cloud"),
        (Self::Grid, "grid", "ui.drawing_backdrop.grid"),
        (Self::None, "none", "ui.drawing_backdrop.none"),
    ];

    pub(crate) fn parse(id: &str) -> Option<Self> {
        Self::ALL.iter().find_map(|(pattern, value, _)| (*value == id).then_some(*pattern))
    }
}

/// Preferences' Sheet colour choice.
pub(crate) fn colour_choice(app: &mut SolveApp, ui: &mut egui::Ui) {
    let labels: Vec<&str> = SheetColour::ALL.iter().map(|c| app.tr_by_id(c.label())).collect();
    let current = SheetColour::parse(&app.preferences.drawing_sheet_colour).unwrap_or(SheetColour::White);
    let mut selected = SheetColour::ALL.iter().position(|c| *c == current).unwrap_or(3);
    let response = ui_kit::dropdown(ui, "pref_drawing_sheet_colour", &mut selected, &labels);
    crate::scenario::publish_target("prefs:drawing_sheet_colour", response.rect);
    if let Some(colour) = SheetColour::ALL.get(selected) {
        app.preferences.drawing_sheet_colour = colour.id().to_owned();
    }
}

/// Preferences' line colour rows, under Sheet colour: one per kind of line, in the colour it is drawn
/// in now (yours, else the theme's on this sheet, else on white), with a Reset back to the theme's.
pub(crate) fn line_colour_rows(app: &mut SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    let dark = solidcraft_theme::is_dark();
    let colour = SheetColour::parse(&app.preferences.drawing_sheet_colour).filter(|c| c.lines(&t, dark).is_some()).unwrap_or(SheetColour::White);
    let Some(now) = line_colours(&app.preferences, &t, colour, dark) else { return };
    let p = &mut app.preferences;
    let rows = [
        ("hidden", "ui.sheet_page.lines.hidden", &mut p.drawing_hidden_line_colour),
        ("centre", "ui.sheet_page.lines.centre", &mut p.drawing_centre_line_colour),
        ("line", "ui.sheet_page.lines.line", &mut p.drawing_dimension_line_colour),
        ("text", "ui.sheet_page.lines.text", &mut p.drawing_dimension_text_colour),
    ];
    let help = solidcraft_ui_text::tr_by_id("ui.sheet_page.lines.help");
    for ((id, label, chosen), now) in rows.into_iter().zip(now) {
        ui_kit::settings_row_help(ui, solidcraft_ui_text::tr_by_id(label), help, |ui| {
            ui.horizontal(|ui| {
                let mut rgb = [now.r(), now.g(), now.b()];
                let response = ui_kit::color_field(ui, &mut rgb);
                crate::scenario::publish_target(&format!("prefs:drawing_line_colour:{id}"), response.rect);
                if response.changed() {
                    *chosen = Some(rgb);
                }
                let reset = ui_kit::button(ui, solidcraft_ui_text::tr_by_id("ui.sheet_page.lines.reset"), ui_kit::Button::Enabled(chosen.is_some()));
                crate::scenario::publish_target(&format!("prefs:drawing_line_colour:{id}:reset"), reset.rect);
                if reset.clicked() {
                    *chosen = None;
                }
            });
        });
    }
}

/// A 100 mm bar at true size, with a tick each 10 mm, to set the calibration against a ruler.
pub(crate) fn calibration_bar(app: &SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    let per_mm = true_size_now(app, ui.ctx()) as f32;
    let length = 100.0 * per_mm;
    let height = t.space_24 + t.space_8;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width().max(length + t.space_8), height), Sense::hover());
    crate::scenario::publish_rect("prefs:calibration_bar", rect);
    let painter = ui.painter_at(rect);
    let left = rect.left() + t.space_4;
    let y = rect.top() + t.space_8;
    let stroke = Stroke::new(1.0, t.text);
    painter.line_segment([pos2(left, y), pos2(left + length, y)], stroke);
    for tick in 0..=10u8 {
        let x = left + f32::from(tick) * 10.0 * per_mm;
        let long = if tick % 5 == 0 { t.space_8 } else { t.space_4 };
        painter.line_segment([pos2(x, y), pos2(x, y + long)], stroke);
    }
    painter.text(
        pos2(left + length, y + t.space_8),
        egui::Align2::RIGHT_TOP,
        tr!(app, "ui.sheet_page.calibration_bar"),
        egui::FontId::proportional(t.font_label),
        t.text_dim,
    );
}

/// A sheet's marks, flattened and triangulated for one zoom octave.
pub(crate) struct Marks {
    generation: u64,
    tolerance: f64,
    detail: bool,
    groups: Vec<GroupMarks>,
    /// The exact source to compare with the next sheet scene. Previews don't need to retain it.
    source: Option<Arc<Scene>>,
    /// Why the sheet is drawn coarser than asked, or not at all.
    error: Option<String>,
    /// Every mark as the window paints them, tessellated and kept ([`KeptInk`]): while only the
    /// pointer moves or the sheet pans, the sheet's lines aren't stroked and tessellated again each
    /// frame. Pictures aren't kept: they are painted from their textures each frame, in their place
    /// among the runs ([`KeptInk::pictures`]). A new scene keeps the runs of the groups that didn't
    /// change ([`Marks::build`]).
    ink: std::sync::Mutex<Option<KeptInk>>,
    /// The sheet's ink kept before [`Marks::ink`]'s, at most [`LIT_INKS`] with it, as
    /// [`Marks::lit_before`] keeps highlights: a drag's dimensions left out of the sheet keep the ink
    /// with them aside, and it is shown again, not made again, once the drag ends with nothing moved.
    ink_before: std::sync::Mutex<Vec<KeptInk>>,
    /// The GPU's last picture of the whole sheet, for a zoom ([`WholePicture`]).
    whole: std::sync::Mutex<Option<WholePicture>>,
    /// The key a sheet with pictures last had no ink kept for, and when ([`Marks::hurried`]).
    ink_asked: std::sync::Mutex<Option<InkAsked>>,
    /// What a sheet drag moves, kept the same way ([`Marks::paint_dragged`]): the frames after the
    /// first move the same meshes as far as the drag has gone (#30731).
    dragged: std::sync::Mutex<Option<KeptInk>>,
    /// The groups of a sheet drag that go another way than [`Marks::dragged`]'s, kept the same way, one
    /// each: a view in the drag goes by its line-up's rule, and what sits on it with it, so a drag of
    /// a view and a note keeps both groups' meshes (#30731).
    dragged_more: std::sync::Mutex<Vec<Option<KeptInk>>>,
    /// What is hovered or selected, drawn again in the accent and kept the same way
    /// ([`Marks::paint_lit`]): stroked once for the objects lit, then shown again each frame, so a
    /// selected table isn't stroked again every frame of a drag (#30733).
    lit: std::sync::Mutex<Option<KeptInk>>,
    /// The highlights shown before [`Marks::lit`]'s, oldest first, at most [`LIT_INKS`] with it,
    /// all at its zoom, colours and pixels a point: a hover crossing an object during a drag and
    /// back shows the selection's kept ink again instead of stroking it again (#30733).
    lit_before: std::sync::Mutex<Vec<KeptInk>>,
}

/// The most highlights kept, the one shown included. While something is selected the lit objects
/// are the selection, or the selection and the one object under the pointer. So the selection
/// alone and the last three objects the pointer crossed stay kept: a drag over a table, its
/// neighbour and back crosses two or three. Each one copies the selection's shapes, so the memory
/// grows with every one kept; four bounds it at four highlights' worth.
const LIT_INKS: usize = 4;

/// What kept marks were made for: which marks (every one, or the groups of some objects and
/// labels, as [`Only`] picks them), at what scale, in which colours, at how many pixels a point,
/// with which tessellation options, whether they were tessellated at all, and where within a pixel
/// the sheet lay. Which whole pixel it lay on isn't part of it: a pan or a drag moves the kept
/// meshes by whole pixels.
#[derive(Clone, PartialEq)]
struct InkKey {
    only: Option<(Vec<u64>, Vec<u64>)>,
    /// The objects whose marks are left out ([`Marks::paint_with`]).
    except: Vec<u64>,
    scale: u64,
    colours: [Color32; 5],
    ppp: u32,
    options: egui::epaint::TessellationOptions,
    tessellated: bool,
    /// Where the sheet's origin lay within its physical pixel, each way, in [`PHASE_STEPS`]ths of
    /// a pixel. Kept meshes move only by whole pixels, so ink made at another phase would be shown
    /// up to half a pixel from its place (#30733). Always 0 for a drag's picture
    /// ([`KeptAs::Picture`]): a drag moves by part of a pixel at almost every step, and a picture
    /// made again at each would cost a raster a step. Its preview stays within half a pixel of
    /// the drag until the release draws the sheet anew.
    phase: [i32; 2],
    /// Bits of the ideal pen's points per millimetre, or 0 while strokes follow the zoom.
    pen: u64,
}

/// The steps a physical pixel is cut into for [`InkKey::phase`]: a sheet moved less than one of them
/// keeps its meshes, which then lie less than a thousandth of a pixel from where it is.
const PHASE_STEPS: f32 = 1024.0;

impl InkKey {
    /// The key of the marks `only` picks less those of `except`, painted by `painter` at `at`'s scale
    /// in `colours`, kept as `kept_as` says.
    fn new(painter: &egui::Painter, at: &OnScreen, colours: [Color32; 5], ppp: f32, only: Option<Only<'_>>, except: &[u64], kept_as: KeptAs) -> Self {
        InkKey {
            only: only.map(|only| (only.owners.to_vec(), only.labels.to_vec())),
            except: except.to_vec(),
            scale: at.scale.to_bits(),
            colours,
            ppp: ppp.to_bits(),
            options: painter.ctx().tessellation_options(|options| *options),
            tessellated: kept_as != KeptAs::Shapes,
            phase: if kept_as == KeptAs::Picture { [0, 0] } else { phase_of(at.screen(Vec2::ZERO), ppp) },
            pen: ideal_pen().map(|per_mm| per_mm.to_bits()).unwrap_or(0),
        }
    }

    /// Whether `other` is this ink at another place within a pixel ([`InkKey::phase`]) only.
    fn moved_from(&self, other: &InkKey) -> bool {
        let InkKey { only, except, scale, colours, ppp, options, tessellated, phase, pen } = self;
        *phase != other.phase
            && (only, except, scale, colours, ppp, options, tessellated, pen)
                == (&other.only, &other.except, &other.scale, &other.colours, &other.ppp, &other.options, &other.tessellated, &other.pen)
    }

    /// Whether `other` is this ink at another scale: the same marks in the same colours and line widths,
    /// wherever the sheet lies ([`InkKey::phase`]).
    fn zoomed_from(&self, other: &InkKey) -> bool {
        let InkKey { only, except, scale: _, colours, ppp, options, tessellated, phase: _, pen } = self;
        (only, except, colours, ppp, options, tessellated, pen)
            == (&other.only, &other.except, &other.colours, &other.ppp, &other.options, &other.tessellated, &other.pen)
    }

    /// Whether `other` is ink of the same size and colours, whichever marks it holds. Every field
    /// is named, so a new one has to be placed here or with [`InkKey::only`].
    fn looks_like(&self, other: &InkKey) -> bool {
        let InkKey { only: _, except: _, scale, colours, ppp, options, tessellated, phase, pen } = self;
        (*scale, *colours, *ppp, *options, *tessellated, *phase, *pen)
            == (other.scale, other.colours, other.ppp, other.options, other.tessellated, other.phase, other.pen)
    }
}

/// Where `origin`, in points, lies within its physical pixel at `ppp` pixels a point, each way: from
/// minus to plus half a pixel, in [`PHASE_STEPS`]ths of one.
fn phase_of(origin: Pos2, ppp: f32) -> [i32; 2] {
    let phase = |v: f32| {
        let pixels = v * ppp;
        ((pixels - pixels.round()) * PHASE_STEPS).round() as i32
    };
    [phase(origin.x), phase(origin.y)]
}

/// Puts the ink kept for `key` into `current`, when it is `current` or among `before`, or else
/// leaves `current` empty to be made. A `current` for other marks goes to the end of `before`,
/// without its picture: only the ink shown holds one, so a drag's sheet, drawn again without what it
/// moves, never needs the memory of two.
/// Inks of another size or colour go: a zoom seldom comes back to the same scale exactly. Then
/// the oldest go until `before` holds [`LIT_INKS`] - 1.
fn reuse_kept(current: &mut Option<KeptInk>, before: &mut Vec<KeptInk>, key: &InkKey) {
    if current.as_ref().is_some_and(|ink| ink.key == *key) {
        return;
    }
    before.retain(|ink| ink.key.looks_like(key));
    before.extend(current.take().filter(|ink| ink.key.looks_like(key)).map(|ink| KeptInk { picture: None, ..ink }));
    *current = before.iter().position(|ink| ink.key == *key).map(|i| before.remove(i));
    let over = before.len().saturating_sub(LIT_INKS - 1);
    before.drain(..over);
}

/// How [`Marks::paint_kept`] keeps and paints its runs.
#[derive(Clone, Copy, PartialEq)]
enum KeptAs {
    /// Tessellated once within the painter's clip, as the still sheet is.
    Meshes,
    /// Tessellated, then painted as one picture when it fits ([`Marks::paint_picture`]), as a drag is.
    Picture,
    /// The shapes as stroked, left for egui to tessellate, as the highlight is: what it paints is
    /// what stroking its marks each frame painted, shape for shape.
    Shapes,
}

/// Marks tessellated for an [`InkKey`] and kept between frames (#30733). The marks are in runs that
/// lie together on the paper, each tessellated the first time it shows. A frame moves the kept
/// meshes as far as the sheet has moved since `made_at` and sends only the runs on screen, so a long
/// table mostly off the canvas isn't sent every frame.
struct KeptInk {
    key: InkKey,
    made_at: OnScreen,
    /// No run reaches across one of `pictures`: its marks all lie under it or all over it.
    runs: Vec<InkRun>,
    /// The pictures among the marks, by group and mark index, in the sheet's order ([`Marks::pictures_in`]).
    /// Each is painted between the runs before it and the runs after it (#38674).
    pictures: Vec<(usize, usize)>,
    /// The meshes of the runs made so far, as [`MadeRun::lines`] and [`MadeRun::fills`] index them:
    /// for a key not [`InkKey::tessellated`], the shapes as stroked, fills already meshes.
    meshes: Vec<egui::Shape>,
    /// The marks drawn as one picture ([`Marks::paint_picture`]): a drag's, or the still sheet's
    /// where the window's GPU draws it.
    picture: Option<InkPicture>,
    /// Where the sheet's origin lay on the last frame, and when it last moved, by the window's clock.
    moved: (Pos2, f64),
    /// Whether the GPU took no picture of it on the last frame, so its meshes were painted: a pan
    /// then makes them again at each place within a pixel, as it never waits for a rest.
    refused: bool,
    /// The scale (its bits) the sheet was last shown at, and when that last changed, by the window's clock.
    zoomed: (u64, f64),
    /// The size of the canvas it was last shown on at its own scale: a sheet fitted to a canvas changes scale
    /// with the canvas's size, and that isn't a zoom.
    canvas: egui::Vec2,
}

/// How long the scale stays as it is before a sheet shown as a stretched picture is drawn sharp again, in
/// seconds (#37713). A sheet with pictures, which has no picture of its ink to stretch, strokes its marks
/// that long before it keeps them again ([`Marks::hurried`]).
const ZOOM_REST: f64 = 0.08;

/// The key a sheet with pictures last had no ink kept for, and when it was first asked for
/// ([`Marks::hurried`]).
struct InkAsked {
    key: InkKey,
    since: f64,
    /// Whether it came less than [`ZOOM_REST`] after the key before it, the same ink at another scale or
    /// place within a pixel.
    hurried: bool,
}

/// The scales a picture is stretched to, as parts of its own: past them it would show as blocks, or lose thin
/// lines, and the sheet's ink is drawn again.
const STRETCH: std::ops::RangeInclusive<f64> = 0.4..=4.0;
/// [`STRETCH`] for the picture of the whole sheet, coarser round a sharp one than nothing there at all.
const STRETCH_WHOLE: std::ops::RangeInclusive<f64> = 0.4..=16.0;

/// The most pixels of a picture of the whole sheet kept beside a sharper one of a part of it: 16 MiB.
const WHOLE_PIXELS: usize = 1 << 22;

/// The GPU's picture of all of the sheet's ink, kept when the sheet zooms in past it: a zoom out shows it
/// where the sharper picture of a part doesn't reach (#37713). It was drawn to be shown, so it costs nothing
/// to make; without one, as after an edit made zoomed in, the sheet's ink is drawn again there.
struct WholePicture {
    key: InkKey,
    made_at: OnScreen,
    picture: InkPicture,
}

/// How long a sheet drawn as the GPU's picture rests before its picture is drawn again at the
/// sheet's place within a pixel ([`InkKey::phase`]), in seconds. While it pans, the picture made at
/// another phase moves by whole pixels, up to half a pixel off, rather than being drawn again at each
/// step (#32725).
const PHASE_REST: f64 = 0.25;

/// Kept marks drawn into a texture: its top-left pixel and its size, in physical pixels on the
/// screen as at [`KeptInk::made_at`].
struct InkPicture {
    origin: [i32; 2],
    size: [usize; 2],
    texture: PictureTexture,
}

/// Where an [`InkPicture`] was drawn: on the CPU ([`picture_of`]) and uploaded, or on the window's GPU
/// (#32723).
enum PictureTexture {
    Cpu(egui::TextureHandle),
    Gpu(crate::gpu::mesh_picture::MeshPicture),
}

impl PictureTexture {
    fn id(&self) -> egui::TextureId {
        match self {
            PictureTexture::Cpu(texture) => texture.id(),
            PictureTexture::Gpu(picture) => picture.id,
        }
    }

    /// Whether it is what `gpu` (a GPU maker, or none) shows: drawn on the CPU when there is none, and
    /// else by this maker, the draw last asked for done. A picture from a lost device's maker, or one
    /// whose frame was dropped before the window prepared it, is drawn again.
    fn shown_by(&self, gpu: Option<&crate::gpu::mesh_picture::MeshPictures>) -> bool {
        match (self, gpu) {
            (PictureTexture::Cpu(_), None) => true,
            (PictureTexture::Gpu(picture), Some(maker)) => maker.owns(picture) && picture.landed(),
            _ => false,
        }
    }
}

/// The most pixels a drag's picture holds (64 MiB): a larger one paints the meshes instead.
const PICTURE_PIXELS: usize = 1 << 24;

/// Marks next to each other in the sheet's order and on the paper, by group and mark index, and
/// where they lie on screen at [`KeptInk::made_at`].
struct InkRun {
    marks: Vec<(usize, usize)>,
    area: Rect,
    made: Option<MadeRun>,
}

/// A run as tessellated: which kept meshes hold its lines and which its fills, and the clip it was
/// tessellated within, placed as at [`KeptInk::made_at`]. The tessellator leaves out what lies wholly
/// outside the clip, so the meshes serve a later frame with the same clip, or any frame if the run
/// lay wholly inside it.
#[derive(Clone)]
struct MadeRun {
    /// The run's first mark, by group and mark index: whether it lies under or over a picture.
    first: (usize, usize),
    lines: std::ops::Range<usize>,
    fills: std::ops::Range<usize>,
    clip: Rect,
}

/// The most marks one [`InkRun`] holds.
const RUN_MARKS: usize = 512;
/// How far one [`InkRun`] may reach across the screen each way, in points.
const RUN_POINTS: f32 = 256.0;
/// All the paper: once a run shows, its marks are tessellated whole.
const ALL_PAPER: Aabb2 = Aabb2 { min: Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY), max: Vec2::new(f64::INFINITY, f64::INFINITY) };

/// Which of the sheet's groups [`Marks::paint_some`] paints: every group of `owners`, and of the
/// views in `labels` only their labels.
#[derive(Clone, Copy)]
struct Only<'a> {
    owners: &'a [u64],
    labels: &'a [u64],
}

/// Highlight IDs arrive in order. Dragged groups can arrive in sheet order instead.
/// Decide once per pass, without sorting or copying either list.
fn owner_lookup(ids: &[u64]) -> impl Fn(u64) -> bool + '_ {
    let ordered = ids.len() > 1 && ids.is_sorted();
    move |id| if ordered { ids.binary_search(&id).is_ok() } else { ids.contains(&id) }
}

impl<'a> Only<'a> {
    fn group_filter(self) -> impl Fn(&GroupMarks) -> bool + 'a {
        let owners = owner_lookup(self.owners);
        let labels = owner_lookup(self.labels);
        move |group| owners(group.owner) || (group.kind == ObjectKind::ViewLabel && labels(group.owner))
    }
}

struct GroupMarks {
    owner: u64,
    /// What the group draws: a view without marks of its own shows its box when lit or moving.
    kind: ObjectKind,
    /// A detail view's callout belongs to its parent and stays put when the detail moves.
    callout: bool,
    marks: Vec<Mark>,
    /// What each mark draws, by index, for its colour (#18989).
    roles: Vec<LineRole>,
    /// Reused marks still take the same share of the sheet's point budget.
    points: usize,
}

impl GroupMarks {
    /// Each mark with its colour of `colours` (ink, hidden, centre, line, text), by its role (#18989).
    fn inked(&self, colours: [Color32; 5]) -> impl Iterator<Item = (&Mark, Color32)> {
        self.marks.iter().enumerate().map(move |(index, mark)| (mark, self.ink_of(index, colours)))
    }

    /// The colour of mark `index` of `colours`, by its role.
    fn ink_of(&self, index: usize, colours: [Color32; 5]) -> Color32 {
        let [base, hidden, centre, line, text] = colours;
        self.roles.get(index).map_or(base, |role| role.colour(base, [hidden, centre, line, text]))
    }
}

/// One mark of a sheet, in paper millimetres.
#[derive(Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub(crate) enum Mark {
    Line {
        points: Vec<Vec2>,
        closed: bool,
        width_mm: f64,
        bounds: Aabb2,
    },
    /// A patterned stroke keeps its octave-flattened source for the pixel-width cap floor.
    Dashed {
        stroke: DashedStroke,
        width_mm: f64,
        bounds: Aabb2,
    },
    /// Triangles, and the outlines they fill, stroked a hair wide so their edges are smooth.
    Fill {
        triangles: Vec<[Vec2; 3]>,
        outlines: Vec<Vec<Vec2>>,
        bounds: Aabb2,
    },
    /// Pixels from [`PictureTextures`] or their frame. View shading follows its lines across the
    /// paper edge. Detail windows still cut it, and sheet images and logos stay within the paper.
    Picture {
        source: u64,
        rect: Aabb2,
        opacity: f64,
        clip: Option<Clip>,
        within: Option<Aabb2>,
    },
}

/// Each run keeps its cheap culling box, just as an ordinary line mark does.
#[derive(Debug)]
#[cfg_attr(test, derive(PartialEq))]
struct DashRun {
    points: Vec<Vec2>,
    bounds: Aabb2,
}

impl DashRun {
    fn new(points: Vec<Vec2>) -> Self {
        Self { bounds: bounds_of(&points), points }
    }
}

#[derive(Debug)]
#[cfg_attr(test, derive(PartialEq))]
struct ScaledDashes {
    width_mm: f64,
    runs: Vec<DashRun>,
}

/// Geometry stays cached per octave; only below-pixel dashes need an exact-width
/// cache. Normal, highlighted, moving and preview paint all reuse these runs.
#[derive(Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub(crate) struct DashedStroke {
    points: Vec<Vec2>,
    closed: bool,
    pattern: Dashes,
    ordinary: Vec<DashRun>,
    scaled: RefCell<Option<ScaledDashes>>,
}

impl DashedStroke {
    fn with_runs(&self, paper_width: f64, painted_width: f64, budget: &mut usize, mut draw: impl FnMut(&DashRun)) -> Result<(), Fault> {
        if painted_width <= paper_width {
            for run in &self.ordinary {
                draw(run);
            }
            return Ok(());
        }
        let mut cache = self.scaled.try_borrow_mut().map_err(|_| Fault::Invalid("the sheet's dash cache is already in use".into()))?;
        if cache.as_ref().is_none_or(|cached| cached.width_mm != painted_width) {
            // Wider caps only shrink the original centreline intervals. Limit each
            // cache to its prevalidated ordinary point count, so all cached runs
            // together stay within the original aggregate MAX_POINTS budget.
            let ordinary_count: usize = self.ordinary.iter().map(|run| run.points.len()).sum();
            let allowed = (*budget).min(ordinary_count);
            let mut left = allowed;
            let runs = dashed(&self.points, self.closed, &self.pattern.under_round_caps(painted_width), &mut left)?;
            *budget = budget.checked_sub(allowed - left).ok_or(Fault::TooMany)?;
            *cache = Some(ScaledDashes { width_mm: painted_width, runs: runs.into_iter().map(DashRun::new).collect() });
        } else if let Some(cached) = cache.as_ref() {
            let count: usize = cached.runs.iter().map(|run| run.points.len()).sum();
            *budget = budget.checked_sub(count).ok_or(Fault::TooMany)?;
        }
        if let Some(cached) = cache.as_ref() {
            for run in &cached.runs {
                draw(run);
            }
        }
        Ok(())
    }
}

impl Marks {
    /// `scene`'s marks within `tolerance` millimetres, or coarser when that would be more than
    /// [`MAX_POINTS`]; a scene that can't be checked draws nothing and says why.
    pub(crate) fn of(scene: &Scene, generation: u64, tolerance: f64) -> Marks {
        Self::build(scene, generation, tolerance, true, None)
    }

    fn for_sheet(scene: &Arc<Scene>, generation: u64, tolerance: f64, detail: bool, previous: Option<Self>) -> Self {
        let mut marks = Self::build(scene, generation, tolerance, detail, previous);
        marks.source = Some(Arc::clone(scene));
        marks
    }

    fn build(scene: &Scene, generation: u64, tolerance: f64, detail: bool, previous: Option<Self>) -> Self {
        // The same drawing with its curves cut finer or coarser, as a zoom asks: its last pictures still show
        // it, stretched, until it rests. The ink they come with is never this one's, as the scale it was made
        // at asks for the other fineness.
        let pictures = match &previous {
            Some(marks) if marks.generation == generation && marks.tolerance != tolerance && marks.detail == detail && marks.error.is_none() => {
                let take = |ink: Option<KeptInk>| ink.filter(|ink| ink.picture.is_some());
                (marks.ink.lock().ok().and_then(|mut ink| take(ink.take())), marks.whole.lock().ok().and_then(|mut whole| whole.take()))
            }
            Some(marks) if marks.generation == generation && marks.detail == detail => {
                (None, marks.whole.lock().ok().and_then(|mut whole| whole.take()))
            }
            _ => (None, None),
        };
        // A zoom that goes on across a change of fineness is still the same zoom.
        let asked = previous.as_ref().and_then(|marks| marks.ink_asked.lock().ok().and_then(|mut asked| asked.take()));
        let previous = previous.filter(|marks| marks.tolerance == tolerance && marks.detail == detail && marks.error.is_none());
        // Which groups draw what they drew before, and the sheet's ink kept for them then.
        let same = previous.as_ref().map(|marks| unchanged(marks, scene)).unwrap_or_default();
        let (mut reuse, ink) = match previous {
            Some(marks) => (Some(marks.groups), marks.ink.into_inner().ok().flatten()),
            None => (None, None),
        };
        let mut marks = Self {
            generation,
            tolerance,
            detail,
            groups: Vec::new(),
            source: None,
            error: None,
            ink: std::sync::Mutex::new(pictures.0),
            whole: std::sync::Mutex::new(pictures.1),
            ink_asked: std::sync::Mutex::new(asked),
            ink_before: Default::default(),
            dragged: Default::default(),
            dragged_more: Default::default(),
            lit: Default::default(),
            lit_before: Default::default(),
        };
        let mut tol = tolerance;
        for _ in 0..8 {
            match mark_groups(scene, tol, detail, reuse.take().map(|groups| (groups, &same[..]))) {
                Ok(groups) => {
                    marks.groups = groups;
                    marks.error = (tol != tolerance).then(|| tr!("ui.sheet_page.coarse").to_owned());
                    // The runs of unchanged groups keep their meshes: an edit makes again only the runs it
                    // changed, not the whole sheet.
                    if tol == tolerance && same.contains(&true) {
                        let drew_the_same = |g: usize| same.get(g) == Some(&true);
                        marks.ink = std::sync::Mutex::new(ink.as_ref().and_then(|ink| marks.ink_over(ink, &ink.key, drew_the_same)));
                    }
                    return marks;
                }
                Err(Fault::TooMany) => tol *= 8.0,
                Err(Fault::Invalid(why)) => {
                    marks.error = Some(why);
                    return marks;
                }
            }
        }
        marks.error = Some(tr!("ui.sheet_page.coarse").to_owned());
        marks
    }

    /// Whether `object`'s `kind` group drew any marks of its own.
    fn draws(&self, object: u64, kind: ObjectKind) -> bool {
        self.groups.iter().any(|group| group.owner == object && group.kind == kind && !group.marks.is_empty())
    }

    #[cfg(test)]
    pub(crate) fn iter(&self) -> impl DoubleEndedIterator<Item = &Mark> {
        self.groups.iter().flat_map(|group| &group.marks)
    }

    /// Every mark, each in its role's colour of `colours` (ink, hidden, centre, line, text):
    /// tessellated once for where the sheet is on screen, then the same meshes each frame until it
    /// moves, zooms or changes ([`Marks::ink`]).
    fn paint(&self, painter: &egui::Painter, at: &OnScreen, visible: Aabb2, colours: [Color32; 5], ppp: f32, pictures: &PictureTextures) {
        self.paint_with(painter, at, visible, colours, ppp, pictures, &[], None);
    }

    /// [`Marks::paint`] without the marks of the objects in `except` (the dimensions a sheet drag lays
    /// out where they go, [`view_tools::live_dimensions`]), the kept meshes drawn once into a picture by
    /// `gpu`, the window's GPU, when it is given and takes them: each frame then sends the picture's four
    /// corners (#32723).
    #[allow(clippy::too_many_arguments)]
    fn paint_with(
        &self,
        painter: &egui::Painter,
        at: &OnScreen,
        visible: Aabb2,
        colours: [Color32; 5],
        ppp: f32,
        pictures: &PictureTextures,
        except: &[u64],
        gpu: Option<&crate::gpu::mesh_picture::MeshPictures>,
    ) {
        let Ok(mut kept) = self.ink.lock() else {
            // Every other object's marks, `except` tested on each group: a drag's few live dimensions cost
            // a comparison or two a group, not a scan of every other owner. No objects, so no view gets a
            // box it has without them.
            self.paint_some_except(painter, at, visible, colours, ppp, pictures, &[], None, false, except);
            return;
        };
        // The ink kept for these marks, or else made from ink kept with others left out: a drag's
        // dimensions leave the sheet's ink without making it all again, and the ink with them comes back.
        // Ink that has only moved within a pixel is left to `paint_kept`: a GPU picture of it stays
        // while the sheet pans.
        let key = InkKey::new(painter, at, colours, ppp, None, except, KeptAs::Meshes);
        if gpu.is_some_and(|gpu| self.paint_stretched(&mut kept, painter, at, &key, ppp, gpu)) {
            return;
        }
        self.keep_whole(&mut kept, &key, ppp);
        let only_moved = kept.as_ref().is_some_and(|ink| ink.key.moved_from(&key));
        if !only_moved && let Ok(mut before) = self.ink_before.lock() {
            reuse_kept(&mut kept, &mut before, &key);
            if kept.is_none() {
                *kept = before.iter().rev().find_map(|ink| self.ink_over(ink, &key, |_| true));
            }
        }
        if self.hurried(kept.as_ref(), &key, painter) {
            drop(kept);
            self.paint_some_except(painter, at, visible, colours, ppp, pictures, &[], None, false, except);
            return;
        }
        self.paint_kept(&mut kept, painter, at, visible, colours, ppp, pictures, None, except, false, KeptAs::Meshes, gpu);
    }

    /// Whether a sheet with pictures strokes its marks this frame, as [`Marks::paint_some`] does, rather
    /// than make ink to keep for `key` (#38674). Ink made to be kept is tessellated here, its line ends as
    /// polygons ([`tessellated`]), and its meshes are then copied by the window's own tessellator: more work
    /// than stroking the marks once. A zoom, or a pan by parts of a pixel, asks for another key each frame,
    /// so each of its frames would pay that for ink the next frame throws away. The first key after a rest
    /// makes its ink at once; a key that follows another within [`ZOOM_REST`], for the same ink at another
    /// scale or place within a pixel, waits until it has stayed that long. A sheet without pictures shows
    /// its picture stretched or moved meanwhile ([`Marks::paint_stretched`]).
    fn hurried(&self, kept: Option<&KeptInk>, key: &InkKey, painter: &egui::Painter) -> bool {
        if kept.is_some_and(|ink| ink.key == *key) {
            return false;
        }
        let Ok(mut asked) = self.ink_asked.lock() else { return false };
        if !self.pictured(None) {
            *asked = None;
            return false;
        }
        let now = painter.ctx().input(|i| i.time);
        let (since, hurried) = match asked.as_ref() {
            Some(last) if last.key == *key => (last.since, last.hurried),
            Some(last) => (now, last.key.zoomed_from(key) && now - last.since < ZOOM_REST),
            None => (now, false),
        };
        // A clock set back starts the wait anew: it is never longer than the rest.
        let since = since.min(now);
        *asked = Some(InkAsked { key: key.clone(), since, hurried });
        let wait = ZOOM_REST - (now - since);
        let waits = hurried && wait > 0.0;
        if waits {
            painter.ctx().request_repaint_after(Duration::from_secs_f64(wait));
        }
        waits
    }

    /// While the sheet zooms, paints the GPU's last picture of its ink stretched to the scale `at` has now,
    /// so a step of the wheel sends a few corners rather than making every line again (#37713). The first
    /// frame [`ZOOM_REST`] after the last change of scale draws the ink sharp, as [`Marks::paint_kept`] does.
    /// Where the picture doesn't reach, the picture of the whole sheet shows ([`WholePicture`]). False,
    /// painting nothing, when the sheet isn't zooming, a canvas of another size is what changed its scale, or its
    /// pictures don't hold all the ink on screen, or when a view's picture lies among the marks, which no
    /// picture of the ink holds ([`KeptInk::pictures`]).
    fn paint_stretched(
        &self,
        kept: &mut Option<KeptInk>,
        painter: &egui::Painter,
        at: &OnScreen,
        key: &InkKey,
        ppp: f32,
        gpu: &crate::gpu::mesh_picture::MeshPictures,
    ) -> bool {
        let Some(ink) = kept.as_mut().filter(|ink| ink.pictures.is_empty()) else { return false };
        let now = painter.ctx().input(|i| i.time);
        if ink.zoomed.0 != key.scale {
            ink.zoomed = (key.scale, now);
        }
        let canvas = painter.clip_rect().size();
        if ink.key.scale == key.scale {
            ink.canvas = canvas;
            return false;
        }
        if ink.canvas != canvas || !ink.key.zoomed_from(key) || now - ink.zoomed.1 >= ZOOM_REST {
            return false;
        }
        let Some(bounds) = ink.runs.iter().map(|run| run.area).reduce(|a, b| a.union(b)) else { return false };
        let moved = |from: &OnScreen, area: Rect| Rect::from_two_pos(at.screen(from.paper(area.min)), at.screen(from.paper(area.max)));
        let need = moved(&ink.made_at, bounds).intersect(painter.clip_rect());
        // Where a picture made at `from` lies now, while it is this maker's, drawn, and not stretched too far.
        let shown = |picture: &InkPicture, from: &OnScreen, stretch: &std::ops::RangeInclusive<f64>| {
            let usable = picture.texture.shown_by(Some(gpu)) && stretch.contains(&(at.scale / from.scale));
            usable.then(|| moved(from, picture_area(picture.origin, picture.size, ppp)))
        };
        let near = ink.picture.as_ref().and_then(|picture| Some((picture.texture.id(), shown(picture, &ink.made_at, &STRETCH)?)));
        // A hair of a pixel's rounding between the two placings of one edge is no gap.
        let covers = |area: Rect| area.expand(0.5 / ppp).contains_rect(need);
        let whole = self.whole.lock().ok();
        let whole = whole.as_deref().and_then(Option::as_ref).filter(|whole| whole.key.zoomed_from(key) && key.except.is_empty());
        let far = whole.and_then(|whole| Some((whole.picture.texture.id(), shown(&whole.picture, &whole.made_at, &STRETCH_WHOLE)?)));
        let (sharp, soft) = match (near, far) {
            (Some(near), _) if covers(near.1) => (Some(near), None),
            (near, Some(far)) if covers(far.1) => (near, Some(far)),
            _ => return false,
        };
        let paint = |(texture, area): (egui::TextureId, Rect), part: Rect| {
            let part = part.intersect(area);
            if part.is_positive() {
                let picture = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                let mut mesh = egui::Mesh::with_texture(texture);
                mesh.add_rect_with_uv(part, egui::emath::RectTransform::from_to(area, picture).transform_rect(part), WHITE);
                painter.add(egui::Shape::mesh(mesh));
            }
        };
        if let Some(sharp) = sharp {
            paint(sharp, sharp.1);
        }
        if let Some(soft) = soft {
            // Round the sharper picture, never under it: a line blended twice would show darker.
            let hole = sharp.map_or(Rect::NOTHING, |(_, area)| area.intersect(soft.1));
            if hole.is_positive() {
                let Rect { min, max } = soft.1;
                paint(soft, Rect::from_min_max(min, Pos2::new(max.x, hole.min.y)));
                paint(soft, Rect::from_min_max(Pos2::new(min.x, hole.max.y), max));
                paint(soft, Rect::from_min_max(Pos2::new(min.x, hole.min.y), Pos2::new(hole.min.x, hole.max.y)));
                paint(soft, Rect::from_min_max(Pos2::new(hole.max.x, hole.min.y), Pos2::new(max.x, hole.max.y)));
            } else {
                paint(soft, soft.1);
            }
        }
        painter.ctx().request_repaint_after(Duration::from_secs_f64(ZOOM_REST));
        true
    }

    /// Before `kept` is drawn at another scale (`key`), keeps its GPU picture as the sheet's whole one when it
    /// holds all of the sheet's ink ([`WholePicture`]).
    fn keep_whole(&self, kept: &mut Option<KeptInk>, key: &InkKey, ppp: f32) {
        let Some(ink) = kept.as_mut().filter(|ink| ink.key.scale != key.scale && ink.key.except.is_empty()) else { return };
        let bounds = ink.runs.iter().map(|run| run.area).reduce(|a, b| a.union(b));
        let whole = |picture: &InkPicture| {
            matches!(&picture.texture, PictureTexture::Gpu(gpu) if gpu.landed())
                && picture.size[0].saturating_mul(picture.size[1]) <= WHOLE_PIXELS
                && bounds.is_some_and(|bounds| picture_area(picture.origin, picture.size, ppp).contains_rect(bounds))
        };
        if ink.picture.as_ref().is_some_and(whole)
            && let Some(picture) = ink.picture.take()
            && let Ok(mut slot) = self.whole.lock()
        {
            *slot = Some(WholePicture { key: ink.key.clone(), made_at: ink.made_at, picture });
        }
    }

    /// `ink` made over for `key` and these marks. `same` says whether group `g` draws the marks it
    /// drew when `ink` was made: every group, for ink these marks kept; the groups [`unchanged`] since,
    /// for ink the sheet's marks before a scene change kept.
    /// - A run whose marks are all the same and all picked keeps its meshes.
    /// - A run that lost some is made again without them when it shows; a run that lost all goes.
    /// - A mark no run holds now (of a group drawn anew, or no longer left out) joins a run as
    ///   [`Marks::ink_runs`] says.
    /// - A run with a picture between its marks now, as when a view turns shaded, is cut there.
    ///
    /// So a dimension a drag picks up, or a release that moves it, makes one or two runs again, not
    /// the whole sheet. The meshes come over, never the picture: it shows the marks `ink` was for, so
    /// one is drawn anew. None when `ink` is for other marks, another size or other colours.
    fn ink_over(&self, ink: &KeptInk, key: &InkKey, same: impl Fn(usize) -> bool) -> Option<KeptInk> {
        if ink.key.only != key.only || !ink.key.looks_like(key) {
            return None;
        }
        let ppp = f32::from_bits(key.ppp);
        let only = key.only.as_ref().map(|(owners, labels)| Only { owners: owners.as_slice(), labels: labels.as_slice() });
        let picked: Vec<usize> = self.ink_groups(only, &key.except, false).map(|(g, _)| g).collect();
        let held = |&(g, _): &(usize, usize)| same(g) && picked.binary_search(&g).is_ok();
        let mark_at = |&(g, index): &(usize, usize)| self.groups.get(g).and_then(|group| group.marks.get(index));
        let pictures = self.pictures_in(only, &key.except, false);
        // How many pictures lie under a mark: the same for all the marks of one run.
        let under = |mark: &(usize, usize)| pictures.partition_point(|picture| picture < mark);
        let mut kept = Vec::with_capacity(ink.runs.len());
        for run in &ink.runs {
            let marks: Vec<(usize, usize)> = run.marks.iter().copied().filter(held).collect();
            for piece in marks.chunk_by(|a, b| under(a) == under(b)) {
                if piece.len() == run.marks.len() {
                    kept.push(InkRun { marks: run.marks.clone(), area: run.area, made: run.made.clone() });
                } else if let Some(area) = piece.iter().filter_map(mark_at).filter_map(|mark| ink_area(mark, &ink.made_at, ppp)).reduce(Rect::union) {
                    kept.push(InkRun { marks: piece.to_vec(), area, made: None });
                }
            }
        }
        let runs = self.ink_runs(kept, &ink.made_at, ppp, only, &key.except, false);
        Some(KeptInk {
            key: key.clone(),
            made_at: ink.made_at,
            runs,
            pictures,
            meshes: ink.meshes.clone(),
            picture: None,
            moved: ink.moved,
            refused: false,
            zoomed: ink.zoomed,
            canvas: ink.canvas,
        })
    }

    /// The pictures among the marks kept ink holds ([`Marks::ink_groups`]), by group and mark index,
    /// in the sheet's order.
    fn pictures_in(&self, only: Option<Only<'_>>, except: &[u64], skip_callouts: bool) -> Vec<(usize, usize)> {
        let pictures = |(g, group): (usize, &GroupMarks)| -> Vec<(usize, usize)> {
            let marks = group.marks.iter().enumerate();
            marks.filter(|(_, mark)| matches!(mark, Mark::Picture { .. })).map(|(index, _)| (g, index)).collect()
        };
        self.ink_groups(only, except, skip_callouts).flat_map(pictures).collect()
    }

    /// Whether any group `only` picks (any group without it) holds a picture.
    fn pictured(&self, only: Option<Only<'_>>) -> bool {
        self.picked(only, false).flat_map(|(_, group)| &group.marks).any(|mark| matches!(mark, Mark::Picture { .. }))
    }

    /// Paints the marks `only` picks (every mark without it), less those of `except`, from `kept`,
    /// made anew when it was kept for other marks, another scale, colours, pixels a point or
    /// tessellation options: the runs that meet `visible`, each made the first time it shows, moved
    /// as far as the sheet has moved since.
    /// Every run's lines go before every run's fills, the order [`Marks::paint_some`] paints them in;
    /// with pictures among the marks, so do those of the runs between one picture and the next, and each
    /// picture is painted from `pictures` in its place between them (#38674).
    /// `kept_as` says whether the runs are kept tessellated, and painted as one picture ([`KeptAs`]);
    /// tessellated runs are painted as one picture drawn by `gpu` too, when it is given. One picture
    /// can't lie both under and over another, so runs with pictures among them are painted as meshes.
    #[allow(clippy::too_many_arguments)]
    fn paint_kept(
        &self,
        kept: &mut Option<KeptInk>,
        painter: &egui::Painter,
        at: &OnScreen,
        visible: Aabb2,
        colours: [Color32; 5],
        ppp: f32,
        pictures: &PictureTextures,
        only: Option<Only<'_>>,
        except: &[u64],
        skip_callouts: bool,
        kept_as: KeptAs,
        gpu: Option<&crate::gpu::mesh_picture::MeshPictures>,
    ) {
        let key = InkKey::new(painter, at, colours, ppp, only, except, kept_as);
        let options = key.options;
        let (origin, now) = (at.screen(Vec2::ZERO), painter.ctx().input(|i| i.time));
        // A GPU picture moving within a pixel keeps the ink made at its last phase until it rests.
        let resting = |ink: &mut KeptInk| {
            if ink.moved.0 != origin {
                ink.moved = (origin, now);
            }
            now - ink.moved.1 >= PHASE_REST
        };
        let moving = kept_as == KeptAs::Meshes
            && gpu.is_some()
            && kept.as_mut().is_some_and(|ink| ink.pictures.is_empty() && !resting(ink) && !ink.refused && ink.key.moved_from(&key));
        if moving {
            painter.ctx().request_repaint_after(std::time::Duration::from_secs_f64(PHASE_REST));
        } else if kept.as_ref().is_none_or(|ink| ink.key != key) {
            let runs = self.ink_runs(Vec::new(), at, ppp, only, except, skip_callouts);
            let among = self.pictures_in(only, except, skip_callouts);
            let (zoomed, canvas) = ((key.scale, now), painter.clip_rect().size());
            *kept = Some(KeptInk {
                runs,
                key,
                made_at: *at,
                pictures: among,
                meshes: Vec::new(),
                picture: None,
                moved: (origin, now),
                refused: false,
                zoomed,
                canvas,
            });
        }
        let Some(ink) = kept.as_mut() else { return };
        compact(ink);
        // Whole physical pixels, so lines the tessellator put on pixels stay on them.
        let by = ((at.screen(Vec2::ZERO) - ink.made_at.screen(Vec2::ZERO)) * ppp).round() / ppp;
        let clip = painter.clip_rect().translate(-by);
        if ink.pictures.is_empty() && (kept_as == KeptAs::Picture || (kept_as == KeptAs::Meshes && gpu.is_some())) {
            ink.refused = !self.paint_picture(ink, painter, clip, by, colours, ppp, options, gpu);
            if !ink.refused {
                return;
            }
            ink.picture = None;
        }
        let shown = self.made_runs(ink, at.rect(&visible).translate(-by), clip, colours, ppp, options);
        let paint_runs = |runs: &[MadeRun]| {
            let painted = in_order(&ink.meshes, runs);
            if by == egui::Vec2::ZERO {
                painter.extend(painted.cloned());
            } else {
                painter.extend(painted.cloned().map(|mut mesh| {
                    mesh.translate(by);
                    mesh
                }));
            }
        };
        let mut rest = shown.as_slice();
        for place in &ink.pictures {
            let (under, over) = rest.split_at(rest.partition_point(|made| made.first < *place));
            paint_runs(under);
            rest = over;
            if let Some(group) = self.groups.get(place.0)
                && let Some(mark) = group.marks.get(place.1)
            {
                paint_picture_mark(painter, mark, at, visible, group.ink_of(place.1, colours), ppp, pictures);
            }
        }
        paint_runs(rest);
    }

    /// The runs of `ink` that meet `area`, each tessellated within `clip` the first time it shows, or
    /// again when its meshes were made within another clip that cut it (both on the screen as at
    /// [`KeptInk::made_at`]). A key not [`InkKey::tessellated`] keeps the shapes as stroked, which
    /// no clip cuts, so they serve every clip.
    fn made_runs(
        &self,
        ink: &mut KeptInk,
        area: Rect,
        clip: Rect,
        colours: [Color32; 5],
        ppp: f32,
        options: egui::epaint::TessellationOptions,
    ) -> Vec<MadeRun> {
        let hair = 1.0 / ppp.max(0.1);
        let tessellate = ink.key.tessellated;
        // One budget for every run this paint strokes, as `paint_some` has one for the whole sheet.
        let mut dash_budget = MAX_POINTS;
        let mut shown = Vec::new();
        for run in &mut ink.runs {
            let Some(&first) = run.marks.first().filter(|_| run.area.intersects(area)) else { continue };
            let made = match &run.made {
                Some(made) if made.clip == clip || made.clip.contains_rect(run.area) => made.clone(),
                _ => {
                    let (shapes, mesh) = self.shapes_of(&run.marks, &ink.made_at, ALL_PAPER, colours, hair, &mut dash_budget);
                    let start = ink.meshes.len();
                    if tessellate {
                        ink.meshes.extend(tessellated(shapes, clip, ppp, options));
                    } else {
                        ink.meshes.extend(shapes);
                    }
                    let lines = start..ink.meshes.len();
                    if !mesh.is_empty() {
                        ink.meshes.push(egui::Shape::mesh(mesh));
                    }
                    let clip = if tessellate { clip } else { Rect::EVERYTHING };
                    let made = MadeRun { first, fills: lines.end..ink.meshes.len(), lines, clip };
                    run.made = Some(made.clone());
                    made
                }
            };
            shown.push(made);
        }
        shown
    }

    /// Paints `ink` as one textured rectangle moved `by`, so each frame of a drag sends four corners
    /// rather than every mesh (#30733). The picture is drawn from the runs' meshes, by `gpu` when it is
    /// given (#32723) and else as the GPU draws them ([`picture_of`]), over the ink that `clip` shows
    /// grown a quarter of the clip each way, and drawn again once the drag shows ink outside it. False,
    /// painting nothing, when the GPU or [`PICTURE_PIXELS`] takes no picture of even what `clip` shows.
    #[allow(clippy::too_many_arguments)]
    fn paint_picture(
        &self,
        ink: &mut KeptInk,
        painter: &egui::Painter,
        clip: Rect,
        by: egui::Vec2,
        colours: [Color32; 5],
        ppp: f32,
        options: egui::epaint::TessellationOptions,
        gpu: Option<&crate::gpu::mesh_picture::MeshPictures>,
    ) -> bool {
        let Some(bounds) = ink.runs.iter().map(|run| run.area).reduce(|a, b| a.union(b)) else { return true };
        let need = bounds.intersect(clip);
        if !need.is_positive() {
            return true;
        }
        let max_side = painter.ctx().input(|i| i.max_texture_side);
        let Some(needed) = pixel_window(need, ppp, max_side) else { return false };
        if ink.picture.as_ref().is_none_or(|picture| !holds(picture.origin, picture.size, needed) || !picture.texture.shown_by(gpu)) {
            let grown = need.expand2(clip.size() * 0.25).intersect(bounds);
            let (origin, size) = pixel_window(grown, ppp, max_side).unwrap_or(needed);
            let pixels = size.map(|side| u32::try_from(side).unwrap_or(u32::MAX));
            // A picture the GPU won't take, as after it refused a draw this size, falls back before
            // anything is made for it, or painted: the meshes show the current ink.
            if gpu.is_some_and(|maker| !maker.fits(pixels)) {
                return false;
            }
            let area = picture_area(origin, size, ppp);
            let shown = self.made_runs(ink, area, area, colours, ppp, options);
            let meshes = in_order(&ink.meshes, &shown).filter_map(|shape| if let egui::Shape::Mesh(mesh) = shape { Some(&**mesh) } else { None });
            let texture = match gpu {
                Some(maker) => {
                    // The texture is kept while the picture's size stays.
                    let mut slot = ink.picture.take().and_then(|picture| match picture.texture {
                        PictureTexture::Gpu(picture) => Some(picture),
                        PictureTexture::Cpu(_) => None,
                    });
                    // The draw goes before the picture's mesh: the window prepares it first.
                    let Some(draw) = maker.draw(&mut slot, meshes, origin, pixels, ppp) else { return false };
                    painter.add(draw);
                    let Some(picture) = slot else { return false };
                    PictureTexture::Gpu(picture)
                }
                None => {
                    let image = egui::ColorImage::new(size, picture_of(meshes, origin, size, ppp));
                    PictureTexture::Cpu(painter.ctx().load_texture("sheet-drag-picture", image, egui::TextureOptions::NEAREST))
                }
            };
            ink.picture = Some(InkPicture { origin, size, texture });
        }
        if let Some(picture) = &ink.picture {
            let mut mesh = egui::Mesh::with_texture(picture.texture.id());
            let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
            mesh.add_rect_with_uv(picture_area(picture.origin, picture.size, ppp).translate(by), uv, WHITE);
            painter.add(egui::Shape::mesh(mesh));
        }
        true
    }

    /// The marks `only` picks (every mark without it), less those of `except`, pictures left out, in
    /// runs for [`KeptInk`]: marks next to each other in the sheet's order, a run ending at
    /// [`RUN_MARKS`] marks, before it would reach past [`RUN_POINTS`] across the screen at `at`, or at a
    /// picture, which lies over the marks before it and under those after it.
    /// Each run of `kept` (of these marks, in the sheet's order) stays as it is, but a mark that lies
    /// within its reach in that order joins it, and it is then made again.
    fn ink_runs(&self, kept: Vec<InkRun>, at: &OnScreen, ppp: f32, only: Option<Only<'_>>, except: &[u64], skip_callouts: bool) -> Vec<InkRun> {
        let mut kept = kept.into_iter().peekable();
        let mut runs: Vec<InkRun> = Vec::new();
        // Whether the last run is one of `kept`, which no mark past its own last one joins.
        let mut last_kept = false;
        // Whether a picture came after the last run's marks. None lies within a run of `kept`.
        let mut past_picture = false;
        for (g, group) in self.ink_groups(only, except, skip_callouts) {
            for (index, mark) in group.marks.iter().enumerate() {
                let Some(area) = ink_area(mark, at, ppp) else {
                    past_picture = true;
                    continue;
                };
                if let Some(run) = kept.next_if(|run| run.marks.first() == Some(&(g, index))) {
                    runs.push(run);
                    last_kept = true;
                    past_picture = false;
                    continue;
                }
                let within = last_kept && runs.last().and_then(|run| run.marks.last()).is_some_and(|last| *last >= (g, index));
                let mut split = false;
                let joins = !last_kept
                    && !past_picture
                    && runs.last().is_some_and(|run| {
                        let both = run.area.union(area);
                        run.marks.len() < RUN_MARKS && both.width() <= RUN_POINTS && both.height() <= RUN_POINTS
                    });
                match runs.last_mut() {
                    Some(run) if within => {
                        if let Err(i) = run.marks.binary_search(&(g, index)) {
                            let both = run.area.union(area);
                            run.made = None;
                            if run.marks.len() < RUN_MARKS && both.width() <= RUN_POINTS && both.height() <= RUN_POINTS {
                                run.marks.insert(i, (g, index));
                                run.area = both;
                            } else {
                                // Past the run's limits: it ends before this mark and is made again, and
                                // this mark and the run's later ones go on as new runs under the limits.
                                run.marks.truncate(i);
                                let areas =
                                    run.marks.iter().filter_map(|&(g, k)| self.groups.get(g)?.marks.get(k)).filter_map(|m| ink_area(m, at, ppp));
                                if let Some(left) = areas.reduce(|a, b| a.union(b)) {
                                    run.area = left;
                                }
                                split = true;
                            }
                        }
                    }
                    Some(run) if joins => {
                        run.marks.push((g, index));
                        run.area = run.area.union(area);
                    }
                    _ => {
                        runs.push(InkRun { marks: vec![(g, index)], area, made: None });
                        last_kept = false;
                        past_picture = false;
                    }
                }
                if split {
                    if runs.last().is_some_and(|run| run.marks.is_empty()) {
                        runs.pop();
                    }
                    runs.push(InkRun { marks: vec![(g, index)], area, made: None });
                    last_kept = false;
                }
            }
        }
        runs
    }

    /// The groups whose marks kept ink holds: those `only` picks (every group without it), less
    /// those of `except`, a detail view's callout left out with `skip_callouts`.
    fn ink_groups<'a>(&'a self, only: Option<Only<'a>>, except: &'a [u64], skip_callouts: bool) -> impl Iterator<Item = (usize, &'a GroupMarks)> {
        let excluded = owner_lookup(except);
        self.picked(only, skip_callouts).filter(move |(_, group)| !excluded(group.owner))
    }

    /// The groups `only` picks (every group without it), by index, a detail view's callout left out
    /// with `skip_callouts`.
    fn picked<'a>(&'a self, only: Option<Only<'a>>, skip_callouts: bool) -> impl Iterator<Item = (usize, &'a GroupMarks)> {
        let selected = only.map(Only::group_filter);
        let keeps = move |group: &GroupMarks| !(skip_callouts && group.callout) && selected.as_ref().is_none_or(|accept| accept(group));
        self.groups.iter().enumerate().filter(move |(_, group)| keeps(group))
    }

    /// The shapes of `marks` (by group and mark index) that meet `visible`, each in its role's
    /// colour of `colours`: their lines, and their fills' triangles in one mesh. Their dashes come
    /// out of `dash_budget`, which one paint shares among all the marks it strokes ([`MAX_POINTS`]).
    #[allow(clippy::too_many_arguments)]
    fn shapes_of(
        &self,
        marks: &[(usize, usize)],
        at: &OnScreen,
        visible: Aabb2,
        colours: [Color32; 5],
        hair: f32,
        dash_budget: &mut usize,
    ) -> (Vec<egui::Shape>, egui::Mesh) {
        let mut shapes = Vec::new();
        let mut mesh = egui::Mesh::default();
        for &(group, index) in marks {
            let Some((group, mark)) = self.groups.get(group).and_then(|g| g.marks.get(index).map(|mark| (g, mark))) else { continue };
            ink_mark(&mut shapes, &mut mesh, mark, at, visible, group.ink_of(index, colours), hair, dash_budget);
        }
        (shapes, mesh)
    }

    /// The shapes of the lines and fills among the marks `only` picks, as a kept run makes them:
    /// lines, then fills; pictures left out.
    #[cfg(test)]
    fn ink_shapes(
        &self,
        at: &OnScreen,
        visible: Aabb2,
        colours: [Color32; 5],
        ppp: f32,
        only: Option<Only<'_>>,
        skip_callouts: bool,
    ) -> Vec<egui::Shape> {
        let marks: Vec<(usize, usize)> =
            self.picked(only, skip_callouts).flat_map(|(g, group)| (0..group.marks.len()).map(move |index| (g, index))).collect();
        let mut dash_budget = MAX_POINTS;
        let (mut shapes, mut mesh) = self.shapes_of(&marks, at, visible, colours, 1.0 / ppp.max(0.1), &mut dash_budget);
        flush(&mut shapes, &mut mesh);
        shapes
    }

    /// The marks of the objects in `lit` again, over the sheet, in `accent`: a hovered or selected
    /// object, as a sketch shows its hovered and selected dimensions and curves, with no box round it
    /// unless it has no marks of its own (one of `objects`). They are stroked once for the objects
    /// lit, the zoom and the accent, and the same shapes shown again each frame after ([`Marks::lit`]).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_lit(
        &self,
        painter: &egui::Painter,
        at: &OnScreen,
        visible: Aabb2,
        ppp: f32,
        pictures: &PictureTextures,
        objects: &[SheetObject],
        lit: &[u64],
        accent: Color32,
    ) {
        // An object both selected and hovered is named twice; in any order, the same objects are
        // the same highlight.
        let mut owners = lit.to_vec();
        owners.sort_unstable();
        owners.dedup();
        let only = Only { owners: &owners, labels: &[] };
        let Ok(mut kept) = self.lit.lock() else {
            self.paint_some(painter, at, visible, [accent; 5], ppp, pictures, objects, Some(only), false);
            return;
        };
        // A hover that came and went shows the highlight kept before it again.
        if let Ok(mut before) = self.lit_before.lock() {
            reuse_kept(&mut kept, &mut before, &InkKey::new(painter, at, [accent; 5], ppp, Some(only), &[], KeptAs::Shapes));
        }
        self.paint_kept(&mut kept, painter, at, visible, [accent; 5], ppp, pictures, Some(only), &[], false, KeptAs::Shapes, None);
        drop(kept);
        self.paint_boxes(painter, at, objects, only, accent);
    }

    /// The marks of the objects in `moving` in `accent`, as a drag shows them where they go: a detail
    /// view's callout on its parent is left out, since it stays where the parent is drawn.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_moving(
        &self,
        painter: &egui::Painter,
        at: &OnScreen,
        visible: Aabb2,
        ppp: f32,
        pictures: &PictureTextures,
        objects: &[SheetObject],
        moving: &[u64],
        accent: Color32,
    ) {
        self.paint_some(painter, at, visible, [accent; 5], ppp, pictures, objects, Some(Only { owners: moving, labels: &[] }), true);
    }

    /// [`Self::paint_dragged_group`] for a drag's first group, with no GPU: its picture drawn on the CPU
    /// ([`picture_of`]).
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_dragged(
        &self,
        painter: &egui::Painter,
        at: &OnScreen,
        visible: Aabb2,
        ppp: f32,
        pictures: &PictureTextures,
        objects: &[SheetObject],
        owners: &[u64],
        labels: &[u64],
        accent: Color32,
    ) {
        self.paint_dragged_group(painter, at, visible, ppp, pictures, objects, owners, labels, accent, 0, None);
    }

    /// What one of a sheet drag's groups, `slot`, moves, in `accent`, as [`Self::paint_moving`] paints a
    /// moving view: every mark of `owners`, and of the views in `labels` only their labels, which move
    /// without them. Each group keeps its own meshes, the first in [`Marks::dragged`], so groups going
    /// different ways don't make each other's again every frame. Its picture is drawn by `gpu`, the
    /// window's GPU, when it is given, as the still sheet's is (#32723), and else on the CPU.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_dragged_group(
        &self,
        painter: &egui::Painter,
        at: &OnScreen,
        visible: Aabb2,
        ppp: f32,
        pictures: &PictureTextures,
        objects: &[SheetObject],
        owners: &[u64],
        labels: &[u64],
        accent: Color32,
        slot: usize,
        gpu: Option<&crate::gpu::mesh_picture::MeshPictures>,
    ) {
        let only = Only { owners, labels };
        // A group with a picture in it (a shaded view's) can't be one picture itself: it keeps its meshes.
        let pictured = self.pictured(Some(only));
        let (kept_as, gpu) = if pictured { (KeptAs::Meshes, None) } else { (KeptAs::Picture, gpu) };
        let paint =
            |kept: &mut Option<KeptInk>| self.paint_kept(kept, painter, at, visible, [accent; 5], ppp, pictures, Some(only), &[], true, kept_as, gpu);
        let kept = match slot.checked_sub(1) {
            None => self.dragged.lock().map(|mut kept| paint(&mut kept)).is_ok(),
            Some(index) => self
                .dragged_more
                .lock()
                .map(|mut more| {
                    if more.len() <= index {
                        more.resize_with(index + 1, || None);
                    }
                    more.get_mut(index).map(paint)
                })
                .is_ok_and(|painted| painted.is_some()),
        };
        if !kept {
            self.paint_some(painter, at, visible, [accent; 5], ppp, pictures, objects, Some(only), true);
        } else if pictured {
            self.paint_boxes(painter, at, objects, only, accent);
        }
    }

    /// Lets go of the meshes of a sheet drag's groups past its first `groups`: a drag with fewer
    /// groups than the last one doesn't hold the others' meshes.
    pub(crate) fn keep_dragged_groups(&self, groups: usize) {
        if let Ok(mut more) = self.dragged_more.lock() {
            more.truncate(groups.saturating_sub(1));
        }
    }
    /// Every mark, or with `only` the marks of those objects, each in its role's colour of `colours`
    /// ([`Marks::paint`]).
    #[allow(clippy::too_many_arguments)]
    fn paint_some(
        &self,
        painter: &egui::Painter,
        at: &OnScreen,
        visible: Aabb2,
        colours: [Color32; 5],
        ppp: f32,
        pictures: &PictureTextures,
        objects: &[SheetObject],
        only: Option<Only<'_>>,
        skip_callouts: bool,
    ) {
        self.paint_some_except(painter, at, visible, colours, ppp, pictures, objects, only, skip_callouts, &[]);
    }

    /// [`Marks::paint_some`] less the marks of the objects in `except`.
    #[allow(clippy::too_many_arguments)]
    fn paint_some_except(
        &self,
        painter: &egui::Painter,
        at: &OnScreen,
        visible: Aabb2,
        colours: [Color32; 5],
        ppp: f32,
        pictures: &PictureTextures,
        objects: &[SheetObject],
        only: Option<Only<'_>>,
        skip_callouts: bool,
        except: &[u64],
    ) {
        let hair = 1.0 / ppp.max(0.1);
        let mut shapes = Vec::new();
        let mut mesh = egui::Mesh::default();
        let mut dash_budget = MAX_POINTS;
        let visible_groups = self.ink_groups(only, except, skip_callouts).map(|(_, group)| group);
        for (mark, ink) in visible_groups.flat_map(|group| group.inked(colours)) {
            match mark {
                Mark::Line { .. } | Mark::Dashed { .. } | Mark::Fill { .. } => {
                    ink_mark(&mut shapes, &mut mesh, mark, at, visible, ink, hair, &mut dash_budget)
                }
                Mark::Picture { .. } => {
                    // The fills before it lie under it, as in the scene; those after it, on it.
                    flush(&mut shapes, &mut mesh);
                    painter.extend(shapes.drain(..));
                    paint_picture_mark(painter, mark, at, visible, ink, ppp, pictures);
                }
            }
        }
        flush(&mut shapes, &mut mesh);
        painter.extend(shapes);
        if let Some(only) = only {
            self.paint_boxes(painter, at, objects, only, colours[0]);
        }
    }

    /// The box of each object in `only` with no lines of its own, in `ink`. A view with no lines
    /// (not drawn yet, nothing to draw, or can't be drawn) shows its box instead, so a click, a hover
    /// or a drag on it still shows. Only a view is on the sheet with nothing drawn: anything else
    /// that draws nothing isn't an object.
    fn paint_boxes(&self, painter: &egui::Painter, at: &OnScreen, objects: &[SheetObject], only: Only<'_>, ink: Color32) {
        let stroke = Stroke::new(Tokens::get().space_2 * 0.75, ink);
        let bare = |o: &&SheetObject| o.kind == ObjectKind::View && only.owners.contains(&o.object) && !self.draws(o.object, o.kind);
        for object in objects.iter().filter(bare) {
            painter.rect_stroke(at.rect(&object.boundary_mm.unwrap_or(object.bounds_mm)), 0.0, stroke, egui::StrokeKind::Middle);
        }
    }
}

/// Paints `mark`, when it is a picture and meets `visible`: its pixels from `pictures`, or its frame in
/// `ink` until it has them.
fn paint_picture_mark(painter: &egui::Painter, mark: &Mark, at: &OnScreen, visible: Aabb2, ink: Color32, ppp: f32, pictures: &PictureTextures) {
    let Mark::Picture { source, rect, opacity, clip, within } = mark else { return };
    let uploaded = pictures.get(*source);
    match uploaded.filter(|u| !u.tiles.is_empty()) {
        Some(u) => {
            // Cut to its place, as the writers cut it; a stale picture is its last one,
            // shown over its own grid, where it was drawn, until the new one comes.
            let (x0, y0, x1, y1) = u.grid.covers();
            let over = if u.stale { Aabb2 { min: Vec2::new(x0, y0), max: Vec2::new(x1, y1) } } else { *rect };
            let shown = within.map_or(over, |bounds| bounds.intersection(&over));
            if shown.is_empty() || !shown.meets(&visible) {
                return;
            }
            // A fifth of a pixel, in millimetres, for a circle clip's edge.
            let tol = (TOLERANCE_PX / (at.scale * f64::from(ppp))).max(1e-5);
            for tile in &u.tiles {
                if let Some(mesh) = tile_mesh(at, &u.grid, tile, shown, clip.as_ref(), *opacity, tol) {
                    painter.add(egui::Shape::mesh(mesh));
                }
            }
        }
        None if !rect.meets(&visible) => {}
        None => {
            let r = at.rect(rect);
            let corners = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
            let dim = ink.gamma_multiply(0.6);
            painter.extend(egui::Shape::dashed_line(&corners, Stroke::new(1.0 / ppp.max(0.1), dim), 6.0, 4.0));
            // Can't be drawn: why, in words beside the frame (D26), not colour alone.
            if let Some(why) = uploaded.and_then(|u| u.why.as_deref()) {
                let t = Tokens::get();
                let text = tr!("ui.sheet_page.picture_failed", reason = why);
                let at = r.left_top() + vec2(t.space_4, t.space_4);
                painter.text(at, egui::Align2::LEFT_TOP, text, egui::FontId::proportional(t.font_label), dim);
            }
        }
    }
}

/// Where `mark` reaches on screen at `at`, at `ppp` pixels a point, for a run of kept ink
/// ([`InkRun::area`]); none for a picture, which isn't kept ink.
fn ink_area(mark: &Mark, at: &OnScreen, ppp: f32) -> Option<Rect> {
    // A line is drawn at least a pixel wide, and its edge feathered a pixel further.
    let edge = 2.0 / ppp.max(0.1);
    let reach = match mark {
        Mark::Line { width_mm, bounds, .. } | Mark::Dashed { width_mm, bounds, .. } => bounds.inflated(*width_mm),
        Mark::Fill { bounds, .. } => *bounds,
        Mark::Picture { .. } => return None,
    };
    Some(at.rect(&reach).expand(edge))
}

/// `shapes` tessellated once inside `clip`, at `ppp` with `options`, as meshes to paint again in
/// later frames ([`Marks::ink`], [`Marks::dragged`]).
fn tessellated(shapes: Vec<egui::Shape>, clip: Rect, ppp: f32, options: egui::epaint::TessellationOptions) -> Vec<egui::Shape> {
    let clipped = shapes.into_iter().map(|shape| egui::epaint::ClippedShape::new(clip, shape)).collect();
    // Without the font atlas's prepared discs: their texture coordinates are fractions of the
    // atlas as it is now, which a kept mesh would get wrong once text grows the atlas. The line
    // ends are tessellated as polygons instead, which use only the atlas's white texel.
    egui::epaint::Tessellator::new(ppp, options, [1, 1], Vec::new())
        .tessellate_shapes(clipped)
        .into_iter()
        .filter_map(|primitive| match primitive.primitive {
            egui::epaint::Primitive::Mesh(mesh) => Some(egui::Shape::mesh(mesh)),
            egui::epaint::Primitive::Callback(_) | egui::epaint::Primitive::Clear(_) => None,
        })
        .collect()
}

/// The shapes of `mark`, a line or a fill, in `ink`, added to `shapes`; a fill's triangles go into
/// `mesh`, which [`flush`] adds in its place. A mark outside `visible` adds nothing.
#[allow(clippy::too_many_arguments)]
fn ink_mark(
    shapes: &mut Vec<egui::Shape>,
    mesh: &mut egui::Mesh,
    mark: &Mark,
    at: &OnScreen,
    visible: Aabb2,
    ink: Color32,
    hair: f32,
    dash_budget: &mut usize,
) {
    match mark {
        Mark::Line { points, closed, width_mm, bounds } => {
            if !bounds.inflated(*width_mm).meets(&visible) {
                return;
            }
            let width = stroke_width_points(*width_mm, at.scale, hair);
            let points: Vec<Pos2> = points.iter().map(|p| at.screen(*p)).collect();
            round_line(shapes, &points, *closed, Stroke::new(width, ink));
        }
        Mark::Fill { triangles, outlines, bounds } => {
            if !bounds.meets(&visible) {
                return;
            }
            // Each corner once: a glyph's neighbouring triangles share theirs (#30733).
            let mut corners: HashMap<[u32; 2], u32> = HashMap::new();
            for tri in triangles {
                let [a, b, c] = (*tri).map(|p| {
                    let p = at.screen(p);
                    *corners.entry([p.x.to_bits(), p.y.to_bits()]).or_insert_with(|| {
                        mesh.colored_vertex(p, ink);
                        mesh.vertices.len() as u32 - 1
                    })
                });
                mesh.add_triangle(a, b, c);
            }
            for outline in outlines {
                let points: Vec<Pos2> = outline.iter().map(|p| at.screen(*p)).collect();
                round_line(shapes, &points, true, Stroke::new(hair * 0.5, ink));
            }
        }
        Mark::Dashed { stroke, width_mm, bounds } => {
            // The same pen as a plain line: the dash pattern stays in paper millimetres, but the
            // width it is stroked at follows the sheet's line-width mode.
            let width = stroke_width_points(*width_mm, at.scale, hair);
            let cap_width = f64::from(width) / at.scale;
            if !bounds.inflated(cap_width).meets(&visible) {
                return;
            }
            // The dash intervals use the width actually painted, including the floor.
            // Flattened curves, glyphs and fills retain their octave cache.
            let mut draw = |run: &DashRun| {
                if !run.bounds.inflated(cap_width).meets(&visible) {
                    return;
                }
                let points: Vec<Pos2> = run.points.iter().map(|p| at.screen(*p)).collect();
                round_line(shapes, &points, false, Stroke::new(width, ink));
            };
            if stroke.with_runs(*width_mm, cap_width, dash_budget, &mut draw).is_err() {
                // A busy or over-budget cache must not remove existing paint.
                // These ordinary runs were already checked when the marks were built.
                stroke.ordinary.iter().for_each(draw);
            }
        }
        Mark::Picture { .. } => {}
    }
}

/// The cosine of the sharpest turn a line is drawn through in one piece: past 30° egui's miter
/// (which has no limit) would show past the round join the writers draw, by more than 3.5% of the
/// half width.
const SMOOTH_TURN_COS: f64 = 0.866;

/// Points of a line closer than this on screen are one point, in pixels.
const SAME_POINT_PX: f64 = 1e-3;

/// A line through `points` with round caps and round joins, as every writer strokes it
/// ([`solidcraft_geom::paper`]): egui strokes with butt caps and unlimited miters, so the line is
/// drawn in the runs the kernel cuts it into at each sharper turn, with a disc one width across at
/// the ends of every run. A line that closes without a sharp turn is one loop with no ends.
fn round_line(shapes: &mut Vec<egui::Shape>, points: &[Pos2], closed: bool, stroke: Stroke) {
    let points: Vec<[f64; 2]> = points.iter().map(|p| [f64::from(p.x), f64::from(p.y)]).collect();
    let runs = solidcraft_feature_drawing::ops::stroke_runs::runs(&points, closed, SAME_POINT_PX, SMOOTH_TURN_COS);
    let r = stroke.width / 2.0;
    let on_screen = |p: &[f64; 2]| pos2(p[0] as f32, p[1] as f32);
    for run in &runs {
        let piece: Vec<Pos2> = run.points.iter().map(on_screen).collect();
        if run.closed {
            shapes.push(egui::Shape::closed_line(piece, stroke));
            continue;
        }
        if let Some(start) = piece.first() {
            shapes.push(egui::Shape::circle_filled(*start, r, stroke.color));
        }
        if piece.len() > 1 {
            shapes.push(egui::Shape::line(piece, stroke));
        }
    }
    if let Some(end) = runs.last().filter(|run| !run.closed && run.points.len() > 1).and_then(|run| run.points.last()) {
        shapes.push(egui::Shape::circle_filled(on_screen(end), r, stroke.color));
    }
}

/// The kept meshes of `shown` in the order [`Marks::paint_some`] paints them: every run's lines, then
/// every run's fills.
fn in_order<'a>(meshes: &'a [egui::Shape], shown: &'a [MadeRun]) -> impl Iterator<Item = &'a egui::Shape> {
    let lines = shown.iter().map(|made| made.lines.clone());
    let order = lines.chain(shown.iter().map(|made| made.fills.clone()));
    order.flat_map(|range| meshes.get(range).unwrap_or_default())
}

/// The physical pixels `area` (points) touches at `ppp`: the top-left pixel and the size. None when
/// a side is longer than `max_side` or the whole is over [`PICTURE_PIXELS`].
fn pixel_window(area: Rect, ppp: f32, max_side: usize) -> Option<([i32; 2], [usize; 2])> {
    let (min, max) = ((area.min.to_vec2() * ppp).floor(), (area.max.to_vec2() * ppp).ceil());
    let size = max - min;
    if !(min.x.is_finite() && min.y.is_finite() && size.x >= 1.0 && size.y >= 1.0) {
        return None;
    }
    let [w, h] = [size.x as usize, size.y as usize];
    (w <= max_side && h <= max_side && w.saturating_mul(h) <= PICTURE_PIXELS).then_some(([min.x as i32, min.y as i32], [w, h]))
}

/// Whether the pixels from `origin` of `size` hold the window `inner` (a [`pixel_window`]).
fn holds(origin: [i32; 2], size: [usize; 2], inner: ([i32; 2], [usize; 2])) -> bool {
    let (o, s) = inner;
    (0..2).all(|i| o[i] >= origin[i] && i64::from(o[i]) + s[i] as i64 <= i64::from(origin[i]) + size[i] as i64)
}

/// The rectangle, in points at `ppp`, of the pixels from `origin` of `size`.
fn picture_area(origin: [i32; 2], size: [usize; 2], ppp: f32) -> Rect {
    let min = Pos2::new(origin[0] as f32, origin[1] as f32) / ppp;
    Rect::from_min_size(min, egui::vec2(size[0] as f32, size[1] as f32) / ppp)
}

/// The pixels `meshes` paint, in order, into a clear picture `size` pixels wide and high whose
/// top-left pixel is `origin` (physical pixels at `ppp`), as egui's GPU renderer paints them, so the
/// picture over the sheet is what the meshes over the sheet are, up to 8-bit rounding:
/// - a triangle covers each pixel whose centre lies inside it; a centre on an edge counts only for a
///   top or left edge, so two triangles that share an edge cover each pixel on it once;
/// - its corners' premultiplied colours are interpolated at the centre;
/// - it is blended "over" what lies below, and kept as 8-bit values.
///
/// The meshes are a sheet's marks: their texture is the atlas's white texel, so it isn't sampled.
fn picture_of<'a>(meshes: impl IntoIterator<Item = &'a egui::Mesh>, origin: [i32; 2], size: [usize; 2], ppp: f32) -> Vec<Color32> {
    picture_counted(meshes, origin, size, ppp).0
}

/// [`picture_of`], and how many pixel centres it tested. Which pixels each triangle covers, and its
/// corners' weights there, are [`cad_geom::raster::cover_triangle`]'s: a long diagonal line costs
/// about its length, not its width times its height (#30733).
fn picture_counted<'a>(meshes: impl IntoIterator<Item = &'a egui::Mesh>, origin: [i32; 2], size: [usize; 2], ppp: f32) -> (Vec<Color32>, usize) {
    let [width, height] = size;
    let mut tested = 0usize;
    let mut pixels = vec![Color32::TRANSPARENT; width * height];
    if width == 0 || height == 0 {
        return (pixels, 0);
    }
    let place = |v: &egui::epaint::Vertex| [v.pos.x * ppp - origin[0] as f32, v.pos.y * ppp - origin[1] as f32];
    let rgba = |c: Color32| [c.r(), c.g(), c.b(), c.a()].map(f32::from);
    for mesh in meshes {
        for &[i, j, k] in mesh.indices.as_chunks::<3>().0 {
            let corner = |n: u32| mesh.vertices.get(n as usize);
            let (Some(a), Some(b), Some(c)) = (corner(i), corner(j), corner(k)) else { continue };
            let colours = [rgba(a.color), rgba(b.color), rgba(c.color)];
            tested += cad_geom::raster::cover_triangle([place(a), place(b), place(c)], width, height, |x, y, [wa, wb, wc], area| {
                // The corners' premultiplied colours mixed by their weights, laid "over" the pixel.
                let src: [f32; 4] = std::array::from_fn(|i| (wa * colours[0][i] + wb * colours[1][i] + wc * colours[2][i]) / area / 255.0);
                let Some(pixel) = pixels.get_mut(y * width + x) else { return };
                let dst = rgba(*pixel);
                let out: [u8; 4] = std::array::from_fn(|i| ((src[i] + dst[i] / 255.0 * (1.0 - src[3])) * 255.0).round().clamp(0.0, 255.0) as u8);
                *pixel = Color32::from_rgba_premultiplied(out[0], out[1], out[2], out[3]);
            });
        }
    }
    (pixels, tested)
}

/// Lets go of the kept meshes no run uses any more (a run made again within a new clip leaves its old
/// ones behind) once they outnumber the ones in use.
fn compact(ink: &mut KeptInk) {
    let KeptInk { runs, meshes, .. } = ink;
    let used: usize = runs.iter().filter_map(|run| run.made.as_ref()).map(|made| made.lines.len() + made.fills.len()).sum();
    if meshes.len() <= 2 * used + 64 {
        return;
    }
    let mut kept = Vec::with_capacity(used);
    for made in runs.iter_mut().filter_map(|run| run.made.as_mut()) {
        let lines = kept.len();
        kept.extend(meshes.get(made.lines.clone()).unwrap_or_default().iter().cloned());
        let fills = kept.len();
        kept.extend(meshes.get(made.fills.clone()).unwrap_or_default().iter().cloned());
        made.lines = lines..fills;
        made.fills = fills..kept.len();
    }
    *meshes = kept;
}

/// Adds the fills gathered so far into `mesh` to `shapes`, and empties it.
fn flush(shapes: &mut Vec<egui::Shape>, mesh: &mut egui::Mesh) {
    if !mesh.is_empty() {
        shapes.push(egui::Shape::mesh(std::mem::take(mesh)));
    }
}

/// The pixels of a sheet's pictures as textures, by picture source, kept between frames. The
/// provider makes a new `rows` for each new picture, so a picture is uploaded once when its rows are
/// new (another `Arc`) and never again for the same rows; one that leaves the sheet is let go.
#[derive(Default)]
pub(crate) struct PictureTextures {
    pictures: HashMap<u64, Uploaded>,
    /// Pictures uploaded so far: one each time a picture's rows are new.
    uploads: u64,
}

/// One picture as the page has it.
struct Uploaded {
    view: u64,
    /// The rows its textures were made from, to tell new rows by their address.
    rows: Option<Arc<[u8]>>,
    grid: PixelGrid,
    /// Its textures, each at most the GPU's largest side: none until it is drawn, or when it can't be.
    tiles: Vec<Tile>,
    stale: bool,
    why: Option<String>,
}

/// Columns and rows `window` of a picture's grid, as one texture.
struct Tile {
    texture: egui::TextureHandle,
    window: GridWindow,
}

impl PictureTextures {
    /// Brings the textures up to `pictures`, the sheet's answer this frame: textures at most
    /// `max_side` pixels a side.
    fn sync(&mut self, ctx: &egui::Context, pictures: &[SheetPicture], max_side: usize) {
        self.pictures.retain(|source, _| pictures.iter().any(|p| p.source == *source));
        for p in pictures {
            if let Some(u) = self.pictures.get_mut(&p.source)
                && same_rows(&u.rows, &p.rows)
            {
                // The same pixels; the engine moves their grid with their view, stale or not.
                (u.grid, u.stale, u.why) = (p.grid, p.stale, p.why.clone());
                continue;
            }
            let tiles = p.rows.as_ref().map(|rows| tiles(ctx, p.source, &p.grid, rows, max_side)).unwrap_or_default();
            self.uploads += u64::from(!tiles.is_empty());
            let uploaded = Uploaded { view: p.view, rows: p.rows.clone(), grid: p.grid, tiles, stale: p.stale, why: p.why.clone() };
            self.pictures.insert(p.source, uploaded);
        }
    }

    fn get(&self, source: u64) -> Option<&Uploaded> {
        self.pictures.get(&source)
    }

    /// Each picture, for `ui.inspect`: how it shows where it is on screen, as its pixels, its frame (not
    /// drawn yet) or failed (with why). Off screen, none of them is painted.
    fn inspect(&self) -> Vec<Value> {
        let mut out: Vec<(u64, Value)> = self
            .pictures
            .iter()
            .map(|(source, u)| {
                let shown = if !u.tiles.is_empty() {
                    "pixels"
                } else if u.why.is_some() {
                    "failed"
                } else {
                    "frame"
                };
                let view = solidcraft_engine::doc::ids::encode(u.view);
                (*source, json!({"source": source, "view": view, "shown": shown, "tiles": u.tiles.len(), "stale": u.stale, "why": u.why}))
            })
            .collect();
        out.sort_by_key(|(source, _)| *source);
        out.into_iter().map(|(_, v)| v).collect()
    }
}

/// The same rows: both none, or the same allocation (the provider's new picture is a new one).
fn same_rows(a: &Option<Arc<[u8]>>, b: &Option<Arc<[u8]>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// `rows` (straight alpha sRGB RGBA, top row first, `grid`'s size) as textures of at most `max_side`
/// a side, left to right then top to bottom. None when the rows aren't the grid's size.
fn tiles(ctx: &egui::Context, source: u64, grid: &PixelGrid, rows: &[u8], max_side: usize) -> Vec<Tile> {
    let (width, height) = (grid.width as usize, grid.height as usize);
    if max_side == 0 || width.checked_mul(height).and_then(|n| n.checked_mul(4)) != Some(rows.len()) {
        return Vec::new();
    }
    // Zoomed out, mipmaps keep a picture smooth rather than speckled where the renderer makes them
    // (egui_glow); egui-wgpu makes one level only, so there it is filtered linearly (H5-F4).
    let options = egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR };
    let mut out = Vec::new();
    for y0 in (0..height).step_by(max_side) {
        for x0 in (0..width).step_by(max_side) {
            let (x1, y1) = ((x0 + max_side).min(width), (y0 + max_side).min(height));
            let mut pixels = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
            for row in y0..y1 {
                let start = (row * width + x0) * 4;
                let Some(part) = rows.get(start..start + (x1 - x0) * 4) else { return Vec::new() };
                pixels.extend_from_slice(part);
            }
            let image = egui::ColorImage::from_rgba_unmultiplied([x1 - x0, y1 - y0], &pixels);
            let texture = ctx.load_texture(format!("sheet-picture-{source}-{x0}-{y0}"), image, options);
            let window = GridWindow { x0: x0 as u32, y0: y0 as u32, x1: x1 as u32, y1: y1 as u32 };
            out.push(Tile { texture, window });
        }
    }
    out
}

/// The part of `tile` inside `shown` (and inside a circle `clip`) as a textured mesh, at `opacity`;
/// a circle's edge within `tol` millimetres. None when nothing of it shows.
fn tile_mesh(at: &OnScreen, grid: &PixelGrid, tile: &Tile, shown: Aabb2, clip: Option<&Clip>, opacity: f64, tol: f64) -> Option<egui::Mesh> {
    // The tile's paper rectangle: its first column's left edge to its last's right, its last row's
    // bottom edge to its first row's top (a tile is never empty).
    let w = tile.window;
    let tile_rect = Aabb2 {
        min: Vec2::new(grid.column(w.x0).0, grid.row(w.y1.saturating_sub(1)).0),
        max: Vec2::new(grid.column(w.x1.saturating_sub(1)).1, grid.row(w.y0).1),
    };
    let area = tile_rect.intersection(&shown);
    if area.is_empty() {
        return None;
    }
    let corners = vec![area.min, Vec2::new(area.max.x, area.min.y), area.max, Vec2::new(area.min.x, area.max.y)];
    let outline = match clip {
        Some(Clip::Circle { center, radius }) => cut_to(circle(*center, *radius, tol), &area),
        _ => corners,
    };
    if outline.len() < 3 {
        return None;
    }
    let size = tile_rect.size();
    let uv = |q: Vec2| pos2(((q.x - tile_rect.min.x) / size.x) as f32, ((tile_rect.max.y - q.y) / size.y) as f32);
    // The texture is premultiplied, so the tint scales every channel.
    let tint = WHITE.gamma_multiply(opacity.clamp(0.0, 1.0) as f32);
    let mut mesh = egui::Mesh::with_texture(tile.texture.id());
    for q in &outline {
        mesh.vertices.push(egui::epaint::Vertex { pos: at.screen(*q), uv: uv(*q), color: tint });
    }
    for i in 1..outline.len() as u32 - 1 {
        mesh.add_triangle(0, i, i + 1);
    }
    Some(mesh)
}

/// A circle as a polygon whose edges stray at most `tol` from it, counter-clockwise.
fn circle(center: Vec2, radius: f64, tol: f64) -> Vec<Vec2> {
    let step = 2.0 * (1.0 - (tol / radius.max(tol)).min(1.0)).det_acos();
    let n = (std::f64::consts::TAU / step.max(1e-3)).ceil().clamp(16.0, 1024.0) as usize;
    (0..n).map(|i| center + Vec2::from_angle(std::f64::consts::TAU * i as f64 / n as f64) * radius).collect()
}

/// `polygon` (convex) cut to the rectangle `b`: what lies inside both (Sutherland and Hodgman).
fn cut_to(polygon: Vec<Vec2>, b: &Aabb2) -> Vec<Vec2> {
    // How far inside each side a point is: each side keeps its points and adds where an edge crosses it.
    let sides: [fn(Vec2, &Aabb2) -> f64; 4] = [|q, b| q.x - b.min.x, |q, b| b.max.x - q.x, |q, b| q.y - b.min.y, |q, b| b.max.y - q.y];
    let mut out = polygon;
    for inside in sides {
        let input = std::mem::take(&mut out);
        let Some(&last) = input.last() else { return out };
        let mut prev = last;
        for &q in &input {
            let (dq, dp) = (inside(q, b), inside(prev, b));
            if (dq >= 0.0) != (dp >= 0.0) {
                out.push(prev + (q - prev) * (dp / (dp - dq)));
            }
            if dq >= 0.0 {
                out.push(q);
            }
            prev = q;
        }
    }
    out
}

#[derive(Debug)]
enum Fault {
    TooMany,
    Invalid(String),
}

#[cfg(test)]
fn marks_detail(scene: &Scene, tol: f64, detail: bool) -> Result<Vec<Mark>, Fault> {
    mark_groups(scene, tol, detail, None).map(|groups| groups.into_iter().flat_map(|group| group.marks).collect())
}

/// Which of `scene`'s groups draw what the group at the same place in `previous`'s scene drew, by
/// index. The checked scene keeps the same group order when prepared, and a group's clipping and font
/// inputs determine its prepared group and glyph outlines, so a change to those changes every group.
fn unchanged(previous: &Marks, scene: &Scene) -> Vec<bool> {
    let same_sheet = |old: &&Arc<Scene>| old.size_mm == scene.size_mm && old.clips == scene.clips && old.fonts == scene.fonts;
    let Some(old) = previous.source.as_ref().filter(same_sheet) else { return Vec::new() };
    scene.groups.iter().enumerate().map(|(index, group)| old.groups.get(index) == Some(group)).collect()
}

/// Reuse an unchanged group's marks when a new scene arrives at the same zoom and detail level:
/// `previous` holds the marks before and which groups are [`unchanged`].
fn mark_groups(scene: &Scene, tol: f64, detail: bool, previous: Option<(Vec<GroupMarks>, &[bool])>) -> Result<Vec<GroupMarks>, Fault> {
    let prepared = scene.prepare().map_err(|e| Fault::Invalid(e.to_string()))?;
    let mut budget = MAX_POINTS;
    let mut groups = Vec::with_capacity(prepared.groups().len());
    let sheet = Aabb2 { min: Vec2::ZERO, max: scene.size_mm };
    let (old, same) = previous.unwrap_or_default();
    let mut old = old.into_iter();
    let clips: HashMap<u64, Clip> = scene.clips.iter().copied().collect();
    for (index, group) in prepared.groups().iter().enumerate() {
        let cached = old.next().filter(|_| same.get(index) == Some(&true));
        if let Some(cached) = cached {
            budget = budget.checked_sub(cached.points).ok_or(Fault::TooMany)?;
            groups.push(cached);
        } else {
            groups.push(mark_group(group, &prepared, clips.get(&group.object).copied(), sheet, tol, detail, &mut budget)?);
        }
    }
    Ok(groups)
}

fn mark_group(
    group: &Group,
    prepared: &Prepared<'_>,
    clip: Option<Clip>,
    sheet: Aabb2,
    tol: f64,
    detail: bool,
    budget: &mut usize,
) -> Result<GroupMarks, Fault> {
    let before = *budget;
    let mut marks = Vec::new();
    let mut roles = Vec::new();
    // A detail view's callout on its parent is the one label group that strokes an outline.
    let callout = group.kind == ObjectKind::ViewLabel && group.items.iter().any(|item| matches!(item, Item::Stroke { .. }));
    if !detail && group.kind == ObjectKind::Fill {
        return Ok(GroupMarks { owner: group.object, kind: group.kind, callout, marks, roles: Vec::new(), points: 0 });
    }
    for item in &group.items {
        match item {
            Item::Stroke { path, closed, width_mm, pattern } => {
                let points = flatten(path, tol, budget)?;
                match pattern {
                    Some(dashes) => {
                        let ordinary = dashed(&points, *closed, &dashes.under_round_caps(*width_mm), budget)?;
                        if ordinary.is_empty() {
                            continue;
                        }
                        let bounds = bounds_of(&points);
                        let stroke = DashedStroke {
                            points,
                            closed: *closed,
                            pattern: dashes.clone(),
                            ordinary: ordinary.into_iter().map(DashRun::new).collect(),
                            scaled: RefCell::new(None),
                        };
                        marks.push(Mark::Dashed { stroke, width_mm: *width_mm, bounds });
                    }
                    None => marks.push(line(points, *closed, *width_mm)),
                }
            }
            Item::Fill { region } => marks.extend(fill(&region.loops().cloned().collect::<Vec<_>>(), tol, budget)?),
            Item::Text(run) => {
                if !detail {
                    continue;
                }
                let Some(font) = prepared.font(run) else { continue };
                // A glyph at a time: one run's slabs across every glyph would be far more triangles.
                for glyph in &run.glyphs {
                    let one = TextRun {
                        font: run.font,
                        scale: run.scale,
                        origin: run.origin,
                        angle: run.angle,
                        slant: run.slant,
                        glyphs: vec![*glyph],
                        text: String::new(),
                        clusters: Vec::new(),
                        rtl: run.rtl,
                    };
                    let loops: Vec<Loop2> = one.outlines(font).collect();
                    marks.extend(fill(&loops, tol, budget)?);
                }
            }
            Item::Picture(picture) => {
                // Its own clip, a detail view's window, takes its object's place, as in the writers.
                let clip = picture.clip.or(clip);
                let within = if group.kind == ObjectKind::View {
                    clip.map(|clip| clip.bounds())
                } else {
                    Some(clip.map_or(sheet, |clip| sheet.intersection(&clip.bounds())))
                };
                marks.push(Mark::Picture { source: picture.source, rect: picture.rect, opacity: picture.opacity, clip, within });
            }
        }
        roles.resize(marks.len(), line_role(group.kind, item.into()));
    }
    Ok(GroupMarks { owner: group.object, kind: group.kind, callout, marks, roles, points: before - *budget })
}

fn bounds_of(points: &[Vec2]) -> Aabb2 {
    let mut b = Aabb2::EMPTY;
    for p in points {
        b.add(*p);
    }
    b
}

fn line(points: Vec<Vec2>, closed: bool, width_mm: f64) -> Mark {
    let bounds = bounds_of(&points);
    Mark::Line { points, closed, width_mm, bounds }
}

/// `path`'s pieces as one polyline within `tol`, its points taken from `budget`.
fn flatten(path: &[Seg2], tol: f64, budget: &mut usize) -> Result<Vec<Vec2>, Fault> {
    let mut points: Vec<Vec2> = Vec::new();
    for seg in path {
        let piece = seg.polyline(tol);
        *budget = budget.checked_sub(piece.len()).ok_or(Fault::TooMany)?;
        // Each piece starts where the one before ends.
        let skip = usize::from(points.last().is_some_and(|last| piece.first().is_some_and(|first| last.dist(*first) <= 1e-9)));
        points.extend(piece.into_iter().skip(skip));
    }
    Ok(points)
}

/// The dashes of a line through `points` with pattern `dashes`, along its whole length (round a
/// closed one), in paper millimetres.
fn dashed(points: &[Vec2], closed: bool, dashes: &Dashes, budget: &mut usize) -> Result<Vec<Vec<Vec2>>, Fault> {
    // A dash may be 0 long: a dot under round caps.
    let lengths: Vec<f64> = dashes.lengths_mm.iter().copied().filter(|l| l.is_finite() && *l >= 0.0).collect();
    let period: f64 = lengths.iter().sum();
    if lengths.len() < 2 || period <= 0.0 {
        return Ok(vec![points.to_vec()]);
    }
    let mut path = points.to_vec();
    if closed && let Some(first) = points.first() {
        path.push(*first);
    }
    // Where in the pattern the line starts: on a dot when the phase ends exactly at one, as the
    // writers start.
    let mut into = dashes.phase_mm.rem_euclid(period);
    let mut index = 0usize;
    while let Some(l) = lengths.get(index)
        && (into > *l || (into == *l && *l > 0.0))
    {
        into -= l;
        index = (index + 1) % lengths.len();
    }
    let mut left = lengths.get(index).copied().unwrap_or(period) - into;
    let mut out: Vec<Vec<Vec2>> = Vec::new();
    let mut current: Vec<Vec2> = path.first().filter(|_| index.is_multiple_of(2)).map(|p| vec![*p]).unwrap_or_default();
    for pair in path.windows(2) {
        let [a, b] = pair else { continue };
        let mut from = *a;
        let mut span = a.dist(*b);
        while span > left {
            let at = from + (*b - from) * (left / span);
            if index.is_multiple_of(2) {
                current.push(at);
                *budget = budget.checked_sub(current.len()).ok_or(Fault::TooMany)?;
                out.push(std::mem::take(&mut current));
            } else {
                current = vec![at];
            }
            span -= left;
            from = at;
            index = (index + 1) % lengths.len();
            left = lengths.get(index).copied().unwrap_or(period);
        }
        left -= span;
        if index.is_multiple_of(2) {
            current.push(*b);
        }
    }
    if current.len() > 1 {
        *budget = budget.checked_sub(current.len()).ok_or(Fault::TooMany)?;
        out.push(current);
    }
    Ok(out)
}

#[cfg(test)]
thread_local! {
    static FILL_TESSELLATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A filled region of `loops` (even-odd), triangulated within `tol`; none for no loops.
fn fill(loops: &[Loop2], tol: f64, budget: &mut usize) -> Result<Option<Mark>, Fault> {
    let mut each = loops.iter().cloned();
    let Some(outer) = each.next() else { return Ok(None) };
    let region = Region2 { outer, holes: each.collect() };
    let outlines = loops.iter().map(|l| flatten(&l.segs, tol, budget)).collect::<Result<Vec<_>, _>>()?;
    #[cfg(test)]
    FILL_TESSELLATIONS.update(|count| count + 1);
    let triangles = region.triangulate(tol);
    *budget = budget.checked_sub(triangles.len().saturating_mul(3)).ok_or(Fault::TooMany)?;
    let mut bounds = Aabb2::EMPTY;
    for outline in &outlines {
        bounds = bounds.union(&bounds_of(outline));
    }
    Ok(Some(Mark::Fill { triangles, outlines, bounds }))
}

#[cfg(test)]
#[path = "drawing_sheet_page_tests.rs"]
mod tests;
