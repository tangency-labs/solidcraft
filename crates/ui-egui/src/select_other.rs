//! Select Other: everything under the cursor, for picking what lies under something else (two
//! lines drawn on top of each other, coincident points, an edge in front of a face, overlapping
//! bodies).
//!
//! - Holding the left button still (or a finger, on touch screens) for [`HOLD_SECS`], or the
//!   viewport menu's "Select Other…", opens a list at the cursor of every pickable thing there:
//!   what the ray under the pointer passes through, and the points and curves a click there could
//!   pick, never what only lies nearby. By default that includes hidden geometry, without changing
//!   its visibility; the `select_other_hidden` preference restores the visible-only list. It is
//!   in the selection filter's and the open dialog's terms, front to back like layers: sketch
//!   points and curves first (drawn over the model), then what belongs to a body, one body at a
//!   time and the nearest body first (its vertices, edges, face, then the body itself), then
//!   profiles, planes and axes. On a dense mesh (a modelled thread, an imported mesh) thousands
//!   of facets can share one cursor, so at most [`MAX_PER_KIND`] rows are kept per kind, nearest
//!   first, and the list reports how many things there were in all.
//! - When everything listed belongs to one component, the list is plain. Only when the things
//!   under the pointer span components does it group them like the Browser, with category chips
//!   when there is more than one kind.
//! - Hovering a row lights its entity up in the viewport; clicking it selects it (Shift/Ctrl add,
//!   as clicks do, held then or at the click or press that opened the list) or, with a dialog
//!   open, gives it to the dialog's active selection input.
//!   Esc or a click elsewhere closes the list.
//! - Clicking again on the same spot with nothing changed selects the next thing in that list
//!   (click cycling). The second click of a double-click keeps its own actions.
//! - A pen or a finger held still for [`HOLD_SECS`] opens the list when it lifts, not while it
//!   is down: moved on after the hold, it draws a selection box from where it was held instead.
//!   A pen does this in a tool too, where its plain drags draw; lifted still there, it clicks
//!   for the tool, since the list doesn't open over a tool.
//!   A pen whose Hold has a job on the Pen & Touch page does that job instead of the box when it
//!   moves on (`pen_buttons::hold_moved`).
//!
//! - On a drawing sheet the sheet menu's "Select Other…" opens the same list, of the objects and
//!   automatic centre marks and lines under the right-click ([`OnSheet`]): what a click there
//!   selects first, then what lies beneath it. Holding still opens nothing there.
//!
//! The control channel's `ui.selectOther` opens, describes and picks from the list.

use crate::ui_kit::BackingTooltipExt as _;
use crate::ui_kit::{Container, Surface};
use egui::{Align2, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::sketch::CurveKind;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};

use crate::SolveApp;
use crate::drawing_sheet_page::{Listed, Under};
use crate::tool_modifiers::Held;
use crate::viewport::{Hit, Proj};
use solidcraft_theme::Tokens;

/// How long the left button stays down, without moving, before the list opens.
pub const HOLD_SECS: f64 = 0.5;
/// How far (screen points) a pen or a finger may drift and still be held still, before and after
/// [`HOLD_SECS`]: wider than a mouse's click distance, since people find the hold hard to keep
/// (a hand drifts, and a box that starts by accident loses the list).
const TOUCH_HOLD_SLOP: f32 = 12.0;
/// How far (screen points) a repeat click may be from the last one and still cycle.
const CYCLE_SLOP: f32 = 4.0;
/// Indentation per nesting level in the tree view.
const INDENT_STEP: f32 = 14.0;
/// Popup width when category filter chips or tree nesting are shown.
const WIDE_LIST_W: f32 = 280.0;
/// Maximum component parent-chain depth walked when resolving hierarchy (guards against cycles).
const MAX_COMPONENT_DEPTH: usize = 64;
/// The most rows kept per kind of thing (vertices, edges, faces, …). The list exists to tell a
/// handful of overlapping things apart; nearest first, farther ones of the same kind are dropped
/// so it stays readable and bounded.
pub(crate) const MAX_PER_KIND: usize = 20;

/// High-level filter category for Select Other rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Sketch,
    Faces,
    Edges,
    Vertices,
    Bodies,
    Construction,
}

impl Category {
    /// Display order of category filter chips.
    pub const ALL: [Category; 6] = [Category::Sketch, Category::Faces, Category::Edges, Category::Vertices, Category::Bodies, Category::Construction];

    pub fn of(sel: &Sel) -> Category {
        match sel {
            Sel::SketchPoint { .. }
            | Sel::SketchMidpoint { .. }
            | Sel::ExternalSketchPoint { .. }
            | Sel::PlacedSketchPoint { .. }
            | Sel::SketchCurve { .. }
            | Sel::ExternalSketchCurve { .. }
            | Sel::SketchConstraint { .. }
            | Sel::SketchPattern { .. }
            | Sel::Profile { .. } => Category::Sketch,
            Sel::Face { .. } | Sel::CutFace { .. } | Sel::Feature { .. } => Category::Faces,
            Sel::Edge { .. } | Sel::CutEdge { .. } => Category::Edges,
            Sel::Vertex { .. } | Sel::CutVertex { .. } | Sel::PointCloudPoint { .. } => Category::Vertices,
            Sel::Body { .. } | Sel::Occurrence { .. } => Category::Bodies,
            Sel::Plane { .. } | Sel::Axis { .. } | Sel::ConstructionPoint { .. } | Sel::Drawing { .. } | Sel::JointOrigin { .. } => {
                Category::Construction
            }
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Category::Sketch => "sketch",
            Category::Faces => "faces",
            Category::Edges => "edges",
            Category::Vertices => "vertices",
            Category::Bodies => "bodies",
            Category::Construction => "construction",
        }
    }

    pub fn from_key(s: &str) -> Option<Category> {
        match s.to_ascii_lowercase().as_str() {
            "sketch" => Some(Category::Sketch),
            "faces" | "face" => Some(Category::Faces),
            "edges" | "edge" => Some(Category::Edges),
            "vertices" | "vertex" => Some(Category::Vertices),
            "bodies" | "body" => Some(Category::Bodies),
            "construction" => Some(Category::Construction),
            _ => None,
        }
    }

    pub fn tr_key(self) -> &'static str {
        match self {
            Category::Sketch => "ui.select_other.cat_sketch",
            Category::Faces => "ui.select_other.cat_faces",
            Category::Edges => "ui.select_other.cat_edges",
            Category::Vertices => "ui.select_other.cat_vertices",
            Category::Bodies => "ui.select_other.cat_bodies",
            Category::Construction => "ui.select_other.cat_construction",
        }
    }
}

/// What kind of container a tree segment represents.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GroupKind {
    Occurrence,
    Component,
    Body,
    Sketch,
}

/// One ancestor node in the Browser hierarchy above a Select Other row.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct GroupSeg {
    /// Stable key for collapse/expand state (e.g. `"occ:1/2"`, `"comp:3"`, `"body:Body1"`, `"sketch:4"`).
    pub key: String,
    /// Human-readable container name.
    pub name: String,
    /// Kit icon name (`"component"`, `"body"`, `"sketch"`).
    pub icon: &'static str,
    /// Container kind.
    pub kind: GroupKind,
    /// Occurrence path when `kind == GroupKind::Occurrence` (selectable directly from the tree).
    pub path: Option<Vec<u64>>,
}

/// One row of the list.
#[derive(Clone, Debug)]
pub struct Row {
    pub hit: Hit,
    pub sel: Sel,
    pub label: String,
    /// Concise leaf label used when nested under its parent body or sketch.
    pub short_label: String,
    pub icon: &'static str,
    pub category: Category,
    /// Ancestor chain from outermost (occurrence/component) to innermost (body/sketch).
    pub hierarchy: Vec<GroupSeg>,
}

/// The rows of a list opened on a drawing sheet.
#[derive(Clone, Debug)]
pub(crate) struct OnSheet {
    /// The sheet it was opened on: it closes when another one shows.
    sheet: u64,
    pub(crate) rows: Vec<Listed>,
}

/// The open list.
#[derive(Clone, Debug)]
pub struct Popup {
    pub at: Pos2,
    /// What is listed in the model view.
    pub rows: Vec<Row>,
    /// What is listed on a drawing sheet instead.
    pub(crate) sheet: Option<OnSheet>,
    /// How many things were under the cursor in all (the rows are capped per kind).
    pub total: usize,
    /// The row under the pointer (lit in the viewport).
    pub hovered: Option<usize>,
    /// The component occurrence group row under the pointer (lit in the viewport).
    pub hovered_occurrence: Option<Vec<u64>>,
    /// Active category filter (`None` = All).
    pub filter: Option<Category>,
    /// Collapsed group keys (`GroupSeg::key`).
    pub collapsed: HashSet<String>,
    /// The model and dialog it was made for: it closes when they change.
    revision: u64,
    dialog: bool,
    include_hidden: bool,
    /// The keys held at the press or click that opened it.
    held: Held,
}

/// What made a press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    Mouse,
    Finger,
    Pen,
}

impl By {
    /// A pen as the platform names it (`input_sources`, the web app), or a finger egui has touches
    /// for; anything else is a mouse.
    fn of(app: &SolveApp, ctx: &egui::Context) -> By {
        use crate::input_sources::Source;
        match app.pointers.latest() {
            Some((Source::Pen | Source::Eraser, _)) => By::Pen,
            Some((Source::Touch, _)) => By::Finger,
            _ if ctx.input(|i| i.any_touches()) => By::Finger,
            _ => By::Mouse,
        }
    }
}

/// The tool or dialog that owned a hold when it armed.
#[derive(Clone, Copy, PartialEq, Eq)]
struct HoldContext {
    tool: Option<&'static str>,
    dialog_open: bool,
    dialog_command: Option<&'static str>,
}

impl HoldContext {
    fn of(app: &SolveApp) -> Self {
        Self {
            tool: app.tool.as_ref().map(|tool| tool.cmd),
            dialog_open: app.dialog.is_some(),
            dialog_command: app.dialog.as_ref().and_then(crate::dialogs::Dialog::command),
        }
    }
}

/// A running tool that picks sketch geometry (Dimension, the constraints): holding still lists
/// what is stacked there for it too (#28159).
fn tool_picks(app: &SolveApp) -> bool {
    app.tool.as_ref().is_some_and(crate::tools::is_constraint_pick_tool)
}

/// What such a tool can take from the list: the sketch's own points and curves, and the axes,
/// less what its command refuses (Parallel takes no point).
fn for_tool(app: &SolveApp, hit: &Hit) -> bool {
    let own = match hit {
        Hit::SketchPoint { sketch, .. } | Hit::SketchCurve { sketch, .. } => Some(*sketch) == app.session.active_sketch,
        Hit::Axis { .. } => true,
        _ => false,
    };
    own && app.tool.as_ref().is_some_and(|tool| !crate::tools::curve_operands(tool.cmd, vec![hit.clone()]).is_empty())
}

/// The last plain click, for cycling.
#[derive(Clone, Debug)]
struct Cycle {
    at: Pos2,
    chosen: Sel,
    selection: Vec<Sel>,
    key: u64,
}

#[derive(Default)]
pub struct State {
    pub popup: Option<Popup>,
    /// A left press that may become a hold: where, when, with which keys and whether a pen or a
    /// finger made it.
    hold: Option<(Pos2, f64, Held, By)>,
    /// A pen or a finger held still: where and with which keys. Lifted still, it opens the list
    /// there; moved on, it box-selects (`area`). Its input class and tool or dialog stay with it.
    armed: Option<(Pos2, Held, By, HoldContext)>,
    /// The armed press moved on: the viewport draws a selection box from it.
    area: bool,
    /// Keep the filter available through the release frame, after `area` is cleared.
    area_chips: bool,
    chip_rects: Vec<(AreaFilter, Rect)>,
    chip_touch: Option<(egui::TouchDeviceId, egui::TouchId, Option<AreaFilter>, egui::InputState)>,
    /// The current press belongs to Select Other (it opened or closed the list): the viewport
    /// doesn't also click, drag or box-select with it.
    held: bool,
    /// A spline insertion consumed this pen or finger press until it lifts.
    held_spline_point: bool,
    cycle: Option<Cycle>,
    /// The row being given to a picking tool: the only thing under its click.
    pub(crate) forced: Option<Hit>,
}

