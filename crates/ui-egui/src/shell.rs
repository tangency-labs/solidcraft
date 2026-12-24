//! Transient shell geometry shared by automation, drawing and viewport occlusion.
use crate::ui_kit::{Container, Surface, within};
use egui::{Rect, pos2};

use crate::SolveApp;
use solidcraft_theme::Tokens;

/// Shell panels measured after drawing the full-bleed viewport. No design or preferences data.
#[derive(Default)]
pub(crate) struct State {
    /// Per-window Render view state; neither preferences nor document data.
    pub render_focus: bool,
    pub cards: Vec<Rect>,
    /// Pop-out ribbon pixels shield input but never take space from the views or controls.
    pub ribbon_overlay: Option<Rect>,
    /// The pop-out bar, grip and caption controls also shield input independently of layout.
    pub top_bar_overlays: [Option<Rect>; 3],
    /// Actual workspace overlays above the panel host.
    pub workspace_panels: std::collections::BTreeMap<&'static str, Rect>,
    pub browser: Option<Rect>,
    pub history: Option<Rect>,
    pub content: Option<Rect>,
    /// The status bar along the window's bottom edge, while it is shown (#7243).
    pub status_bar: Option<Rect>,
    /// What the window's size takes from the main window's parts.
    pub small_window: crate::small_window::Fit,
}

/// Register the actual card, so fitting and pointer shielding use the same rectangle.
pub(crate) fn register_panel(app: &mut SolveApp, id: &'static str, rect: Option<Rect>) {
    let rect = rect.filter(|_| !crate::render_ui::focused(app) || !id.starts_with("render:") || id == "render:focus:exit");
    if let Some(rect) = rect.filter(|r| r.is_finite() && r.is_positive()) {
        app.shell.workspace_panels.insert(id, rect);
    } else {
        app.shell.workspace_panels.remove(id);
    }
}

/// Shared workspace-card bounds below the ribbon and above a floating bottom strip.
pub(crate) fn panel_bounds(app: &SolveApp, mut available: Rect) -> Rect {
    for card in &app.shell.cards {
        available.min.y = within(card.bottom(), available.top(), available.bottom());
    }
    if crate::render_workspace::active(app) {
        let gap = crate::ui_kit::StageBar::gap(app.ui.layout);
        let bottom = app.shell.cards.iter().map(|r| r.bottom()).fold(available.top() - gap, f32::max);
        available.min.y = (bottom + gap).min(available.bottom());
    }
    available
}

/// One source of occlusion for navigation, picking and overlays.
pub(crate) fn covered_rects(app: &SolveApp) -> Vec<Rect> {
    occluding_rects(app, false, false, true)
}

/// Actual persistent workspace footprints for the shared host. Transient menus
/// remain input shields, without becoming targets for framing or control placement.
pub(crate) fn host_usable(app: &SolveApp) -> solidcraft_engine::panels::PanelResult<crate::panel_runtime::HostUsableRegion> {
    host_usable_in(app, None)
}

/// Use the shared window obstacles, with controls constrained to one tiled view.
pub(crate) fn host_usable_in(
    app: &SolveApp,
    viewport: Option<Rect>,
) -> solidcraft_engine::panels::PanelResult<crate::panel_runtime::HostUsableRegion> {
    host_usable_with(app, viewport, true)
}

/// The same region without the floating dialogs: the view's own controls keep their place
/// under a dialog, which covers them as it covers the rest of the view (#24928). The dialogs
/// that take the view's full height ([`navigator_clears`]) still move them aside.
pub(crate) fn host_usable_under_windows(
    app: &SolveApp,
    viewport: Option<Rect>,
) -> solidcraft_engine::panels::PanelResult<crate::panel_runtime::HostUsableRegion> {
    host_usable_with(app, viewport, false)
}

