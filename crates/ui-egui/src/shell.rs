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

/// The side of the viewport command dialogs dock against, from Preferences.
pub(crate) fn dialog_side(app: &SolveApp) -> crate::frame::Side {
    app.preferences.dialog_side.frame_side()
}

/// Free workspace bounds for a command dialog docked on `side`:
/// - `Right`: clears any right-side Sketch Palette (`editor_space`).
/// - `Left`: clears left-side panels (Browser, History, Sketch Options) so the dialog opens immediately to their right.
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
            .map_or(content.top(), |l| if l.axis_view.is_positive() { l.axis_view.bottom().min(bottom) } else { content.top() })
            .min((bottom - 360.0).max(content.top()))
    } else {
        (viewport.top() + crate::viewport::AXIS_VIEW_CLEARANCE).min((bottom - 360.0).max(viewport.top()))
    }
}

/// Top y-coordinate for command and floating dialogs governed by `dialog_side`.
pub(crate) fn dialog_top(app: &SolveApp, viewport: Rect, bottom: f32, side: crate::frame::Side) -> f32 {
    if side == crate::frame::Side::Left { tool_drag_rect(app, content_rect(app, viewport)).top() } else { panel_top(app, viewport, bottom, side) }
}

#[cfg(test)]
#[path = "shell_tests.rs"]
mod tests;