/// The held box uses the toolbar's modes and category switches, with no separate picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AreaFilter {
    All,
    Bodies,
    Faces,
    Edges,
}

impl AreaFilter {
    fn active(self, app: &SolveApp) -> bool {
        let mode = crate::selection_mode::picks(app);
        let on = |id: &str| !app.ui.pick_off.iter().any(|x| x == id);
        match self {
            Self::All => mode == solidcraft_engine::PickMode::Faces && app.ui.pick_off.is_empty(),
            Self::Bodies => mode.whole(),
            Self::Faces => mode == solidcraft_engine::PickMode::Faces && on("faces") && !on("edges"),
            Self::Edges => mode == solidcraft_engine::PickMode::Faces && !on("faces") && on("edges"),
        }
    }

    fn apply(self, app: &mut SolveApp) {
        crate::selection_mode::set(app, if self == Self::Bodies { solidcraft_engine::PickMode::Bodies } else { solidcraft_engine::PickMode::Faces });
        for id in
            crate::selection_mode::SOLID_FILTERS.iter().map(|(id, _)| *id).chain(crate::selection_mode::SKETCH_FILTERS.iter().map(|(id, ..)| *id))
        {
            let enabled = self == Self::All || self == Self::Faces && id == "faces" || self == Self::Edges && id == "edges";
            let off = app.ui.pick_off.iter().any(|x| x == id);
            if enabled == off {
                crate::selection_mode::toggle_filter(app, id);
            }
        }
    }
}

/// The existing box picker accepts the same categories as a dialog's selection input.
/// A mouse marquee keeps its established whole-body behaviour.
pub(crate) fn area_accept(app: &SolveApp) -> Option<crate::selection::Accept> {
    if !app.viewport.select_other.area_chips {
        return None;
    }
    use crate::selection::{BODIES, EDGES, FACES, PROFILES};
    let on = |id: &str| !app.ui.pick_off.iter().any(|x| x == id);
    Some(if crate::selection_mode::picks(app) == solidcraft_engine::PickMode::Sketch {
        if on("sketch") { PROFILES } else { 0 }
    } else if crate::selection_mode::picks(app).whole() {
        BODIES
    } else if !on("faces") && on("edges") {
        EDGES
    } else if on("faces") && !on("edges") {
        FACES
    } else {
        let accepted = app.dialog.as_ref().and_then(|d| d.active_input()).map_or(BODIES | PROFILES, |input| input.accept);
        let mut mask = if on("faces") || on("edges") { accepted } else { accepted & PROFILES };
        if !on("sketch") {
            mask &= !PROFILES;
        }
        mask
    })
}

/// No lift follows a lost contact. A new touch must be able to own the next chip.
pub(crate) fn cancel_area_chip_touch(app: &mut SolveApp, raw: &mut egui::RawInput) {
    area_chip_input_for_frame(app, raw, true);
    app.viewport.select_other.chip_touch = None;
}

/// Reserve a contact that starts on a chip before Pencil mode or camera navigation sees it.
/// Only a lift on the same chip counts; a slide or cancellation leaves the filter alone.
pub(crate) fn area_chip_input(app: &mut SolveApp, raw: &mut egui::RawInput) {
    area_chip_input_for_frame(app, raw, false);
}

fn area_chip_input_for_frame(app: &mut SolveApp, raw: &mut egui::RawInput, lost: bool) {
    if !app.viewport.select_other.area_chips && app.viewport.select_other.chip_touch.is_none() {
        return;
    }
    let mut picked = None;
    let mut pointer_positions = Vec::new();
    let time = raw.time;
    let mut lost_contacts: Vec<_> = app.viewport.select_other.chip_touch.iter().map(|(device, id, _, _)| (*device, *id)).collect();
    raw.events.retain(|event| {
        let egui::Event::Touch { device_id, id, phase, pos, .. } = event else { return true };
        let s = &mut app.viewport.select_other;
        if lost {
            let contact = (*device_id, *id);
            if *phase == egui::TouchPhase::Start && s.area_chips && s.chip_rects.iter().any(|(_, r)| r.contains(*pos)) {
                lost_contacts.push(contact);
            }
            if lost_contacts.contains(&contact) {
                pointer_positions.push(*pos);
                return false;
            }
            return true;
        }
        if *phase == egui::TouchPhase::Start
            && s.area_chips
            && s.chip_touch.is_none()
            && let Some((filter, _)) = s.chip_rects.iter().find(|(_, r)| r.contains(*pos))
        {
            s.chip_touch = Some((*device_id, *id, Some(*filter), egui::InputState::default()));
        }
        let Some((device, contact, filter, input)) = s.chip_touch.as_mut() else { return true };
        if (*device, *contact) != (*device_id, *id) {
            return true;
        }
        let mut events = vec![egui::Event::PointerMoved(*pos)];
        if matches!(phase, egui::TouchPhase::Start | egui::TouchPhase::End) {
            events.push(egui::Event::PointerButton {
                pos: *pos,
                button: egui::PointerButton::Primary,
                pressed: *phase == egui::TouchPhase::Start,
                modifiers: Default::default(),
            });
        }
        // Let egui judge this secondary contact independently of the first finger's drag.
        // Preserve the hold gesture's generous click allowance for direct input.
        *input = std::mem::take(input).begin_pass(
            egui::RawInput { time, events, ..Default::default() },
            false,
            1.0,
            egui::InputOptions { max_click_dist: TOUCH_HOLD_SLOP, ..Default::default() },
        );
        pointer_positions.push(*pos);
        if *phase == egui::TouchPhase::End
            && s.area_chips
            && let Some(filter) = *filter
            && input.pointer.could_any_button_be_click()
            && !input.pointer.is_decidedly_dragging()
            && s.chip_rects.iter().any(|(f, r)| *f == filter && r.contains(*pos))
        {
            picked = Some(filter);
        }
        if matches!(phase, egui::TouchPhase::End | egui::TouchPhase::Cancel) {
            s.chip_touch = None;
        }
        false
    });
    // Some backends also promote the second contact to pointer events. Keep the first
    // contact's motion and release, which are outside these chip contact positions.
    raw.events.retain(|e| match e {
        egui::Event::PointerMoved(pos) | egui::Event::PointerButton { pos, .. } => {
            !pointer_positions.iter().any(|at| Rect::from_center_size(*at, vec2(2.0, 2.0)).contains(*pos))
        }
        egui::Event::PointerGone => pointer_positions.is_empty(),
        _ => true,
    });
    if let Some(filter) = picked {
        filter.apply(app);
    }
}

pub(crate) fn show_area_chips(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(bx) = app.viewport.boxsel.as_ref().filter(|_| app.viewport.select_other.area_chips) else {
        app.viewport.select_other.area_chips = false;
        app.viewport.select_other.chip_rects.clear();
        if let Some((_, _, filter, _)) = &mut app.viewport.select_other.chip_touch {
            *filter = None;
        }
        return;
    };
    let t = Tokens::get();
    let size = vec2(320.0, 60.0);
    let origin = app.viewport.select_other.armed.map_or(bx.rect.left_top(), |(p, _, _, _)| p);
    let at = crate::context_menu::place(origin, vec2(0.0, 8.0), size, ctx.content_rect());
    let mut rects = Vec::new();
    Container::new(ctx, Surface::Popup).area(egui::Id::unique("held_box_filters")).fixed_pos(at).constrain(true).order(egui::Order::Foreground).show(
        ctx,
        |ui| {
            ui.horizontal(|ui| {
                for (filter, text) in [
                    (AreaFilter::All, tr!(app, "ui.area_filter_all")),
                    (AreaFilter::Bodies, tr!(app, "ui.area_filter_bodies")),
                    (AreaFilter::Faces, tr!(app, "ui.area_filter_faces")),
                    (AreaFilter::Edges, tr!(app, "ui.area_filter_edges")),
                ] {
                    let (r, _) = ui.allocate_exact_size(vec2(68.0, 44.0), Sense::hover());
                    let active = filter.active(app);
                    ui.painter().rect(
                        r,
                        t.radius_sm,
                        if active { t.accent_soft } else { t.panel_header },
                        Stroke::new(1.0, t.border),
                        StrokeKind::Inside,
                    );
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, text, FontId::proportional(t.font_panel), t.text);
                    crate::scenario::publish_handle(&format!("area_filter:{filter:?}"), r.center());
                    rects.push((filter, r));
                }
            });
        },
    );
    app.viewport.select_other.chip_rects = rects;
}

// ---------------------------------------------------------------------------------------------
// What is under the cursor
// ---------------------------------------------------------------------------------------------

/// Every pickable thing under `pos`, front to back (the sketch being edited first): see
/// [`order`].
pub fn rows(app: &SolveApp, proj: &Proj, pos: Pos2) -> Vec<Row> {
    rows_capped(app, proj, pos, app.preferences.select_other_hidden).0
}

/// [`rows`], with how many things were under the cursor in all.
fn rows_capped(app: &SolveApp, proj: &Proj, pos: Pos2, through: bool) -> (Vec<Row>, usize) {
    let mut hits = crate::viewport::pick_rows(app, proj, pos, through);
    // a weld's bead is no body of the design: no face, edge or body of it can be selected
    hits.retain(|hit| match hit {
        Hit::Face { body, .. } | Hit::Edge { body, .. } | Hit::Vertex { body, .. } => app.session.weld_of_body(body).is_none(),
        _ => true,
    });
    let mut found = crate::viewport::candidates(app, &hits);
    let section =
        app.dialog.as_ref().is_some_and(|d| crate::dialogs::section_box::by_plane(&d.kind) && crate::dialogs::section::takes_picks(&app.session, d));
    if section {
        // A partly cut rim's centre can lie in the half the section removes.
        let cut = crate::viewport::section_planes(app);
        let kept = |sel: &Sel| !matches!(sel, Sel::Vertex { point, .. } if !crate::view_pick::section_keeps(&cut, *point));
        found.extend(hits.iter().flat_map(|hit| crate::dialogs::section::alternatives(&app.session, hit)).filter(|(_, sel)| kept(sel)));
    }
    let dialog = app.dialog.as_ref().is_some_and(|d| d.wants_picks());
    // A body behind each face (a whole-object selection mode already turns faces into objects).
    if !dialog && crate::selection_mode::picks(app) == solidcraft_engine::PickMode::Faces {
        for h in &hits {
            if let Hit::Face { body, .. } = h {
                found.push((h.clone(), Sel::Body { name: body.clone() }));
            }
        }
    }
    // A face place a sketch point snapped (a Single hole's) is its own row: beside the face as
    // picked, and beside other points on that face.
    let snapped = |h: &Hit| matches!(h, Hit::SketchPoint { .. });
    let mut out: Vec<(Hit, Sel)> = Vec::new();
    for (h, s) in found {
        if !out.iter().any(|(hx, x)| if snapped(hx) || snapped(&h) { *x == s } else { crate::selection::same_item(x, &s) }) {
            out.push((h, s));
        }
    }
    let sketching = app.session.active_sketch.is_some();
    let mut out = order(app, proj, pos, out, sketching);
    // Before counting and capping, so `total` is of what the tool can take.
    if tool_picks(app) {
        out.retain(|(h, _)| for_tool(app, h));
    }
    let total = out.len();
    // Nearest first within a kind, so capping drops the farther ones.
    let mut per_kind: std::collections::HashMap<u8, usize> = std::collections::HashMap::new();
    let rows: Vec<Row> = out
        .into_iter()
        .filter(|(h, s)| {
            let n = per_kind.entry(rank(&shown_as(h, s), sketching).1).or_default();
            if *n >= MAX_PER_KIND {
                return false;
            }
            *n += 1;
            true
        })
        .map(|(hit, sel)| {
            let shown = shown_as(&hit, &sel);
            let description = if section {
                crate::dialogs::section::point_label(app, &hit, &sel).or_else(|| {
                    matches!(crate::dialogs::section::reference(&app.session, &sel), Some(crate::dialogs::section::Reference::Axis(_)))
                        .then(|| tr!("section.refs_axis"))
                })
            } else {
                None
            };
            let (label, short_label) = match (description, &shown) {
                (Some(text), Sel::Vertex { body, point }) => {
                    (crate::dialogs::section::point_text(body, *point, text), crate::dialogs::section::point_text("", *point, text))
                }
                (Some(text), _) => (format!("{text} · {}", label(app, &shown)), format!("{text} · {}", short_label(app, &shown))),
                _ => (label(app, &shown), short_label(app, &shown)),
            };
            let category = Category::of(&shown);
            let hierarchy = hierarchy_for(app, &shown);
            Row { icon: icon(app, &shown), hit, sel, label, short_label, category, hierarchy }
        })
        .collect();
    (rows, total)
}