fn host_usable_with(
    app: &SolveApp,
    viewport: Option<Rect>,
    with_windows: bool,
) -> solidcraft_engine::panels::PanelResult<crate::panel_runtime::HostUsableRegion> {
    use crate::panel_runtime::{MAX_USABLE_OBSTACLES, egui_rect, logical_rect, resolve_usable_region};
    use solidcraft_engine::panels::{Rule, error};
    let frame = app.universal_panel_frame().ok_or_else(|| error(Rule::Lifecycle, "universal host geometry is unavailable"))?;
    let windows = app.viewport.host_windows.as_ref().ok_or_else(|| error(Rule::CollectionLimit, "persistent window footprint limit"))?;
    let mut obstacles = frame.layout.usable.obstacles.clone();
    let clears = if with_windows { Vec::new() } else { navigator_clears(app) };
    for bounds in occluding_rects(app, true, false, false)
        .into_iter()
        .chain(windows.iter().copied().filter(|_| with_windows))
        .chain(clears)
        .chain(app.viewport.host_confirm)
    {
        if !bounds.is_positive() || !bounds.is_finite() || !bounds.intersect(egui_rect(frame.layout.render_domain)).is_positive() {
            continue;
        }
        let bounds = logical_rect(bounds);
        bounds.validate()?;
        if !obstacles.contains(&bounds) {
            if obstacles.len() >= MAX_USABLE_OBSTACLES {
                return Err(error(Rule::CollectionLimit, "effective usable-space obstacle limit"));
            }
            obstacles.push(bounds);
        }
    }
    let domain = viewport.map_or(frame.layout.render_domain, |rect| logical_rect(rect.intersect(egui_rect(frame.layout.render_domain))));
    resolve_usable_region(domain, &obstacles)
}

/// The open dialog the view's axis view and controls move left of rather than sit under, with
/// the Endplate Connector's Edit Plate window: one that takes the view's full height
/// ([`crate::dialogs::takes_full_height`]). Nothing for any other dialog.
pub(crate) fn navigator_clears(app: &SolveApp) -> Vec<Rect> {
    if !app.dialog.as_ref().is_some_and(|d| crate::dialogs::takes_full_height(&d.kind)) {
        return Vec::new();
    }
    app.viewport
        .dialog_rect
        .filter(|rect| dialog_side(app) != crate::frame::Side::Left || app.viewport.rect.is_none_or(|view| rect.center().x >= view.center().x))
        .into_iter()
        .chain(crate::end_plate_canvas::window_rect(app))
        .collect()
}

fn occluding_rects(app: &SolveApp, fitting: bool, input: bool, include_confirm: bool) -> Vec<Rect> {
    let mut rects = Vec::new();
    if let Some(frame) = app.universal_panel_frame() {
        let regions = if input { &frame.layout.input } else { &frame.layout.occlusion };
        rects.extend(regions.iter().copied().map(crate::panel_runtime::egui_rect));
        if !fitting {
            rects.extend(frame.menu_bounds.map(crate::panel_runtime::egui_rect));
            rects.extend(frame.owned_overlays.iter().map(|region| crate::panel_runtime::egui_rect(region.bounds)));
        }
    }
    rects.extend(app.shell.workspace_panels.iter().filter(|(id, _)| !fitting || **id != "render:selection").map(|(_, rect)| *rect));
    rects.extend(crate::drawing_workspace::covered_rects(app));
    rects.extend(app.shell.cards.iter().copied());
    if !fitting {
        rects.extend(app.shell.ribbon_overlay);
        rects.extend(app.shell.top_bar_overlays.into_iter().flatten());
    }
    rects.extend(app.viewport.palette_rect);
    // Persistent feature windows come from the host's window ledger. This cache also
    // receives transient warnings, so include it only when checking input shields.
    if !fitting {
        rects.extend(app.viewport.dialog_rect);
        rects.extend(crate::end_plate_canvas::window_rect(app));
    }
    if include_confirm {
        rects.extend(crate::view_confirm::rect(app));
    }
    rects.extend(app.shell.status_bar.filter(|_| crate::status_bar::shown(app)));
    rects.extend(app.shell.small_window.buttons);
    rects.retain(|r| r.is_finite() && r.is_positive());
    rects
}

pub(crate) fn covered(app: &SolveApp, p: egui::Pos2) -> bool {
    occluding_rects(app, false, true, true).iter().any(|r| r.contains(p))
}

/// Whether `p` is over a workspace panel (the Browser, the Bill of Materials, History) with no
/// card, ribbon, top bar overlay, dialog, floating window or status bar in front of it there.
pub(crate) fn over_panel(app: &SolveApp, p: egui::Pos2) -> bool {
    let regions = app.universal_panel_frame().map(|f| f.layout.input.iter().copied().map(crate::panel_runtime::egui_rect).collect::<Vec<_>>());
    let panel = regions.unwrap_or_default().iter().chain(app.shell.workspace_panels.values()).any(|r| r.contains(p));
    let fronts = [app.shell.ribbon_overlay, app.viewport.dialog_rect, app.shell.status_bar.filter(|_| crate::status_bar::shown(app))];
    let windows = app.viewport.host_windows.iter().flatten();
    let in_front = app.shell.cards.iter().chain(fronts.iter().flatten()).chain(app.shell.top_bar_overlays.iter().flatten()).chain(windows);
    panel && !in_front.into_iter().any(|r| r.contains(p))
}

/// The full workspace remains the anchor for independent controls.
pub(crate) fn content_rect(app: &SolveApp, viewport: Rect) -> Rect {
    // The content kept from the last frame can lie outside a viewport that has shrunk or moved
    // since (a resize, a new scale): the intersection is then turned inside out, its min past
    // its max. The viewport stands in for it.
    let content = app.shell.content.unwrap_or(viewport).intersect(viewport);
    if content.is_positive() { content } else { viewport }
}

/// The shared host supplies the free workspace bounds when a layout is available.
pub(crate) fn workspace_content(app: &SolveApp, content: Rect) -> Rect {
    let mut content = app
        .universal_panel_frame()
        .and_then(|frame| frame.layout.viewport)
        .map_or(content, |rect| crate::panel_runtime::egui_rect(rect).intersect(content));
    // The drawing's properties panel takes its side of the sheet's room.
    if let Some(settings) = crate::drawing_workspace::settings_rect(app) {
        let gap = Container::for_layout(app.ui.layout, Surface::Panel).gap();
        if app.preferences.drawing_panel_side == "left" {
            content.min.x = (settings.right() + gap).clamp(content.left(), content.right());
        } else {
            content.max.x = (settings.left() - gap).clamp(content.left(), content.right());
        }
    }
    content
}

/// Keep bottom readouts above the current shared-host bottom panels and the status bar.
pub(crate) fn bottom_readout_rect(app: &SolveApp, viewport: Rect) -> Rect {
    bottom_readout(app, viewport, None)
}

/// [`bottom_readout_rect`] for a card over `column` (x range): only bottom panels under it count.
pub(crate) fn bottom_readout_under(app: &SolveApp, viewport: Rect, column: egui::Rangef) -> Rect {
    bottom_readout(app, viewport, Some(column))
}

fn bottom_readout(app: &SolveApp, mut viewport: Rect, column: Option<egui::Rangef>) -> Rect {
    use solidcraft_engine::panels::Zone;
    let gap = Tokens::get().space_8;
    // The status bar is window chrome along the bottom edge, so a readout pinned to the view's
    // bottom ends up behind it (#22911); it ends above the bar like above a bottom panel.
    if let Some(bar) = app.shell.status_bar.filter(|_| crate::status_bar::shown(app)) {
        viewport.max.y = within(bar.top() - gap, viewport.top(), viewport.bottom());
    }
    let Some(frame) = app.universal_panel_frame() else { return viewport };
    for section in &frame.layout.sections {
        let bounds = crate::panel_runtime::egui_rect(section.outer);
        if column.is_some_and(|column| bounds.right() <= column.min || bounds.left() >= column.max) {
            continue;
        }
        let is_bottom_history = section.zone == Zone::Floating && section.instance.0 == "history" && bounds.center().y >= viewport.center().y;
        if (section.zone == Zone::Bottom || is_bottom_history) && bounds.intersect(viewport).is_positive() {
            viewport.max.y = within(bounds.top() - gap, viewport.top(), viewport.bottom());
        }
    }
    viewport
}

/// The panels along the left of the shared host this frame: the docked ones and a floating
/// Browser in the left half. Read from the host's layout, which is there before the view paints
/// (`shell.browser` is only filled in after it).
pub(crate) fn left_panels(app: &SolveApp) -> Vec<Rect> {
    use solidcraft_engine::panels::Zone;
    let Some(frame) = app.universal_panel_frame() else { return Vec::new() };
    let middle = app.viewport.rect.map_or(f32::INFINITY, |view| view.center().x);
    frame
        .layout
        .sections
        .iter()
        .filter(|section| {
            let browser = matches!(section.instance.0.as_str(), "browser" | "render-browser");
            section.zone == Zone::Left || (section.zone == Zone::Floating && browser)
        })
        .map(|section| crate::panel_runtime::egui_rect(section.outer))
        .filter(|bounds| bounds.is_positive() && bounds.center().x < middle)
        .collect()
}