/// The list's order, front to back like layers (#5345). Sketch points and curves come first
/// (drawn over the model, the sketch being edited before the rest), then each body's things
/// together, bodies by their nearest hit along the pick ray; within a body by kind (vertices,
/// edges, its face, the body), each kind keeping the pick's nearest-first order. Profiles,
/// planes and axes follow. The sort is stable.
fn order(app: &SolveApp, proj: &Proj, pos: Pos2, found: Vec<(Hit, Sel)>, sketching: bool) -> Vec<(Hit, Sel)> {
    let (o, d) = proj.ray(pos);
    let st = crate::open_meshing::shown_world(app);
    let index: std::collections::HashMap<&str, usize> = st.bodies.iter().enumerate().map(|(i, b)| (b.name.as_str(), i)).collect();
    let mut nearest: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
    for (h, _) in &found {
        if let (Some(body), Some(t)) = (body_of(h), hit_depth(&st, &index, o, d, h)) {
            let e = nearest.entry(body.to_string()).or_insert(t);
            *e = e.min(t);
        }
    }
    let mut keyed: Vec<((u8, u8, f64, u8), (Hit, Sel))> = found
        .into_iter()
        .map(|(h, s)| {
            let (own, kind) = rank(&shown_as(&h, &s), sketching);
            let key = match body_of(&h) {
                Some(body) => (own, 1, nearest.get(body).copied().unwrap_or(f64::INFINITY), kind),
                None => (own, if kind <= 3 { 0 } else { 2 }, 0.0, kind),
            };
            (key, (h, s))
        })
        .collect();
    keyed.sort_by(|(a, _), (b, _)| (a.0, a.1).cmp(&(b.0, b.1)).then(a.2.total_cmp(&b.2)).then(a.3.cmp(&b.3)));
    keyed.into_iter().map(|(_, x)| x).collect()
}

/// The body a hit lies on (the origin point, a vertex of no body, has none).
pub(crate) fn body_of(h: &Hit) -> Option<&str> {
    match h {
        Hit::Vertex { body, .. } | Hit::Edge { body, .. } | Hit::Face { body, .. } if !body.is_empty() => Some(body),
        Hit::CutFace { body, .. } | Hit::CutEdge { body, .. } | Hit::CutVertex { body, .. } => Some(body),
        _ => None,
    }
}

/// How far along the pick ray (`o`, `d`) a body's hit lies: a face's or vertex's point, or an
/// edge's point nearest the ray (its middle can lie much deeper or nearer).
fn hit_depth(
    st: &solidcraft_engine::doc::ModelState,
    index: &std::collections::HashMap<&str, usize>,
    o: cad_values::Vec3,
    d: cad_values::Vec3,
    h: &Hit,
) -> Option<f64> {
    let along = |p: cad_values::Vec3| Some((p - o).dot(d)).filter(|t| t.is_finite());
    match h {
        Hit::Vertex { point, .. } | Hit::Face { point, .. } => along(*point),
        Hit::CutFace { point, .. } | Hit::CutEdge { point, .. } | Hit::CutVertex { point, .. } => along(*point),
        Hit::Edge { body, index: ei, mid, .. } => {
            let under = index.get(body.as_str()).and_then(|i| st.bodies.get(*i)).and_then(|b| {
                let (m, place) = b.mesh_in_place();
                let at = |p: cad_values::Vec3| solidcraft_engine::doc::apply_point(&place, p);
                let dd = d.dot(d);
                m.edges
                    .get(*ei)?
                    .windows(2)
                    .map(|w| crate::viewport::ray_segment_closest(o, d, at(w[0]), at(w[1])))
                    .map(|q| {
                        let t = (q - o).dot(d);
                        // Squared distance from the ray, to take the segment under the cursor.
                        ((q - o).dot(q - o) - t * t / dd, t)
                    })
                    .filter(|(off, t)| off.is_finite() && t.is_finite())
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(_, t)| t)
            });
            under.or_else(|| along(*mid))
        }
        _ => None,
    }
}

/// What a row shows itself as: a face place a sketch point snapped is that point (ranked, capped
/// and named with the points).
fn shown_as(hit: &Hit, sel: &Sel) -> Sel {
    match (hit, sel) {
        (Hit::SketchPoint { sketch, id, .. }, Sel::Face { .. }) => Sel::ExternalSketchPoint { sketch: *sketch, id: id.clone() },
        _ => sel.clone(),
    }
}

/// Sort key: in a sketch its own points and curves come first; then by kind.
fn rank(s: &Sel, sketching: bool) -> (u8, u8) {
    let kind = match s {
        Sel::SketchPoint { .. } | Sel::SketchMidpoint { .. } | Sel::ExternalSketchPoint { .. } | Sel::PlacedSketchPoint { .. } => 0,
        Sel::SketchCurve { .. } | Sel::ExternalSketchCurve { .. } => 1,
        Sel::SketchConstraint { .. } | Sel::SketchPattern { .. } => 2,
        Sel::Vertex { .. } | Sel::CutVertex { .. } | Sel::ConstructionPoint { .. } | Sel::PointCloudPoint { .. } | Sel::JointOrigin { .. } => 3,
        Sel::Edge { .. } | Sel::CutEdge { .. } => 4,
        Sel::Face { .. } | Sel::CutFace { .. } | Sel::Feature { .. } => 5,
        Sel::Body { .. } | Sel::Occurrence { .. } => 6,
        Sel::Profile { .. } => 7,
        Sel::Plane { .. } => 8,
        Sel::Axis { .. } => 9,
        Sel::Drawing { .. } => 10,
    };
    let own = matches!(s, Sel::SketchPoint { .. } | Sel::SketchMidpoint { .. } | Sel::SketchCurve { .. });
    (if sketching && !own { 1 } else { 0 }, kind)
}

/// The number at the end of an id (`l3` → 3).
fn id_number(id: &str) -> Option<u64> {
    let digits: String = id.chars().rev().take_while(char::is_ascii_digit).collect::<Vec<_>>().into_iter().rev().collect();
    digits.parse().ok()
}

fn curve_kind_name(k: &CurveKind) -> &'static str {
    match k {
        CurveKind::Line { .. } => "Line",
        CurveKind::Circle { .. } => "Circle",
        CurveKind::Arc { .. } => "Arc",
        CurveKind::Ellipse { .. } => "Ellipse",
        CurveKind::Spline { .. } => "Spline",
        CurveKind::Conic { .. } => "Conic",
    }
}

fn sketch_name(app: &SolveApp, sketch: u64) -> String {
    app.session.doc.feature(sketch).map(|f| f.name.clone()).unwrap_or_else(|| format!("Sketch {sketch}"))
}

/// "Line 3" (its kind and number), with what kind of geometry it is when that matters.
pub(crate) fn curve_label(sk: &solidcraft_engine::sketch::Sketch, id: &str) -> String {
    if let Some((i, c)) = sk.curves.iter().enumerate().find(|(_, c)| c.id == id) {
        let kind = curve_kind_name(&c.kind);
        let n = id_number(id).unwrap_or_else(|| sk.curves.iter().take(i + 1).filter(|x| curve_kind_name(&x.kind) == kind).count() as u64);
        let mut s = format!("{kind} {n}");
        if let Some(link) = &c.link {
            let kind = sk.links.iter().find(|l| &l.id == link).map(|l| l.kind);
            s.push_str(if kind == Some(solidcraft_engine::sketch::LinkKind::Intersect) { " (intersected)" } else { " (projected)" });
        } else if c.construction {
            s.push_str(" (construction)");
        }
        return s;
    }
    if sk.wires.iter().any(|w| w.id == id) {
        return format!("3D Curve {}", id_number(id).unwrap_or(0));
    }
    id.to_string()
}

/// "Point (arc 2 centre)": the role it plays in the first curve that uses it.
pub(crate) fn point_label(sk: &solidcraft_engine::sketch::Sketch, id: &str) -> String {
    let Some(pi) = sk.points.iter().position(|p| p.id == id) else { return id.to_string() };
    let role = sk.curves.iter().find_map(|c| {
        let name = format!("{} {}", curve_kind_name(&c.kind).to_lowercase(), id_number(&c.id).unwrap_or(0));
        let (start, end) = if c.reversed { ("end", "start") } else { ("start", "end") };
        let role = match &c.kind {
            CurveKind::Line { a, b } | CurveKind::Arc { a, b, .. } | CurveKind::Conic { a, b, .. } if *a == pi => Some(start.to_string()),
            CurveKind::Line { b, .. } | CurveKind::Arc { b, .. } | CurveKind::Conic { b, .. } if *b == pi => Some(end.to_string()),
            CurveKind::Circle { c, .. } | CurveKind::Arc { c, .. } | CurveKind::Ellipse { c, .. } if *c == pi => Some("centre".to_string()),
            CurveKind::Ellipse { m, .. } if *m == pi => Some("major axis end".to_string()),
            CurveKind::Conic { apex, .. } if *apex == pi => Some("apex".to_string()),
            CurveKind::Spline { pts, .. } => pts.iter().position(|p| *p == pi).map(|k| format!("point {}", k + 1)),
            _ => None,
        }?;
        Some(format!("{name} {role}"))
    });
    let fixed = if sk.point_locked(pi) { ", fixed" } else { "" };
    match role {
        Some(r) => format!("Point ({r}{fixed})"),
        None if fixed.is_empty() => format!("Point {}", id_number(id).unwrap_or(pi as u64 + 1)),
        None => format!("Point {} (fixed)", id_number(id).unwrap_or(pi as u64 + 1)),
    }
}

/// A row's name: "Line 3", "Point (arc 2 centre)", "Edge 4 · Body1", "XY Plane" (an origin plane
/// by the name the preferences give it)…
pub fn label(app: &SolveApp, sel: &Sel) -> String {
    let st = crate::open_meshing::session_world(&app.session);
    let in_sketch =
        |sketch: u64, f: &dyn Fn(&solidcraft_engine::sketch::Sketch) -> String| st.sketch(sketch).map(|ss| f(&ss.sketch)).unwrap_or_default();
    match sel {
        Sel::SketchMidpoint { id } => {
            format!("MID · {}", app.session.active_sketch.map(|s| in_sketch(s, &|sk| curve_label(sk, id))).unwrap_or_else(|| id.clone()))
        }
        Sel::SketchPoint { id } => app.session.active_sketch.map(|s| in_sketch(s, &|sk| point_label(sk, id))).unwrap_or_else(|| id.clone()),
        Sel::SketchCurve { id, .. } => app.session.active_sketch.map(|s| in_sketch(s, &|sk| curve_label(sk, id))).unwrap_or_else(|| id.clone()),
        Sel::ExternalSketchPoint { sketch, id } => format!("{} · {}", in_sketch(*sketch, &|sk| point_label(sk, id)), sketch_name(app, *sketch)),
        // On another copy of its part: that copy's name too.
        Sel::PlacedSketchPoint { sketch, id, path } => {
            let copy = path.last().and_then(|o| app.session.doc.occurrences.iter().find(|x| x.id == *o)).map(|o| o.name.clone()).unwrap_or_default();
            format!("{} · {} · {copy}", in_sketch(*sketch, &|sk| point_label(sk, id)), sketch_name(app, *sketch))
        }
        Sel::ExternalSketchCurve { sketch, id } => format!("{} · {}", in_sketch(*sketch, &|sk| curve_label(sk, id)), sketch_name(app, *sketch)),
        Sel::SketchConstraint { id } => format!("Constraint {id}"),
        Sel::SketchPattern { id } => crate::sketch_pattern_tree::active_label(&app.session, id),
        Sel::Vertex { body, .. } => format!("Vertex · {body}"),
        Sel::PointCloudPoint { cloud, index, .. } => {
            let name = app.session.doc.point_clouds.iter().find(|c| c.id == *cloud).map(|c| c.name.as_str()).unwrap_or("Point Cloud");
            format!("Point {index} · {name}")
        }
        Sel::Edge { body, index, .. } => format!("Edge {} · {body}", index + 1),
        Sel::Face { body, index, .. } => format!("Face {} · {body}", solidcraft_engine::doc::face_numbers::number(*index)),
        Sel::CutFace { body, .. } => tr!("cut_face.of_body", body = body),
        Sel::CutEdge { body, .. } => tr!("cut_edge.of_body", body = body),
        Sel::CutVertex { body, .. } => tr!("cut_vertex.of_body", body = body),
        Sel::Body { name } => format!("Body · {name}"),
        Sel::JointOrigin { name } => name.clone(),
        Sel::Occurrence { path } => format!("Occurrence {path:?}"),
        Sel::Drawing { object, .. } => format!("Drawing object {object}"),
        Sel::Feature { id } => app.session.doc.feature(*id).map(|f| f.name.clone()).unwrap_or_else(|| format!("Feature {id}")),
        Sel::Profile { sketch, index } => format!("Profile {} · {}", index + 1, sketch_name(app, *sketch)),
        Sel::Plane { name, .. } if matches!(name.as_str(), "XY" | "XZ" | "YZ") => format!("{} Plane", app.preferences.origin_plane_names.label(name)),
        Sel::Axis { name, .. } if matches!(name.as_str(), "X" | "Y" | "Z") => format!("{name} Axis"),
        Sel::Plane { name, .. } | Sel::Axis { name, .. } | Sel::ConstructionPoint { name, .. } => {
            crate::dialogs::component_origin_label(&app.session, app.preferences.origin_plane_names, name).unwrap_or_else(|| name.clone())
        }
    }
}

fn icon(app: &SolveApp, sel: &Sel) -> &'static str {
    let st = crate::open_meshing::session_world(&app.session);
    let curve = |sketch: Option<u64>, id: &str| {
        let kind = sketch.and_then(|s| st.sketch(s)).and_then(|ss| ss.sketch.curves.iter().find(|c| c.id == id).map(|c| c.kind.clone()));
        match kind {
            Some(CurveKind::Circle { .. }) => "circle",
            Some(CurveKind::Arc { .. }) => "arc_tangent",
            Some(CurveKind::Ellipse { .. }) => "ellipse",
            Some(CurveKind::Spline { .. }) => "spline",
            Some(CurveKind::Conic { .. }) => "conic",
            _ => "line",
        }
    };
    match sel {
        Sel::SketchPoint { .. }
        | Sel::SketchMidpoint { .. }
        | Sel::ExternalSketchPoint { .. }
        | Sel::PlacedSketchPoint { .. }
        | Sel::Vertex { .. }
        | Sel::CutVertex { .. }
        | Sel::ConstructionPoint { .. }
        | Sel::PointCloudPoint { .. } => "point",
        Sel::SketchCurve { id, .. } => curve(app.session.active_sketch, id),
        Sel::ExternalSketchCurve { sketch, id } => curve(Some(*sketch), id),
        Sel::SketchConstraint { .. } => "dimension",
        Sel::SketchPattern { .. } => "sketch_rect_pattern",
        Sel::Edge { .. } | Sel::CutEdge { .. } => "fillet",
        Sel::Face { .. } | Sel::Feature { .. } => "presspull",
        Sel::CutFace { .. } => "section",
        Sel::Body { .. } => "body",
        Sel::JointOrigin { .. } => "joint_origin",
        Sel::Occurrence { .. } | Sel::Drawing { .. } => "component",
        Sel::Profile { .. } => "sketch",
        Sel::Plane { .. } => "plane",
        Sel::Axis { .. } => "axis",
    }
}

/// Concise leaf label used when the row is nested inside its parent body or sketch group.
fn short_label(app: &SolveApp, sel: &Sel) -> String {
    let st = crate::open_meshing::session_world(&app.session);
    let in_sketch =
        |sketch: u64, f: &dyn Fn(&solidcraft_engine::sketch::Sketch) -> String| st.sketch(sketch).map(|ss| f(&ss.sketch)).unwrap_or_default();
    match sel {
        Sel::Vertex { .. } => "Vertex".to_string(),
        Sel::Edge { index, .. } => format!("Edge {}", index + 1),
        Sel::Face { index, .. } => format!("Face {}", solidcraft_engine::doc::face_numbers::number(*index)),
        Sel::CutFace { .. } => tr!("cut_face.name").to_string(),
        Sel::CutEdge { .. } => tr!("cut_edge.name").to_string(),
        Sel::CutVertex { .. } => tr!("cut_vertex.name").to_string(),
        Sel::Body { name } => body_display_name(app, name),
        Sel::ExternalSketchPoint { sketch, id } | Sel::PlacedSketchPoint { sketch, id, .. } => in_sketch(*sketch, &|sk| point_label(sk, id)),
        Sel::ExternalSketchCurve { sketch, id } => in_sketch(*sketch, &|sk| curve_label(sk, id)),
        Sel::Profile { index, .. } => format!("Profile {}", index + 1),
        Sel::Occurrence { path } => path
            .last()
            .and_then(|id| app.session.doc.occurrences.iter().find(|o| o.id == *id))
            .map(|o| o.name.clone())
            .unwrap_or_else(|| format!("Occurrence {path:?}")),
        _ => label(app, sel),
    }
}

/// Display name for a body inside its component/occurrence: uses `source_name` when placed so it
/// does not repeat the occurrence prefix.
fn body_display_name(app: &SolveApp, body_name: &str) -> String {
    let st = crate::open_meshing::session_world(&app.session);
    st.body(body_name).and_then(|b| b.source_name.as_deref()).filter(|s| !s.is_empty()).unwrap_or(body_name).to_string()
}

fn join_path(path: &[u64]) -> String {
    let mut out = String::new();
    for (i, id) in path.iter().enumerate() {
        if i > 0 {
            out.push('/');
        }
        out.push_str(&id.to_string());
    }
    out
}

/// Ancestor segments for an occurrence path (outermost to innermost).
fn occurrence_chain(app: &SolveApp, path: &[u64]) -> Vec<GroupSeg> {
    let mut segs = Vec::with_capacity(path.len());
    for end in 1..=path.len() {
        let prefix = &path[..end];
        let Some(&occ_id) = prefix.last() else { continue };
        let name =
            app.session.doc.occurrences.iter().find(|o| o.id == occ_id).map(|o| o.name.clone()).unwrap_or_else(|| format!("Component {occ_id}"));
        segs.push(GroupSeg {
            key: format!("occ:{}", join_path(prefix)),
            name,
            icon: "component",
            kind: GroupKind::Occurrence,
            path: Some(prefix.to_vec()),
        });
    }
    segs
}

/// Ancestor segments for a non-root component definition (`comp_id != 0`), outermost to innermost.
fn component_chain(app: &SolveApp, comp_id: u64) -> Vec<GroupSeg> {
    if comp_id == 0 {
        return Vec::new();
    }
    let mut chain = Vec::new();
    let mut seen = HashSet::new();
    let mut cur = comp_id;
    while cur != 0 && chain.len() < MAX_COMPONENT_DEPTH && seen.insert(cur) {
        let Some(comp) = app.session.doc.components.iter().find(|c| c.id == cur) else {
            break;
        };
        chain.push(GroupSeg { key: format!("comp:{}", comp.id), name: comp.name.clone(), icon: "component", kind: GroupKind::Component, path: None });
        cur = comp.parent;
    }
    chain.reverse();
    chain
}

/// Ancestor segments for a body by its world name, ending with the body itself.
fn body_hierarchy(app: &SolveApp, body_name: &str) -> Vec<GroupSeg> {
    if body_name.is_empty() {
        return Vec::new();
    }
    let mut segs = if let Some(path) = crate::browser::placed_body_path(app, body_name)
        && !path.is_empty()
    {
        occurrence_chain(app, &path)
    } else {
        let st = crate::open_meshing::session_world(&app.session);
        let comp_id = st.body(body_name).map(|b| app.session.doc.model_body_component(b)).unwrap_or(0);
        component_chain(app, comp_id)
    };
    segs.push(GroupSeg {
        key: format!("body:{body_name}"),
        name: body_display_name(app, body_name),
        icon: "body",
        kind: GroupKind::Body,
        path: None,
    });
    segs
}

/// Browser-tree ancestor chain for `sel`, from outermost component/occurrence to innermost
/// body/sketch.
fn hierarchy_for(app: &SolveApp, sel: &Sel) -> Vec<GroupSeg> {
    match sel {
        Sel::Vertex { body, .. } | Sel::Edge { body, .. } | Sel::Face { body, .. } | Sel::Body { name: body } => body_hierarchy(app, body),
        Sel::CutFace { body, .. } | Sel::CutEdge { body, .. } | Sel::CutVertex { body, .. } => body_hierarchy(app, body),
        Sel::Occurrence { path } => occurrence_chain(app, path),
        Sel::SketchPoint { .. } | Sel::SketchMidpoint { .. } | Sel::SketchCurve { .. } | Sel::SketchConstraint { .. } | Sel::SketchPattern { .. } => {
            let Some(sid) = app.session.active_sketch else { return Vec::new() };
            let comp = app.session.doc.feature(sid).map(|f| f.component).unwrap_or(0);
            let mut segs = component_chain(app, comp);
            segs.push(GroupSeg { key: format!("sketch:{sid}"), name: sketch_name(app, sid), icon: "sketch", kind: GroupKind::Sketch, path: None });
            segs
        }
        Sel::ExternalSketchPoint { sketch, .. } | Sel::ExternalSketchCurve { sketch, .. } | Sel::Profile { sketch, .. } => {
            let comp = app.session.doc.feature(*sketch).map(|f| f.component).unwrap_or(0);
            let mut segs = component_chain(app, comp);
            segs.push(GroupSeg {
                key: format!("sketch:{sketch}"),
                name: sketch_name(app, *sketch),
                icon: "sketch",
                kind: GroupKind::Sketch,
                path: None,
            });
            segs
        }
        Sel::PlacedSketchPoint { sketch, path, .. } => {
            let mut segs = occurrence_chain(app, path);
            segs.push(GroupSeg {
                key: format!("sketch:{sketch}:{}", join_path(path)),
                name: sketch_name(app, *sketch),
                icon: "sketch",
                kind: GroupKind::Sketch,
                path: None,
            });
            segs
        }
        Sel::Feature { id } => {
            let comp = app.session.doc.feature(*id).map(|f| f.component).unwrap_or(0);
            component_chain(app, comp)
        }
        Sel::Plane { .. }
        | Sel::Axis { .. }
        | Sel::ConstructionPoint { .. }
        | Sel::PointCloudPoint { .. }
        | Sel::Drawing { .. }
        | Sel::JointOrigin { .. } => Vec::new(),
    }
}

// ---------------------------------------------------------------------------------------------
// Opening, picking, closing
// ---------------------------------------------------------------------------------------------

fn projection_now(app: &SolveApp) -> Option<Proj> {
    app.viewport.rect.map(|r| crate::viewport::projection(app, r))
}

/// Open the list at a screen point; false (with a status message) when nothing is there. `held`:
/// the keys held at the click that opened it.
pub fn open(app: &mut SolveApp, at: Pos2, held: Held) -> bool {
    if crate::drawing_workspace::active(app) {
        return open_on_sheet(app, at, held);
    }
    let Some(proj) = projection_now(app) else { return false };
    open_with(app, &proj, at, held)
}

/// [`open`] on the drawing sheet shown.
fn open_on_sheet(app: &mut SolveApp, at: Pos2, held: Held) -> bool {
    let rows = crate::drawing_sheet_page::listed_under(app, at);
    let total = rows.len();
    let sheet = crate::drawing_sheet_page::active_sheet(app).filter(|_| total > 0).map(|sheet| OnSheet { sheet, rows });
    open_list(app, at, held, Vec::new(), sheet, total)
}

fn open_with(app: &mut SolveApp, proj: &Proj, at: Pos2, held: Held) -> bool {
    // Ensure placed-body occurrence paths are cached for small/medium assemblies without blocking
    // large ones.
    crate::browser::prepare_body_paths(app);
    let (rows, total) = rows_capped(app, proj, at, app.preferences.select_other_hidden);
    open_list(app, at, held, rows, None, total)
}