/// Tool sheets may cover Browser and History, while shell chrome and Assistant stay clear.
/// Assistant's outside-rail exception stays in its owner.
pub(crate) fn tool_drag_rect(app: &SolveApp, placement: Rect) -> Rect {
    let gap = Container::for_layout(app.ui.layout, Surface::Feature).gap();
    let mut bounds = crate::agent_chat::tool_space(app, app.viewport.rect.unwrap_or(placement));
    for card in app.shell.cards.iter().filter(|r| r.is_finite() && r.is_positive()) {
        bounds.min.y = within(card.bottom() + gap, bounds.top(), bounds.bottom());
    }
    bounds
}

/// Keep a newly opened editor beside the visible Sketch Options panel.
pub(crate) fn editor_space(app: &SolveApp, mut viewport: Rect) -> Rect {
    if let Some(palette) = app.viewport.palette_rect
        && palette.intersects(viewport)
        && palette.center().x >= viewport.center().x
    {
        let gap = Container::for_layout(app.ui.layout, Surface::Feature).gap();
        let right = palette.left() - gap;
        if right > viewport.center().x {
            viewport.max.x = viewport.right().min(right);
        }
    }
    viewport
}

/// How far outside the target edge a dialog dragged from the other side snaps to it.
const DIALOG_CROSS_SNAP_OUT: f32 = 48.0;
/// How far past the target edge (overlapping the Browser or past the view edge) a cross-side drag still snaps.
const DIALOG_CROSS_SNAP_OVERLAP: f32 = 64.0;
/// Tighter horizontal/vertical thresholds for re-docking to the side the dialog is already on,
/// so dragging it down along the same edge lets it float smoothly instead of snapping back.
const DIALOG_SAME_SNAP_X: f32 = 24.0;
const DIALOG_SAME_SNAP_Y: f32 = 24.0;

/// Target dock edge and landing rectangle for a command dialog drag-snap.
pub(crate) struct DialogEdgeSnap {
    pub(crate) side: crate::frame::Side,
    pub(crate) landing: Rect,
}

/// The side of the viewport command dialogs dock against, from the unpaged `dialog_side` state.
pub(crate) fn dialog_side(app: &SolveApp) -> crate::frame::Side {
    if app.preferences.dialog_side == "left" { crate::frame::Side::Left } else { crate::frame::Side::Right }
}

/// Persist the side command dialogs dock against (empty string keeps the default right edge).
pub(crate) fn set_dialog_side(app: &mut SolveApp, side: crate::frame::Side) {
    app.preferences.dialog_side = match side {
        crate::frame::Side::Left => "left".into(),
        crate::frame::Side::Right => String::new(),
    };
}

/// Free workspace bounds for a command dialog docked on `side`:
/// - `Right`: clears any right-side Sketch Palette (`editor_space`).
/// - `Left`: clears left-side panels (Browser, History, Sketch Options) so the dialog sits beside them.
pub(crate) fn dialog_placement(app: &SolveApp, viewport: Rect, side: crate::frame::Side) -> Rect {
    if !viewport.is_finite() || !viewport.is_positive() {
        return viewport;
    }
    let mut placement = editor_space(app, viewport);
    if side == crate::frame::Side::Left {
        let gap = Container::for_layout(app.ui.layout, Surface::Feature).gap();
        let panels = left_panels(app);
        let left_docked = app
            .universal_panel_frame()
            .into_iter()
            .flat_map(|frame| frame.layout.sections.iter())
            .filter(|section| section.zone == solidcraft_engine::panels::Zone::Left)
            .map(|section| crate::panel_runtime::egui_rect(section.outer));
        let palette = app.viewport.palette_rect.filter(|rect| rect.center().x < viewport.center().x);
        let fallback = panels.is_empty().then_some(app.shell.browser).flatten().filter(|b| b.center().x < viewport.center().x);
        for panel in panels.into_iter().chain(left_docked).chain(palette).chain(fallback) {
            if panel.is_positive() && panel.is_finite() && panel.intersects(viewport) {
                placement.min.x = within(panel.right() + gap, placement.left(), placement.right());
            }
        }
    }
    placement
}