fn open_list(app: &mut SolveApp, at: Pos2, held: Held, rows: Vec<Row>, sheet: Option<OnSheet>, total: usize) -> bool {
    close(app);
    if rows.is_empty() && sheet.is_none() {
        app.set_status(tr!(app, "select_other.nothing"), false);
        return false;
    }
    app.viewport.select_other.popup = Some(Popup {
        at,
        rows,
        sheet,
        total,
        hovered: None,
        hovered_occurrence: None,
        filter: None,
        collapsed: HashSet::new(),
        revision: app.session.revision,
        dialog: app.dialog.is_some(),
        include_hidden: app.preferences.select_other_hidden,
        held,
    });
    true
}

pub fn close(app: &mut SolveApp) {
    app.viewport.select_other.popup = None;
}

pub fn is_open(app: &SolveApp) -> bool {
    app.viewport.select_other.popup.is_some()
}

/// Pick row `i` of the open list and close it.
///
/// `add` / `toggle` match viewport selection (Shift pure-add, Primary toggle when
/// `selection_shift_add_only` is on); the keys held when the list opened add too.
pub fn choose(app: &mut SolveApp, i: usize, add: bool, toggle: bool) -> Result<Row, String> {
    let Some(p) = app.viewport.select_other.popup.as_ref() else { return Err("Select Other is not open".into()) };
    let at = p.at;
    let (opened_add, opened_toggle) = crate::tool_modifiers::selection_click(p.held, app.preferences.selection_shift_add_only);
    let (add, toggle) = (add || opened_add, toggle || opened_toggle);
    let row = p.rows.get(i).cloned().ok_or_else(|| format!("no row {i} (the list has {})", p.rows.len()))?;
    let shift = p.held.shift;
    close(app);
    if tool_picks(app) {
        let proj = projection_now(app).ok_or("the view is not ready")?;
        app.viewport.select_other.forced = Some(row.hit.clone());
        crate::tools::on_click(app, &proj, at, shift);
        app.viewport.select_other.forced = None;
        return Ok(row);
    }
    if inspect_choice(app, at, Some(&row)) {
        return Ok(row);
    }
    apply(app, &row, add, toggle);
    remember(app, at, if add { None } else { Some(row.sel.clone()) });
    Ok(row)
}

/// [`choose`] for a list on a drawing sheet: select what row `i` stands for and close the list. An
/// automatic centre mark or line is no object of the selection: it is picked in its place, as by a
/// click on it. Returns the row's label.
fn choose_on_sheet(app: &mut SolveApp, i: usize, add: bool, toggle: bool) -> Result<String, String> {
    let Some((at, held, sheet)) = app.viewport.select_other.popup.as_ref().and_then(|p| Some((p.at, p.held, p.sheet.clone()?))) else {
        return Err("Select Other is not open".into());
    };
    let (opened_add, opened_toggle) = crate::tool_modifiers::selection_click(held, app.preferences.selection_shift_add_only);
    let row = sheet.rows.get(i).cloned().ok_or_else(|| format!("no row {i} (the list has {})", sheet.rows.len()))?;
    close(app);
    crate::drawing_sheet_page::choose(app, at, row.under, add || opened_add, toggle || opened_toggle);
    Ok(row.label)
}

/// Select a component occurrence directly from its tree node and close the popup.
fn choose_occurrence(app: &mut SolveApp, path: Vec<u64>, add: bool, toggle: bool) {
    let Some(p) = app.viewport.select_other.popup.as_ref() else { return };
    let at = p.at;
    let (opened_add, opened_toggle) = crate::tool_modifiers::selection_click(p.held, app.preferences.selection_shift_add_only);
    let (add, toggle) = (add || opened_add, toggle || opened_toggle);
    let sel = Sel::Occurrence { path };
    close(app);
    if inspect_choice(app, at, None) {
        return;
    }
    crate::viewport::select(app, Some(sel.clone()), add, toggle);
    remember(app, at, if add { None } else { Some(sel) });
}

/// The popup opens at the model point. The pointer is over a menu row by
/// the time it is chosen. A whole body or occurrence is not its backing face.
fn inspect_choice(app: &mut SolveApp, at: Pos2, row: Option<&Row>) -> bool {
    use crate::viewport_details::pick;
    if !pick::active(app) {
        return false;
    }
    let hit = row.filter(|r| !matches!(r.sel, Sel::Body { .. } | Sel::Occurrence { .. })).map(|r| &r.hit);
    if let Some(proj) = projection_now(app) {
        pick::viewport_click(app, hit, proj.ray(at))
    } else {
        pick::invalidate(app);
        true
    }
}

/// Select a row's entity: into the dialog's active input, or as a click does.
fn apply(app: &mut SolveApp, row: &Row, add: bool, toggle: bool) {
    if app.dialog.as_ref().is_some_and(|d| d.wants_picks()) {
        // Use the same add-key behavior as a click in the view.
        if add
            && app.applying.is_none()
            && let Some(d) = app.dialog.as_mut()
        {
            d.prepare_add_pick(&app.session, &row.sel);
        }
        crate::viewport::dialog_pick_with_add(app, &row.hit, row.sel.clone(), add);
    } else {
        crate::viewport::select(app, Some(row.sel.clone()), add, toggle);
        crate::brush_3d::remember_pick(app, &row.hit);
    }
}

/// The open list as JSON (for `ui.selectOther`).
pub fn describe(app: &SolveApp) -> Value {
    match &app.viewport.select_other.popup {
        None => json!({ "open": false }),
        Some(Popup { at, hovered, sheet: Some(sheet), .. }) => json!({
            "open": true,
            "at": [at.x, at.y],
            "hovered": hovered,
            "total": sheet.rows.len(),
            "filter": null,
            "grouped": false,
            "filters": false,
            "categories": [],
            "visible_rows": (0..sheet.rows.len()).collect::<Vec<_>>(),
            "groups": [],
            "rows": sheet.rows.iter().map(|row| {
                let mut shown = json!({ "label": row.label, "short_label": row.label, "icon": row.icon });
                match &row.under {
                    Under::Object(object) => shown["object"] = json!(solidcraft_engine::doc::ids::encode(*object)),
                    Under::AutoMark(mark) => shown["auto_mark"] = mark.params(),
                }
                shown
            }).collect::<Vec<_>>(),
        }),
        Some(p) => {
            let counts = category_counts(&p.rows);
            let (display, grouped) = build_display_rows(&p.rows, p.filter, &p.collapsed);
            let visible_rows: Vec<usize> = display
                .iter()
                .filter_map(|d| match d {
                    DisplayRow::Item { row_idx, .. } => Some(*row_idx),
                    DisplayRow::Group { .. } => None,
                })
                .collect();
            let groups: Vec<Value> = display
                .iter()
                .filter_map(|d| match d {
                    DisplayRow::Group { key, name, depth, count, collapsed, occurrence_path, .. } => {
                        let selectable = occurrence_path.is_some() && !p.dialog;
                        Some(json!({ "key": key, "name": name, "depth": depth, "count": count, "collapsed": collapsed, "selectable": selectable }))
                    }
                    DisplayRow::Item { label, depth, toggle: Some((key, collapsed, count)), .. } => {
                        Some(json!({ "key": key, "name": label, "depth": depth, "count": count, "collapsed": collapsed, "selectable": true }))
                    }
                    DisplayRow::Item { .. } => None,
                })
                .collect();
            json!({
                "open": true,
                "at": [p.at.x, p.at.y],
                "hovered": p.hovered,
                "total": p.total,
                "filter": p.filter.filter(|_| shows_filters(&p.rows)).map(Category::key),
                "grouped": grouped,
                "filters": shows_filters(&p.rows),
                "categories": counts.iter().map(|(c, n)| json!({ "key": c.key(), "count": n })).collect::<Vec<_>>(),
                "visible_rows": visible_rows,
                "groups": groups,
                "rows": p.rows.iter().map(|r| json!({
                    "label": r.label,
                    "short_label": r.short_label,
                    "icon": r.icon,
                    "category": r.category.key(),
                    "sel": r.sel,
                })).collect::<Vec<_>>(),
            })
        }
    }
}

/// The control channel's `ui.selectOther`: `{x, y}` opens the list there, `{pick: i, add?}`
/// picks a row, `{hover: i}` lights one up, `{filter: "edges" | "all"}` filters by category,
/// `{toggle_group: key}` collapses/expands a group, `{close: true}` closes it; it answers with
/// the list.
pub fn control(app: &mut SolveApp, p: &Value) -> Result<Value, String> {
    if p.get("close").and_then(Value::as_bool) == Some(true) {
        close(app);
        return Ok(describe(app));
    }
    if let (Some(x), Some(y)) = (p.get("x").and_then(Value::as_f64), p.get("y").and_then(Value::as_f64)) {
        if !(x.is_finite() && y.is_finite()) || x.abs() > 1e6 || y.abs() > 1e6 {
            return Err("x and y must be finite screen points within ±1000000".into());
        }
        if app.viewport.rect.is_none() {
            return Err("no viewport".into());
        }
        open(app, pos2(x as f32, y as f32), Held::default());
        return Ok(describe(app));
    }
    if let Some(f) = p.get("filter") {
        let Some(pop) = app.viewport.select_other.popup.as_mut() else { return Err("Select Other is not open".into()) };
        if f.is_null() {
            pop.filter = None;
        } else if let Some(s) = f.as_str() {
            if s.eq_ignore_ascii_case("all") || s.is_empty() {
                pop.filter = None;
            } else if let Some(cat) = Category::from_key(s) {
                pop.filter = Some(cat);
            } else {
                return Err(format!("unknown Select Other filter: {s}"));
            }
        } else {
            return Err("filter must be a category string or null".into());
        }
        pop.hovered = None;
        pop.hovered_occurrence = None;
        hover_override(app);
        return Ok(describe(app));
    }
    if let Some(key) = p.get("toggle_group").and_then(Value::as_str) {
        let Some(pop) = app.viewport.select_other.popup.as_mut() else { return Err("Select Other is not open".into()) };
        if !pop.collapsed.remove(key) {
            pop.collapsed.insert(key.to_string());
        }
        return Ok(describe(app));
    }
    if let Some(i) = p.get("hover").and_then(Value::as_u64) {
        let Some(pop) = app.viewport.select_other.popup.as_mut() else { return Err("Select Other is not open".into()) };
        let rows = pop.sheet.as_ref().map_or(pop.rows.len(), |sheet| sheet.rows.len());
        pop.hovered = Some(i as usize).filter(|i| *i < rows);
        pop.hovered_occurrence = None;
        hover_override(app);
        return Ok(describe(app));
    }
    if let Some(i) = p.get("pick").and_then(Value::as_u64) {
        // Control channel: `add` enables both add and toggle (legacy API).
        let add = p.get("add").and_then(Value::as_bool).unwrap_or(false);
        if app.viewport.select_other.popup.as_ref().is_some_and(|p| p.sheet.is_some()) {
            let label = choose_on_sheet(app, i as usize, add, add)?;
            return Ok(json!({ "picked": label, "selection": app.session.selection }));
        }
        let row = choose(app, i as usize, add, add)?;
        return Ok(json!({ "picked": row.label, "sel": row.sel, "selection": app.session.selection }));
    }
    Ok(describe(app))
}

// ---------------------------------------------------------------------------------------------
// Press and hold, and click cycling (called by the viewport)
// ---------------------------------------------------------------------------------------------

/// A selected fit spline in the open sketch owns a pen or finger hold on its curve.
fn insert_held_spline_point(app: &mut SolveApp, proj: &Proj, at: Pos2) -> bool {
    use crate::input_sources::Source;

    let [contact] = app.pointers.contacts() else { return false };
    if !matches!(contact.source, Source::Pen | Source::Touch) || !contact.on_canvas || app.dialog.is_some() {
        return false;
    }
    let Some(sid) = app.session.active_sketch else { return false };
    let state = crate::open_meshing::session_world(&app.session);
    let Some(sketch) = state.sketch(sid) else { return false };
    let curve = crate::viewport::pick(app, proj, at).into_iter().find_map(|hit| {
        let Hit::SketchCurve { sketch: owner, id, .. } = hit else { return None };
        if owner != sid
            || !app.session.selection.iter().any(
                |sel| matches!(sel, Sel::SketchCurve { id: selected, sketch: owner } if selected == &id && owner.is_none_or(|owner| owner == sid)),
            )
        {
            return None;
        }
        sketch
            .sketch
            .curve_index(&id)
            .and_then(|index| sketch.sketch.curves.get(index))
            .filter(|curve| curve.link.is_none() && matches!(curve.kind, CurveKind::Spline { control: false, .. }))
            .map(|_| id)
    });
    let Some(curve) = curve else { return false };
    let Some(point) = crate::viewport::sketch_plane_cursor(app, proj, at) else { return false };
    // The normal command keeps insertion undoable and reports any refusal in the status bar.
    let _ = app.run("sketch.spline.insert_point", json!({"curve": curve, "at": [point.x, point.y]}));
    true
}

/// Follow a left press held still in the viewport; open the list when it has been held long
/// enough (a pen's or a finger's when it lifts). Returns whether the press belongs to Select
/// Other (the viewport must not also click, drag or draw with it), and whether a held pen or
/// finger moved on to a selection box, in a tool too.
#[allow(clippy::too_many_arguments)]
pub fn track_hold(
    app: &mut SolveApp,
    ctx: &egui::Context,
    proj: &Proj,
    inside: bool,
    pressed: bool,
    down: bool,
    hover: Option<Pos2>,
    navigating: bool,
) -> (bool, bool) {
    let consumed = app.viewport.select_other.held;
    let now = ctx.input(|i| i.time);
    // Only a pen holds in a tool: there a finger without a pen is the tool's pointer, and with one
    // it moves the view.
    let free = |app: &SolveApp, by: By| {
        (app.tool.is_none() || by == By::Pen || (by == By::Mouse && tool_picks(app)))
            && app.viewport.context_menu.is_none()
            && !is_open(app)
            && app.dialog.as_ref().is_none_or(|d| d.wants_picks())
            && app.viewport.point_drag.is_none()
    };
    // A press on a canvas handle (a manipulator) drags it, and a still hold there is someone
    // thinking about where to drag, not asking for the overlapping-pick list.
    if pressed && inside && !navigating && !hover.is_some_and(|p| crate::canvas::owns_pointer(app, proj, p)) {
        let by = By::of(app, ctx);
        if free(app, by) {
            let held = Held::from_modifiers(ctx.input(|i| i.modifiers));
            app.viewport.select_other.hold = hover.map(|p| (p, now, held, by));
        }
    }
    let mut opened = false;
    if let Some((p0, t0, held, by)) = app.viewport.select_other.hold {
        let slop = if by == By::Mouse { ctx.options(|o| o.input_options.max_click_dist) } else { TOUCH_HOLD_SLOP };
        // A tool's arrow is known only once it has taken the press, a frame after it (#45946).
        let on_handle = crate::motion::handle_pressed(ctx);
        if !down || navigating || on_handle || !free(app, by) || hover.is_some_and(|p| p.distance(p0) > slop) {
            app.viewport.select_other.hold = None;
        } else if now - t0 >= HOLD_SECS {
            app.viewport.select_other.hold = None;
            if by == By::Mouse && tool_picks(app) {
                // With nothing to choose between, the press stays the tool's click.
                if rows(app, proj, p0).len() > 1 {
                    opened = open_with(app, proj, p0, held);
                    app.viewport.select_other.held = opened;
                }
            } else {
                if by == By::Mouse {
                    opened = open_with(app, proj, p0, held);
                } else if insert_held_spline_point(app, proj, p0) {
                    opened = true;
                    app.viewport.select_other.held_spline_point = true;
                } else {
                    app.viewport.select_other.armed = Some((p0, held, by, HoldContext::of(app)));
                }
                app.viewport.select_other.held = true;
            }
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }
    }
    let mut area = app.viewport.select_other.area;
    if let Some((p0, held, by, context)) = app.viewport.select_other.armed {
        if navigating || !free(app, by) || context != HoldContext::of(app) {
            app.viewport.select_other.armed = None;
            app.viewport.select_other.area = false;
            area = false;
            // The cancelled press stays consumed until it lifts, so a new tool cannot click it.
        } else {
            let moved = hover.is_some_and(|p| p.distance(p0) > TOUCH_HOLD_SLOP);
            if !area && moved && down && by == By::Pen && crate::pen_buttons::hold_moved(app, p0) {
                // The pen's Hold job takes the press from here; it stays consumed until it lifts.
                app.viewport.select_other.armed = None;
            } else {
                if !area && moved {
                    app.viewport.select_other.area_chips = true;
                }
                area |= moved;
                app.viewport.select_other.area = area;
            }
            if app.viewport.select_other.armed.is_none() {
                // Handed over to the pen's Hold job.
            } else if !down && !area && app.tool.is_some() {
                // The list doesn't open over a running tool: the lift is the tool's click, as a
                // tap there would be.
                crate::tools::on_click(app, proj, p0, held.shift);
            } else if !down && !area {
                opened = open_with(app, proj, p0, held);
            }
        }
    }
    if !down {
        let s = &mut app.viewport.select_other;
        (s.held, s.armed, s.area, s.held_spline_point) = (false, None, false, false);
    }
    (consumed || opened || app.viewport.select_other.held, area)
}

/// An armed hold owns one pointer's motion; a second finger can still start navigation.
pub(crate) fn holding(app: &SolveApp) -> bool {
    app.viewport.select_other.armed.is_some() || app.viewport.select_other.held_spline_point
}

/// The popup belongs to the focused modeling view. Other views have their own canvas feedback.
fn active_popup(app: &SolveApp) -> Option<&Popup> {
    if app.viewport.card || crate::render_workspace::active(app) {
        return None;
    }
    let sheet = crate::drawing_sheet_page::active_sheet(app).filter(|_| crate::drawing_workspace::active(app));
    app.viewport.select_other.popup.as_ref().filter(|p| {
        if p.sheet.as_ref().map(|on| on.sheet) != sheet {
            return false;
        }
        p.revision == app.session.revision
            && p.dialog == app.dialog.is_some()
            && p.include_hidden == app.preferences.select_other_hidden
            && (app.tool.is_none() || tool_picks(app))
    })
}

/// What the pointer is on in a list opened on a drawing sheet: the sheet lights it alone.
pub(crate) fn hovered_on_sheet(app: &SolveApp) -> Option<&Under> {
    let popup = active_popup(app)?;
    popup.sheet.as_ref()?.rows.get(popup.hovered?).map(|row| &row.under)
}

pub(crate) fn hovered_body(app: &SolveApp) -> Option<&str> {
    let popup = active_popup(app)?;
    match &popup.rows.get(popup.hovered?)?.sel {
        Sel::Body { name } => Some(name),
        _ => None,
    }
}

pub(crate) fn hovered_occurrence(app: &SolveApp) -> Option<&[u64]> {
    let popup = active_popup(app)?;
    if let Some(path) = popup.hovered_occurrence.as_deref() {
        return Some(path);
    }
    match &popup.rows.get(popup.hovered?)?.sel {
        Sel::Occurrence { path } => Some(path.as_slice()),
        _ => None,
    }
}

/// The face to show through the model while the user considers its row.
pub(crate) fn hovered_face(app: &SolveApp) -> Option<(&str, usize)> {
    let popup = active_popup(app).filter(|p| p.include_hidden)?;
    match &popup.rows.get(popup.hovered?)?.sel {
        Sel::Face { body, index, .. } => Some((body, *index)),
        _ => None,
    }
}

/// The sketch profile to show through the model while the user considers its row (#24280): a
/// profile behind a body is listed, and lit where the body hides it, as a face row is.
pub(crate) fn hovered_profile(app: &SolveApp) -> Option<(u64, usize)> {
    let popup = active_popup(app)?;
    match &popup.rows.get(popup.hovered?)?.sel {
        Sel::Profile { sketch, index } => Some((*sketch, *index)),
        _ => None,
    }
}

/// While the list is open, the hovered row is what the viewport lights up.
pub fn hover_override(app: &mut SolveApp) {
    let Some(popup) = active_popup(app) else { return };
    let section = app.dialog.as_ref().is_some_and(|d| crate::dialogs::section_box::by_plane(&d.kind));
    app.viewport.hover =
        popup.hovered.and_then(|i| popup.rows.get(i)).filter(|row| !matches!(row.sel, Sel::Body { .. } | Sel::Occurrence { .. })).map(|row| {
            match (&row.hit, &row.sel) {
                (Hit::Edge { .. }, Sel::Vertex { body, point }) if section => Hit::Vertex { body: body.clone(), point: *point },
                _ => row.hit.clone(),
            }
        });
}

/// What a repeat click must find unchanged: the model, the view, the sketch and the filter.
fn cycle_key(app: &SolveApp) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    app.session.revision.hash(&mut h);
    for v in [app.cam.yaw, app.cam.pitch, app.cam.roll, app.cam.distance, app.cam.target.x, app.cam.target.y, app.cam.target.z] {
        v.to_bits().hash(&mut h);
    }
    app.session.active_sketch.hash(&mut h);
    app.ui.pick_off.hash(&mut h);
    crate::selection_mode::picks(app).hash(&mut h);
    app.dialog.is_some().hash(&mut h);
    h.finish()
}

fn remember(app: &mut SolveApp, at: Pos2, chosen: Option<Sel>) {
    app.viewport.select_other.cycle = chosen.map(|chosen| Cycle { at, chosen, selection: app.session.selection.clone(), key: cycle_key(app) });
}

/// A plain click selected `sel` at `at`: a repeat click there may cycle from it.
pub fn note_click(app: &mut SolveApp, at: Pos2, sel: Option<Sel>) {
    remember(app, at, sel);
}

/// A plain click at `at`: when it repeats the last one (same spot, nothing changed since), select
/// the next thing under the cursor and return true.
pub fn cycle_click(app: &mut SolveApp, proj: &Proj, at: Pos2) -> bool {
    let Some(c) = app.viewport.select_other.cycle.clone() else { return false };
    if c.at.distance(at) > CYCLE_SLOP || c.key != cycle_key(app) || c.selection != app.session.selection {
        return false;
    }
    let rows = rows_capped(app, proj, at, false).0;
    if rows.len() < 2 {
        return false;
    }
    let next = rows.iter().position(|r| crate::selection::same_item(&r.sel, &c.chosen)).map_or(0, |k| (k + 1) % rows.len());
    let Some(row) = rows.get(next).cloned() else { return false };
    if inspect_choice(app, at, Some(&row)) {
        return true;
    }
    apply(app, &row, false, false);
    app.set_status(format!("{} ({} of {})", row.label, next + 1, rows.len()), false);
    remember(app, c.at, Some(row.sel));
    true
}

// ---------------------------------------------------------------------------------------------
// Filtering, tree grouping, and drawing
// ---------------------------------------------------------------------------------------------

/// Non-empty categories in `rows`, in [`Category::ALL`] order, with counts.
fn category_counts(rows: &[Row]) -> Vec<(Category, usize)> {
    let mut counts = [0usize; 6];
    for r in rows {
        let idx = match r.category {
            Category::Sketch => 0,
            Category::Faces => 1,
            Category::Edges => 2,
            Category::Vertices => 3,
            Category::Bodies => 4,
            Category::Construction => 5,
        };
        counts[idx] += 1;
    }
    Category::ALL.into_iter().enumerate().filter_map(|(i, cat)| (counts[i] > 0).then_some((cat, counts[i]))).collect()
}

/// One visual row in the Select Other popup (either a collapsible group header or a selectable
/// entity row, which may itself have child rows collapsed/expanded beneath it).
enum DisplayRow {
    Group {
        key: String,
        name: String,
        icon: &'static str,
        depth: usize,
        count: usize,
        collapsed: bool,
        occurrence_path: Option<Vec<u64>>,
    },
    Item {
        row_idx: usize,
        label: String,
        tooltip: String,
        icon: &'static str,
        depth: usize,
        /// `(group_key, is_collapsed, child_count)` when this selectable row (e.g. a Body or
        /// Occurrence) is also the parent of nested sub-entities.
        toggle: Option<(String, bool, usize)>,
    },
}