/// Maximum width a command dialog anchored at `edge_x` on `side` can take inside `bounds`.
pub(crate) fn dialog_max_width(side: crate::frame::Side, edge_x: f32, bounds: Rect) -> f32 {
    if !bounds.is_finite() || !edge_x.is_finite() {
        return crate::frame::DIALOG_MIN_W;
    }
    match side {
        crate::frame::Side::Right => (edge_x - bounds.left()).max(crate::frame::DIALOG_MIN_W),
        crate::frame::Side::Left => (bounds.right() - edge_x).max(crate::frame::DIALOG_MIN_W),
    }
}

/// Top y-coordinate for command and floating dialogs governed by `dialog_side`.
pub(crate) fn dialog_top(app: &SolveApp, viewport: Rect, bottom: f32, side: crate::frame::Side) -> f32 {
    if side == crate::frame::Side::Left {
        let base = tool_drag_rect(app, content_rect(app, viewport)).top();
        let mut top = base;
        if app.preferences.navigator_position == crate::prefs::NavigatorPosition::TopLeft
            && let Some(axis) = app.viewport.layout.as_ref().map(|l| l.axis_view).filter(|r| r.is_positive() && r.is_finite())
            && axis.right() > viewport.left()
            && axis.left() < viewport.left() + crate::frame::DIALOG_MIN_W
        {
            top = top.max(axis.bottom());
        }
        top.min(bottom).min((bottom - 360.0).max(base))
    } else {
        panel_top(app, viewport, bottom, side)
    }
}

/// Detect whether `dragged` lies within the snap zone beside the Browser (Left) or the view's
/// right edge (Right). Cross-side drags use a generous asymmetric zone; same-side drags use a
/// tight zone near the rest anchor so vertical drags along the same edge float cleanly.
pub(crate) fn dialog_edge_snap(app: &SolveApp, vp: Rect, drag_bounds: Rect, dragged: Rect, full_height: bool) -> Option<DialogEdgeSnap> {
    if !vp.is_finite()
        || !vp.is_positive()
        || !drag_bounds.is_finite()
        || !drag_bounds.is_positive()
        || !dragged.is_finite()
        || !dragged.is_positive()
    {
        return None;
    }
    let left_placement = dialog_placement(app, vp, crate::frame::Side::Left);
    let right_placement = dialog_placement(app, vp, crate::frame::Side::Right);
    let left_x = left_placement.left();
    let right_x = right_placement.right();
    if right_x - left_x < crate::frame::DIALOG_MIN_W {
        return None;
    }
    let top_for = |placement: Rect, side: crate::frame::Side| {
        if full_height { content_rect(app, placement).top() } else { dialog_top(app, placement, placement.bottom(), side) }
    };
    let left_top = top_for(left_placement, crate::frame::Side::Left);
    let right_top = top_for(right_placement, crate::frame::Side::Right);
    let current = dialog_side(app);
    let vertical_overlap = dragged.bottom() >= drag_bounds.top() && dragged.top() <= drag_bounds.bottom();

    let matches = |side: crate::frame::Side, signed_gap: f32, top_y: f32| {
        if current != side {
            (-DIALOG_CROSS_SNAP_OVERLAP..=DIALOG_CROSS_SNAP_OUT).contains(&signed_gap) && vertical_overlap
        } else {
            signed_gap.abs() <= DIALOG_SAME_SNAP_X && (dragged.top() - top_y).abs() <= DIALOG_SAME_SNAP_Y
        }
    };

    let candidates = [
        (crate::frame::Side::Left, dragged.left() - left_x, left_x, left_top),
        (crate::frame::Side::Right, right_x - dragged.right(), right_x, right_top),
    ];
    let (side, _, edge_x, top_y) =
        candidates.into_iter().filter(|(side, gap, _, top_y)| matches(*side, *gap, *top_y)).min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))?;
    let max_w = dialog_max_width(side, edge_x, drag_bounds).min(drag_bounds.width());
    let width = dragged.width().clamp(crate::frame::DIALOG_MIN_W.min(max_w), max_w);
    let height = dragged.height().min((drag_bounds.bottom() - top_y).max(0.0));
    let min_x = match side {
        crate::frame::Side::Left => edge_x,
        crate::frame::Side::Right => edge_x - width,
    };
    Some(DialogEdgeSnap { side, landing: Rect::from_min_size(pos2(min_x, top_y), egui::vec2(width, height)) })
}