struct TreeNode {
    seg: GroupSeg,
    selectable_row: Option<usize>,
    leaves: Vec<usize>,
    children: Vec<TreeNode>,
}

impl TreeNode {
    fn new(seg: GroupSeg) -> Self {
        Self { seg, selectable_row: None, leaves: Vec::new(), children: Vec::new() }
    }

    fn total_items(&self) -> usize {
        usize::from(self.selectable_row.is_some()) + self.leaves.len() + self.children.iter().map(TreeNode::total_items).sum::<usize>()
    }
}

enum TopEntry {
    Node(TreeNode),
    Leaf(usize),
}

fn insert_into_nodes(nodes: &mut Vec<TreeNode>, path: &[GroupSeg], row_idx: usize, is_container_self: bool) {
    let Some((first, rest)) = path.split_first() else { return };
    let pos = if let Some(p) = nodes.iter().position(|n| n.seg.key == first.key) {
        p
    } else {
        nodes.push(TreeNode::new(first.clone()));
        nodes.len() - 1
    };
    let Some(node) = nodes.get_mut(pos) else { return };
    if rest.is_empty() {
        if is_container_self && node.selectable_row.is_none() {
            node.selectable_row = Some(row_idx);
        } else {
            node.leaves.push(row_idx);
        }
    } else {
        insert_into_nodes(&mut node.children, rest, row_idx, is_container_self);
    }
}

fn insert_top(entries: &mut Vec<TopEntry>, path: &[GroupSeg], row_idx: usize, is_container_self: bool) {
    let Some((first, rest)) = path.split_first() else {
        entries.push(TopEntry::Leaf(row_idx));
        return;
    };
    let pos = if let Some(p) = entries.iter().position(|e| matches!(e, TopEntry::Node(n) if n.seg.key == first.key)) {
        p
    } else {
        entries.push(TopEntry::Node(TreeNode::new(first.clone())));
        entries.len() - 1
    };
    let Some(TopEntry::Node(node)) = entries.get_mut(pos) else { return };
    if rest.is_empty() {
        if is_container_self && node.selectable_row.is_none() {
            node.selectable_row = Some(row_idx);
        } else {
            node.leaves.push(row_idx);
        }
    } else {
        insert_into_nodes(&mut node.children, rest, row_idx, is_container_self);
    }
}

fn emit_node(node: &TreeNode, rows: &[Row], collapsed: &HashSet<String>, depth: usize, out: &mut Vec<DisplayRow>) {
    let total = node.total_items();
    let is_collapsed = collapsed.contains(&node.seg.key);
    let child_count = total.saturating_sub(usize::from(node.selectable_row.is_some()));
    if let Some(row_idx) = node.selectable_row {
        if let Some(row) = rows.get(row_idx) {
            let toggle = (child_count > 0).then(|| (node.seg.key.clone(), is_collapsed, child_count));
            out.push(DisplayRow::Item { row_idx, label: node.seg.name.clone(), tooltip: row.label.clone(), icon: row.icon, depth, toggle });
        }
    } else {
        out.push(DisplayRow::Group {
            key: node.seg.key.clone(),
            name: node.seg.name.clone(),
            icon: node.seg.icon,
            depth,
            count: total,
            collapsed: is_collapsed,
            occurrence_path: node.seg.path.clone(),
        });
    }
    if !is_collapsed {
        for &leaf_idx in &node.leaves {
            if let Some(row) = rows.get(leaf_idx) {
                out.push(DisplayRow::Item {
                    row_idx: leaf_idx,
                    label: row.short_label.clone(),
                    tooltip: row.label.clone(),
                    icon: row.icon,
                    depth: depth + 1,
                    toggle: None,
                });
            }
        }
        for child in &node.children {
            emit_node(child, rows, collapsed, depth + 1, out);
        }
    }
}

/// The component a row belongs to: its innermost component or occurrence in the Browser tree, or
/// the design's root. `None` for things of no component (origin planes and axes), which never
/// make a list span components.
fn component_of(row: &Row) -> Option<&str> {
    if row.hierarchy.is_empty() {
        return None;
    }
    Some(row.hierarchy.iter().rev().find(|s| matches!(s.kind, GroupKind::Occurrence | GroupKind::Component)).map_or("root", |s| s.key.as_str()))
}

/// Whether the things under the pointer belong to more than one component. Only then does the
/// list group its rows like the Browser and offer category chips; within one component it stays
/// a plain list.
fn spans_components(rows: &[Row]) -> bool {
    let mut owners = rows.iter().filter_map(component_of);
    owners.next().is_some_and(|first| owners.any(|other| other != first))
}

/// Whether the category chips show: the rows span components and hold more than one category.
fn shows_filters(rows: &[Row]) -> bool {
    spans_components(rows) && category_counts(rows).len() >= 2
}

/// Whether `filtered` rows benefit from tree grouping: any component/occurrence hierarchy is
/// present, or there are at least two distinct top-level groups (bodies/sketches) with at least
/// one group holding multiple items. Never for rows of one component ([`spans_components`]).
fn can_group_rows(rows: &[Row], filtered: &[usize]) -> bool {
    if !spans_components(rows) {
        return false;
    }
    let mut top_counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for &idx in filtered {
        let Some(row) = rows.get(idx) else { continue };
        if row.hierarchy.iter().any(|s| matches!(s.kind, GroupKind::Occurrence | GroupKind::Component)) {
            return true;
        }
        if let Some(first) = row.hierarchy.first() {
            *top_counts.entry(first.key.as_str()).or_default() += 1;
        }
    }
    top_counts.len() >= 2 && top_counts.values().any(|&n| n >= 2)
}

/// Build the visible display rows for `rows`, applying `filter` and `collapsed`.
/// Returns `(display_rows, grouped)`.
fn build_display_rows(rows: &[Row], filter: Option<Category>, collapsed: &HashSet<String>) -> (Vec<DisplayRow>, bool) {
    // Without chips there is nothing to clear a filter with, so none applies.
    let filter = filter.filter(|_| shows_filters(rows));
    let filtered: Vec<usize> = rows.iter().enumerate().filter(|(_, r)| filter.is_none_or(|cat| r.category == cat)).map(|(i, _)| i).collect();
    let grouped = can_group_rows(rows, &filtered);
    if !grouped {
        let flat = filtered
            .into_iter()
            .filter_map(|i| {
                let r = rows.get(i)?;
                Some(DisplayRow::Item { row_idx: i, label: r.label.clone(), tooltip: r.label.clone(), icon: r.icon, depth: 0, toggle: None })
            })
            .collect();
        return (flat, false);
    }
    let mut entries: Vec<TopEntry> = Vec::new();
    for idx in filtered {
        let Some(row) = rows.get(idx) else { continue };
        let is_container_self = matches!(
            (&row.sel, row.hierarchy.last().map(|s| s.kind)),
            (Sel::Body { .. }, Some(GroupKind::Body)) | (Sel::Occurrence { .. }, Some(GroupKind::Occurrence))
        );
        insert_top(&mut entries, &row.hierarchy, idx, is_container_self);
    }
    let mut out = Vec::new();
    for entry in &entries {
        match entry {
            TopEntry::Node(node) => emit_node(node, rows, collapsed, 0, &mut out),
            TopEntry::Leaf(idx) => {
                if let Some(r) = rows.get(*idx) {
                    out.push(DisplayRow::Item {
                        row_idx: *idx,
                        label: r.label.clone(),
                        tooltip: r.label.clone(),
                        icon: r.icon,
                        depth: 0,
                        toggle: None,
                    });
                }
            }
        }
    }
    (out, true)
}

struct ChipSpec {
    filter: Option<Category>,
    handle: String,
    text: String,
    active: bool,
}

struct ChipRect {
    spec_idx: usize,
    offset: egui::Vec2,
    size: egui::Vec2,
}

const CHIP_H: f32 = 20.0;
const CHIP_GAP: f32 = 4.0;
const CHIP_PAD_X: f32 = 7.0;
const BAR_PAD_X: f32 = 6.0;
const BAR_PAD_Y: f32 = 4.0;

fn layout_chips(ctx: &egui::Context, w: f32, font: &FontId, color: egui::Color32, chips: &[ChipSpec]) -> (Vec<ChipRect>, f32) {
    if chips.is_empty() {
        return (Vec::new(), 0.0);
    }
    let max_x = (w - BAR_PAD_X).max(BAR_PAD_X + 20.0);
    let mut placed = Vec::with_capacity(chips.len());
    let mut x = BAR_PAD_X;
    let mut y = BAR_PAD_Y;
    ctx.fonts_mut(|fonts| {
        for (i, chip) in chips.iter().enumerate() {
            let text_w = fonts.layout_no_wrap(chip.text.clone(), font.clone(), color).size().x;
            let cw = (text_w + CHIP_PAD_X * 2.0).min(max_x - BAR_PAD_X);
            if x > BAR_PAD_X && x + cw > max_x {
                x = BAR_PAD_X;
                y += CHIP_H + CHIP_GAP;
            }
            placed.push(ChipRect { spec_idx: i, offset: vec2(x, y), size: vec2(cw, CHIP_H) });
            x += cw + CHIP_GAP;
        }
    });
    let total_h = y + CHIP_H + BAR_PAD_Y + 2.0;
    (placed, total_h)
}

fn paint_elided_label(ui: &egui::Ui, text_rect: Rect, cy: f32, text: &str, font: FontId, color: egui::Color32) -> bool {
    let mut job = egui::text::LayoutJob::simple(text.to_string(), font, color, text_rect.width().max(0.0));
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('\u{2026}');
    let galley = ui.painter().layout_job(job);
    let elided = galley.elided;
    let at = pos2(text_rect.left(), cy - galley.size().y / 2.0);
    ui.painter().with_clip_rect(ui.clip_rect().intersect(text_rect)).galley(at, galley, color);
    elided
}

/// Left edge of a tree row at `depth`, bounded so deeply nested rows keep room inside the popup
/// for the disclosure chevron, icon, label and count while preserving shallow positions.
fn tree_row_base_x(r: Rect, depth: usize) -> f32 {
    let max_indent = (r.width() - 96.0).max(0.0);
    r.left() + 6.0 + ((depth as f32) * INDENT_STEP).min(max_indent)
}

/// Draw the open list; handle its hover, clicks, and a press elsewhere (which closes it).
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    if app.viewport.select_other.popup.is_none() {
        return;
    }
    let Some(p) = active_popup(app).cloned() else {
        close(app);
        return;
    };
    let t = Tokens::get();
    let counts = category_counts(&p.rows);
    let show_filters = shows_filters(&p.rows);
    let (display_rows, show_tree) = match &p.sheet {
        Some(sheet) => {
            let item = |(row_idx, row): (usize, &Listed)| {
                let (label, icon) = (row.label.clone(), row.icon);
                DisplayRow::Item { row_idx, tooltip: label.clone(), label, icon, depth: 0, toggle: None }
            };
            (sheet.rows.iter().enumerate().map(item).collect(), false)
        }
        None => build_display_rows(&p.rows, p.filter, &p.collapsed),
    };

    let chip_font = FontId::proportional(t.font_small);
    let chips: Vec<ChipSpec> = if show_filters {
        let mut v = Vec::with_capacity(counts.len() + 1);
        v.push(ChipSpec {
            filter: None,
            handle: "select_other:filter:all".into(),
            text: format!("{} {}", app.tr_by_id("ui.select_other.filter_all"), p.rows.len()),
            active: p.filter.is_none(),
        });
        for (cat, count) in &counts {
            v.push(ChipSpec {
                filter: Some(*cat),
                handle: format!("select_other:filter:{}", cat.key()),
                text: format!("{} {count}", app.tr_by_id(cat.tr_key())),
                active: p.filter == Some(*cat),
            });
        }
        v
    } else {
        Vec::new()
    };

    let screen = ctx.content_rect();
    let margins = crate::ui_kit::Menu::frame().total_margin().sum();
    let base_w = if show_filters || show_tree { WIDE_LIST_W } else { crate::ui_kit::LIST_W };
    let width = base_w.min(screen.width());
    let w = (width - margins.x).max(0.0);
    let (chip_rects, filter_bar_h) = layout_chips(ctx, w, &chip_font, t.text, &chips);
    let header = 22.0;
    let row_height = t.control_height + t.space_2;
    let gap = vec2(12.0, 12.0);
    let at = pos2(p.at.x.clamp(screen.left(), screen.right()), p.at.y.clamp(screen.top(), screen.bottom()));
    let rows_height = display_rows.len() as f32 * row_height;
    let overhead = header + filter_bar_h + margins.y;
    let scroll_height = (screen.height() - overhead).max(0.0);
    let size = vec2(width, overhead + rows_height.min(scroll_height));

    let mut hovered = None;
    let mut hovered_occ: Option<Vec<u64>> = None;
    let mut picked = None;
    let mut picked_occ: Option<Vec<u64>> = None;
    let mut next_filter: Option<Option<Category>> = None;
    let mut toggled_group: Option<String> = None;

    let resp = Container::new(ctx, Surface::Popup)
        .area(egui::Id::unique("sc_select_other"))
        .fixed_pos(crate::context_menu::place(at, gap, size, screen))
        .constrain(true)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            // Area remembers the preceding list's size, which must not limit a longer list.
            ui.set_max_height(size.y);
            crate::ui_kit::Menu::show(ui, width, |ui| {
                // Header: title (+ total when capped).
                let (r, _) = ui.allocate_exact_size(vec2(w, header), Sense::hover());
                let title = solidcraft_ui_text::tr_label("Select Other").to_uppercase();
                let title = if p.sheet.is_none() && p.total > p.rows.len() { format!("{title} · {} / {}", p.rows.len(), p.total) } else { title };
                ui.painter().text(pos2(r.left() + 8.0, r.center().y), Align2::LEFT_CENTER, title, FontId::proportional(t.font_panel), t.text_dim);

                // Category filter chips bar (shown when 2+ categories are present).
                if show_filters && filter_bar_h > 0.0 {
                    let (bar_rect, _) = ui.allocate_exact_size(vec2(w, filter_bar_h), Sense::hover());
                    for cr in &chip_rects {
                        let Some(chip) = chips.get(cr.spec_idx) else { continue };
                        let rect = Rect::from_min_size(bar_rect.min + cr.offset, cr.size);
                        let chip_resp = ui.interact(rect, ui.scope_id().with(&chip.handle), Sense::click());
                        crate::scenario::publish_handle(&chip.handle, rect.center());
                        let (fill, stroke, ink) = if chip.active {
                            (t.accent_soft, Stroke::new(1.0, t.accent), t.text)
                        } else if chip_resp.hovered() {
                            (t.hover, Stroke::new(1.0, t.border), t.text)
                        } else {
                            (t.panel_header, Stroke::new(1.0, t.border), t.text_dim)
                        };
                        ui.painter().rect(rect, t.radius_sm, fill, stroke, StrokeKind::Inside);
                        ui.painter().text(rect.center(), Align2::CENTER_CENTER, &chip.text, chip_font.clone(), ink);
                        if chip_resp.clicked() {
                            next_filter = Some(if chip.active && chip.filter.is_some() { None } else { chip.filter });
                        }
                    }
                    let y = bar_rect.bottom() - 1.0;
                    ui.painter().line_segment([pos2(bar_rect.left() + 4.0, y), pos2(bar_rect.right() - 4.0, y)], Stroke::new(1.0, t.border));
                }

                // Scrollable item / tree list.
                egui::ScrollArea::vertical().min_scrolled_height(0.0).max_height(scroll_height).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for drow in &display_rows {
                        match drow {
                            DisplayRow::Group { key, name, icon, depth, count, collapsed, occurrence_path } => {
                                let (r, row_resp) = ui.allocate_exact_size(vec2(w, row_height), Sense::hover());
                                let base_x = tree_row_base_x(r, *depth);
                                let chev_rect = Rect::from_min_size(pos2(base_x, r.top()), vec2(16.0, row_height));
                                let chev_resp = ui.interact(chev_rect, ui.scope_id().with(("select_other_group_chev", key)), Sense::click());
                                crate::scenario::publish_handle(&format!("select_other:toggle:{key}"), chev_rect.center());
                                let mut toggle_clicked = false;
                                if chev_resp.clicked() {
                                    toggled_group = Some(key.clone());
                                    toggle_clicked = true;
                                }

                                let selectable_occ = if !p.dialog { occurrence_path.as_ref() } else { None };
                                let icon_cx = base_x + 23.0;
                                let click_rect = Rect::from_min_max(pos2(icon_cx - 8.0, r.top()), r.max);
                                let resp = ui.interact(click_rect, ui.scope_id().with(("select_other_group", key)), Sense::click());
                                crate::scenario::publish_handle(&format!("select_other:group:{key}"), click_rect.center());
                                if resp.hovered() {
                                    if let Some(occ_path) = selectable_occ {
                                        hovered_occ = Some(occ_path.clone());
                                    }
                                    ui.painter().rect_filled(r.shrink2(vec2(2.0, 1.0)), t.radius_sm, t.hover);
                                } else if row_resp.hovered() && !toggle_clicked {
                                    ui.painter().rect_filled(r.shrink2(vec2(2.0, 1.0)), t.radius_sm, t.hover);
                                }
                                crate::ui_kit::disclosure(
                                    ui.painter(),
                                    chev_rect.center(),
                                    !*collapsed,
                                    if chev_resp.hovered() { t.text } else { t.text_dim },
                                );
                                let icon_alpha =
                                    if selectable_occ.is_some() { f32::from(t.icon.a()) / 255.0 } else { (f32::from(t.icon.a()) / 255.0) * 0.85 };
                                crate::icons::paint_icon(
                                    ui.painter(),
                                    Rect::from_center_size(pos2(icon_cx, r.center().y), vec2(15.0, 15.0)),
                                    icon,
                                    icon_alpha,
                                );
                                let count_text = count.to_string();
                                let count_font = FontId::proportional(t.font_small);
                                let count_w = ui.fonts_mut(|f| f.layout_no_wrap(count_text.clone(), count_font.clone(), t.text_dim).size().x);
                                ui.painter().text(pos2(r.right() - 8.0, r.center().y), Align2::RIGHT_CENTER, &count_text, count_font, t.text_dim);
                                let text_rect = Rect::from_min_max(
                                    pos2(base_x + 36.0, r.top()),
                                    pos2((r.right() - count_w - 14.0).max(base_x + 36.0), r.bottom()),
                                );
                                let text_color = if selectable_occ.is_some() { t.text } else { t.text_dim };
                                let elided = paint_elided_label(ui, text_rect, r.center().y, name, FontId::proportional(t.font_button), text_color);
                                let resp = if elided { resp.backing_on_hover_text(name) } else { resp };
                                if resp.clicked() && !toggle_clicked {
                                    if let Some(occ_path) = selectable_occ {
                                        picked_occ = Some(occ_path.clone());
                                    } else {
                                        toggled_group = Some(key.clone());
                                    }
                                }
                            }
                            DisplayRow::Item { row_idx, label, tooltip, icon, depth, toggle } => {
                                let (r, row_resp) = ui.allocate_exact_size(vec2(w, row_height), Sense::hover());
                                let (icon_cx, text_left, toggle_clicked) = if show_tree {
                                    let base_x = tree_row_base_x(r, *depth);
                                    let mut tclick = false;
                                    if let Some((key, collapsed, _)) = toggle {
                                        let chev_rect = Rect::from_min_size(pos2(base_x, r.top()), vec2(16.0, row_height));
                                        let chev_resp = ui.interact(chev_rect, ui.scope_id().with(("select_other_chev", key)), Sense::click());
                                        crate::scenario::publish_handle(&format!("select_other:toggle:{key}"), chev_rect.center());
                                        crate::ui_kit::disclosure(
                                            ui.painter(),
                                            chev_rect.center(),
                                            !*collapsed,
                                            if chev_resp.hovered() { t.text } else { t.text_dim },
                                        );
                                        if chev_resp.clicked() {
                                            toggled_group = Some(key.clone());
                                            tclick = true;
                                        }
                                    }
                                    (base_x + 23.0, base_x + 36.0, tclick)
                                } else {
                                    (r.left() + 16.0, r.left() + 32.0, false)
                                };

                                let click_left = if show_tree && toggle.is_some() { icon_cx - 8.0 } else { r.left() };
                                let click_rect = Rect::from_min_max(pos2(click_left, r.top()), r.max);
                                let resp = ui.interact(click_rect, ui.scope_id().with(("select_other_row", *row_idx)), Sense::click());
                                crate::scenario::publish_handle(&format!("select_other:{row_idx}"), click_rect.center());
                                if resp.hovered() {
                                    hovered = Some(*row_idx);
                                    ui.painter().rect_filled(r.shrink2(vec2(2.0, 1.0)), t.radius_sm, t.hover);
                                } else if row_resp.hovered() && !toggle_clicked {
                                    // Subtle hover feedback when pointer is over the chevron of a selectable parent.
                                    ui.painter().rect_filled(r.shrink2(vec2(2.0, 1.0)), t.radius_sm, t.hover);
                                }
                                crate::icons::paint_icon(
                                    ui.painter(),
                                    Rect::from_center_size(pos2(icon_cx, r.center().y), vec2(16.0, 16.0)),
                                    icon,
                                    f32::from(t.icon.a()) / 255.0,
                                );
                                let text_right = if let Some((_, _, child_count)) = toggle {
                                    let count_text = child_count.to_string();
                                    let count_font = FontId::proportional(t.font_small);
                                    let count_w = ui.fonts_mut(|f| f.layout_no_wrap(count_text.clone(), count_font.clone(), t.text_dim).size().x);
                                    ui.painter().text(pos2(r.right() - 8.0, r.center().y), Align2::RIGHT_CENTER, &count_text, count_font, t.text_dim);
                                    (r.right() - count_w - 14.0).max(text_left)
                                } else {
                                    (r.right() - 8.0).max(text_left)
                                };
                                // Names can be wider than the list. Keep one line inside the row and
                                // expose the full name on hover, as the browser tree does.
                                let text_rect = Rect::from_min_max(pos2(text_left, r.top()), pos2(text_right, r.bottom()));
                                let elided = paint_elided_label(ui, text_rect, r.center().y, label, FontId::proportional(t.font_button), t.text);
                                let resp = if elided { resp.backing_on_hover_text(tooltip) } else { resp };
                                if resp.clicked() && !toggle_clicked {
                                    picked = Some(*row_idx);
                                }
                            }
                        }
                    }
                });
            });
        });
    crate::scenario::publish_rect("select_other", resp.response.rect);
    if let Some(pop) = app.viewport.select_other.popup.as_mut() {
        let mut changed = false;
        if pop.hovered != hovered {
            pop.hovered = hovered;
            changed = true;
        }
        if pop.hovered_occurrence != hovered_occ {
            pop.hovered_occurrence = hovered_occ;
            changed = true;
        }
        if let Some(f) = next_filter {
            pop.filter = f;
            pop.hovered = None;
            pop.hovered_occurrence = None;
            changed = true;
        }
        if let Some(key) = toggled_group {
            if !pop.collapsed.remove(&key) {
                pop.collapsed.insert(key);
            }
            changed = true;
        }
        if changed {
            ctx.request_repaint();
        }
    }
    let (pressed, pointer, mods) = ctx.input(|i| (i.pointer.any_pressed(), i.pointer.interact_pos(), i.modifiers));
    if let Some(i) = picked {
        let held = Held::from_modifiers(mods);
        let (add, toggle) = crate::tool_modifiers::selection_click(held, app.preferences.selection_shift_add_only);
        if p.sheet.is_some() {
            let _ = choose_on_sheet(app, i, add, toggle);
        } else {
            let _ = choose(app, i, add, toggle);
        }
    } else if let Some(path) = picked_occ {
        let held = Held::from_modifiers(mods);
        let (add, toggle) = crate::tool_modifiers::selection_click(held, app.preferences.selection_shift_add_only);
        choose_occurrence(app, path, add, toggle);
    } else if pressed && !pointer.is_some_and(|q| resp.response.rect.contains(q)) {
        // A press elsewhere only closes the list.
        close(app);
        // The model view doesn't click with it either; a sheet takes no press while a list is open.
        app.viewport.select_other.held = p.sheet.is_none();
    }
}

#[cfg(test)]
#[path = "select_other_tests.rs"]
mod tests;