/// Paint the live dock landing preview while dragging a command dialog.
pub(crate) fn show_dialog_dock_preview(
    app: &SolveApp,
    ctx: &egui::Context,
    vp: Rect,
    drag_bounds: Rect,
    live_rect: Rect,
    full_height: bool,
    allow_bar_dock: bool,
) {
    if allow_bar_dock
        && let Some(bar) = crate::canvas::nav_bar_in(ctx, drag_bounds)
        && let Some(bar_side) = crate::canvas::BarDock::beside(bar, live_rect, crate::canvas::DIALOG_DOCK_SNAP)
        && let Some(landing) = crate::canvas::dialog_by_bar(bar, drag_bounds, bar_side, live_rect.size())
    {
        let seam = if landing.center().x < bar.center().x { crate::frame::Side::Right } else { crate::frame::Side::Left };
        crate::ui_kit::dialog_dock_preview(ctx, landing, drag_bounds, Some(seam));
        crate::scenario::publish_rect("dialog:snap_preview", landing);
        return;
    }
    if let Some(snap) = dialog_edge_snap(app, vp, drag_bounds, live_rect, full_height) {
        crate::ui_kit::dialog_dock_preview(ctx, snap.landing, drag_bounds, Some(snap.side));
        crate::scenario::publish_rect("dialog:snap_preview", snap.landing);
    }
}

/// Persist the new global dialog side and clear drag offsets when a dialog is dropped in an edge snap zone.
pub(crate) fn try_dialog_edge_drop(
    app: &mut SolveApp,
    ctx: &egui::Context,
    vp: Rect,
    drag_bounds: Rect,
    drag_key: &str,
    dropped: Rect,
    full_height: bool,
) -> bool {
    let Some(snap) = dialog_edge_snap(app, vp, drag_bounds, dropped, full_height) else {
        return false;
    };
    let old_side = dialog_side(app);
    set_dialog_side(app, snap.side);
    crate::frame::set_dock_offset(ctx, drag_key, egui::Vec2::ZERO);
    crate::frame::set_dock_offset(ctx, old_side.dialog_offset_key(), egui::Vec2::ZERO);
    crate::frame::set_dock_offset(ctx, snap.side.dialog_offset_key(), egui::Vec2::ZERO);
    ctx.request_repaint();
    true
}

/// Initial placement for floating editor windows in the shared-panel workspace.
pub(crate) fn floating_editor_anchor(app: &SolveApp, ctx: &egui::Context) -> (egui::Align2, egui::Pos2) {
    let vp = crate::agent_chat::tool_space(app, content_rect(app, app.viewport.rect.unwrap_or_else(|| ctx.content_rect())));
    let side = dialog_side(app);
    let viewport = dialog_placement(app, vp, side);
    let pivot = match side {
        crate::frame::Side::Right => egui::Align2::RIGHT_TOP,
        crate::frame::Side::Left => egui::Align2::LEFT_TOP,
    };
    (pivot, pos2(side.anchor_x(viewport), dialog_top(app, viewport, viewport.bottom(), side)))
}

pub(crate) fn panel_top(app: &SolveApp, viewport: Rect, bottom: f32, side: crate::frame::Side) -> f32 {
    let content = content_rect(app, viewport);
    if side == crate::frame::Side::Right {
        // Both layouts use the measured compass, rather than a legacy fixed-height gap.
        // Reclaim that space on short views while keeping the panel usable.
        app.viewport
            .layout
            .as_ref()
            .map_or(content.top(), |l| {
                let mut top = content.top();
                if l.confirm.is_positive() {
                    top = top.max(l.confirm.bottom());
                }
                if l.axis_view.is_positive() && app.preferences.navigator_position == crate::prefs::NavigatorPosition::TopRight {
                    top = top.max(l.axis_view.bottom());
                }
                top.min(bottom)
            })
            .min((bottom - 360.0).max(content.top()))
    } else {
        (viewport.top() + crate::viewport::AXIS_VIEW_CLEARANCE).min((bottom - 360.0).max(viewport.top()))
    }
}

#[cfg(test)]
#[path = "shell_tests.rs"]
mod tests;
