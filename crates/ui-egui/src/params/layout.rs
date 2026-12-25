//! Responsive width, height, tier hysteresis, and resizable splitter budgeting for the
//! Generation 3 Parameter Manager.
//!
//! Enforces the hard `<= 900 pt` opening width ceiling (`ui_layout` & `window_widths` gates):
//! - Default opening width is `880.0 pt` (`form_card_width * 10 / 3`, matching Preferences).
//! - Layout tiers (`Wide`, `Medium`, `Narrow`) are derived strictly from the card's actual
//!   available content width with `±12 pt` hysteresis so continuous resizing never oscillates.
//! - Wide (`>= 804 pt` initial, exit `< 792 pt`, enter `>= 816 pt`): right-docked contextual
//!   inspector with a user-resizable vertical splitter (`sc_params_split_right`).
//! - Medium (`592..804 pt`): automatically docks the inspector to the bottom with a resizable
//!   horizontal splitter (`sc_params_split_bottom`) capped so the table always retains `>= 55%`
//!   height.
//! - Narrow (`< 592 pt` initial, exit `>= 604 pt`, enter `< 580 pt`): defaults to a collapsed
//!   inspector on first open unless the user explicitly enabled it, preserving full table height.

use solidcraft_theme::Tokens;

/// Default opening width in logical points (`264 * 10 / 3 = 880.0`, 20 pt margin under 900 pt).
pub(crate) const DEFAULT_WIDTH: f32 = 880.0;
/// Minimum usable width when the user resizes the Parameters card (clamped down if viewport is smaller).
pub(crate) const MIN_WIDTH: f32 = 420.0;
/// Hysteresis bounds between Wide (right inspector) and Medium (bottom inspector).
pub(crate) const WIDE_INITIAL_WIDTH: f32 = 804.0;
pub(crate) const WIDE_ENTER_WIDTH: f32 = 816.0;
pub(crate) const WIDE_EXIT_WIDTH: f32 = 792.0;
/// Hysteresis bounds between Medium and Narrow (compact toolbar, collapsed-first inspector).
pub(crate) const NARROW_INITIAL_WIDTH: f32 = 592.0;
pub(crate) const NARROW_ENTER_WIDTH: f32 = 580.0;
pub(crate) const NARROW_EXIT_WIDTH: f32 = 604.0;

/// Minimum table viewport width needed to keep the inline Comment column automatically alongside
/// Unit and Used by without truncation (`Comment` always lives in the Contextual Inspector below this).
pub(crate) const TABLE_COMMENT_MIN_WIDTH: f32 = 1150.0;
/// Table width below which `Used by` moves out of the table into the inspector / row menu so all
/// remaining columns (`Name`, `Expression`, `Value`, `Unit`, `Actions …`) fit without right-edge clipping.
pub(crate) const COMPACT_TABLE_WIDTH: f32 = 684.0;
/// Table width below which `Unit` also moves out of the table into the inspector / row menu.
pub(crate) const NARROW_TABLE_WIDTH: f32 = 520.0;

/// Default right-docked inspector width at `880 pt` opening width (`852 - 240 - 8 = 604 pt` table).
pub(crate) const RIGHT_INSPECTOR_BASE_WIDTH: f32 = 240.0;
pub(crate) const RIGHT_INSPECTOR_MIN_WIDTH_PX: f32 = 216.0;
pub(crate) const RIGHT_INSPECTOR_MAX_WIDTH: f32 = 360.0;
/// Width of the interactive vertical splitter between table and right-docked inspector.
pub(crate) const RIGHT_SPLITTER_WIDTH: f32 = 8.0;
/// Height of the interactive horizontal splitter between table and bottom-docked inspector.
pub(crate) const BOTTOM_SPLITTER_HEIGHT: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum LayoutTier {
    Wide,
    Medium,
    Narrow,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum InspectorDock {
    #[default]
    Hidden,
    Right,
    Bottom,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct LayoutPlan {
    pub tier: LayoutTier,
    pub dock: InspectorDock,
    pub table_width: f32,
    pub table_height: f32,
    pub inspector_width: f32,
    pub inspector_height: f32,
}

/// Resolve the active layout tier from available content width using `±12 pt` hysteresis around
/// both breakpoints so dragging across a threshold never causes frame-to-frame oscillation.
pub(crate) fn resolve_tier(avail_width: f32, previous: Option<LayoutTier>) -> LayoutTier {
    match previous {
        None => {
            if avail_width >= WIDE_INITIAL_WIDTH {
                LayoutTier::Wide
            } else if avail_width >= NARROW_INITIAL_WIDTH {
                LayoutTier::Medium
            } else {
                LayoutTier::Narrow
            }
        }
        Some(LayoutTier::Wide) => {
            if avail_width < NARROW_ENTER_WIDTH {
                LayoutTier::Narrow
            } else if avail_width < WIDE_EXIT_WIDTH {
                LayoutTier::Medium
            } else {
                LayoutTier::Wide
            }
        }
        Some(LayoutTier::Medium) => {
            if avail_width >= WIDE_ENTER_WIDTH {
                LayoutTier::Wide
            } else if avail_width < NARROW_ENTER_WIDTH {
                LayoutTier::Narrow
            } else {
                LayoutTier::Medium
            }
        }
        Some(LayoutTier::Narrow) => {
            if avail_width >= WIDE_ENTER_WIDTH {
                LayoutTier::Wide
            } else if avail_width >= NARROW_EXIT_WIDTH {
                LayoutTier::Medium
            } else {
                LayoutTier::Narrow
            }
        }
    }
}

pub(super) fn split_right_id() -> egui::Id {
    egui::Id::unique("sc_params_split_right")
}

pub(super) fn split_bottom_id() -> egui::Id {
    egui::Id::unique("sc_params_split_bottom")
}

pub(super) fn inspector_pref_id() -> egui::Id {
    egui::Id::unique("sc_params_inspector_pref")
}

pub(super) fn remembered_inspector_pref(ctx: &egui::Context) -> Option<bool> {
    ctx.data_mut(|m| m.get_persisted::<bool>(inspector_pref_id()))
}

pub(super) fn remember_inspector_pref(ctx: &egui::Context, enabled: bool) {
    ctx.data_mut(|m| m.insert_persisted(inspector_pref_id(), enabled));
}

pub(in crate::params_dialog) fn persisted_right_width(ctx: &egui::Context) -> Option<f32> {
    ctx.data_mut(|m| m.get_persisted::<f32>(split_right_id())).filter(|w| w.is_finite() && *w > 0.0)
}

pub(in crate::params_dialog) fn persisted_bottom_height(ctx: &egui::Context) -> Option<f32> {
    ctx.data_mut(|m| m.get_persisted::<f32>(split_bottom_id())).filter(|h| h.is_finite() && *h > 0.0)
}

pub(in crate::params_dialog) fn set_right_width(ctx: &egui::Context, width: Option<f32>) {
    ctx.data_mut(|m| match width {
        Some(w) if w.is_finite() => m.insert_persisted(split_right_id(), w),
        _ => m.remove::<f32>(split_right_id()),
    });
}

pub(in crate::params_dialog) fn set_bottom_height(ctx: &egui::Context, height: Option<f32>) {
    ctx.data_mut(|m| match height {
        Some(h) if h.is_finite() => m.insert_persisted(split_bottom_id(), h),
        _ => m.remove::<f32>(split_bottom_id()),
    });
}

/// Compute the adaptive table + inspector layout for the current content rect, incorporating
/// tier hysteresis and optional user-dragged splitter dimensions.
pub(super) fn compute_layout(
    avail_width: f32,
    avail_height: f32,
    show_inspector: bool,
    previous_tier: Option<LayoutTier>,
    custom_right_width: Option<f32>,
    custom_bottom_height: Option<f32>,
) -> LayoutPlan {
    let t = Tokens::get();
    let tier = resolve_tier(avail_width, previous_tier);
    let total_h = avail_height.clamp(t.control_height * 4.0, 1200.0);
    if !show_inspector {
        return LayoutPlan {
            tier,
            dock: InspectorDock::Hidden,
            table_width: avail_width,
            table_height: total_h,
            inspector_width: 0.0,
            inspector_height: 0.0,
        };
    }
    if tier == LayoutTier::Wide {
        let gap = RIGHT_SPLITTER_WIDTH;
        let min_table = 400.0;
        let max_inspector = (avail_width - min_table - gap).clamp(RIGHT_INSPECTOR_MIN_WIDTH_PX, RIGHT_INSPECTOR_MAX_WIDTH);
        let default_extra = ((avail_width - 1020.0).max(0.0) * 0.25).min(RIGHT_INSPECTOR_MAX_WIDTH - RIGHT_INSPECTOR_BASE_WIDTH);
        let base_inspector = (RIGHT_INSPECTOR_BASE_WIDTH + default_extra).clamp(RIGHT_INSPECTOR_MIN_WIDTH_PX, max_inspector);
        let inspector_width = custom_right_width.unwrap_or(base_inspector).clamp(RIGHT_INSPECTOR_MIN_WIDTH_PX, max_inspector);
        let table_width = (avail_width - inspector_width - gap).max(min_table.min(avail_width - inspector_width - gap).max(240.0));
        LayoutPlan { tier, dock: InspectorDock::Right, table_width, table_height: total_h, inspector_width, inspector_height: total_h }
    } else {
        let gap = BOTTOM_SPLITTER_HEIGHT;
        let min_table_h = (t.control_height * 4.0).min((total_h - gap) * 0.50).max(t.control_height * 2.5);
        let min_inspector_h = (t.control_height * 4.2).min((total_h - min_table_h - gap).max(t.control_height * 2.5));
        let max_inspector_h = (total_h - min_table_h - gap).max(min_inspector_h);
        let default_h = (total_h * 0.38).clamp(t.control_height * 4.8, t.control_height * 6.4).clamp(min_inspector_h, max_inspector_h);
        let inspector_height = custom_bottom_height.unwrap_or(default_h).clamp(min_inspector_h, max_inspector_h);
        let table_height = (total_h - inspector_height - gap).max(min_table_h);
        LayoutPlan { tier, dock: InspectorDock::Bottom, table_width: avail_width, table_height, inspector_width: avail_width, inspector_height }
    }
}

/// Interactive vertical splitter between the table and right-docked inspector.
/// Drag adjusts right inspector width; double-click resets to the automatic responsive width.
pub(super) fn vertical_splitter(ui: &mut egui::Ui, height: f32, current_inspector_w: f32, avail_w: f32) {
    let t = Tokens::get();
    let (rect, response) = ui
        .allocate_exact_size(egui::vec2(RIGHT_SPLITTER_WIDTH, height), egui::Sense::click_and_drag())
        .pipe_cursor(egui::CursorIcon::ResizeHorizontal);
    crate::scenario::publish_target("params:wb:splitter_right", rect);
    let hot = response.hovered() || response.dragged();
    let line_color = if response.dragged() {
        t.accent
    } else if hot {
        t.form_primary.gamma_multiply(0.75)
    } else {
        t.border.gamma_multiply(0.55)
    };
    let cx = rect.center().x;
    let grip_h = if hot { (height * 0.24).clamp(24.0, 56.0) } else { 20.0 };
    let mid_y = rect.center().y;
    ui.painter().vline(cx, (mid_y - grip_h * 0.5)..=(mid_y + grip_h * 0.5), egui::Stroke::new(if hot { 2.5 } else { 1.5 }, line_color));
    if response.double_clicked() {
        set_right_width(ui.ctx(), None);
        ui.ctx().request_repaint();
    } else if response.dragged() {
        let dx = response.drag_delta().x;
        if dx.is_finite() && dx != 0.0 {
            let max_w = (avail_w - 400.0 - RIGHT_SPLITTER_WIDTH).clamp(RIGHT_INSPECTOR_MIN_WIDTH_PX, RIGHT_INSPECTOR_MAX_WIDTH);
            let next = (current_inspector_w - dx).clamp(RIGHT_INSPECTOR_MIN_WIDTH_PX, max_w);
            set_right_width(ui.ctx(), Some(next));
            ui.ctx().request_repaint();
        }
    }
}

/// Interactive horizontal splitter between the table and bottom-docked inspector.
/// Drag adjusts bottom inspector height; double-click resets to automatic responsive height.
pub(super) fn horizontal_splitter(ui: &mut egui::Ui, width: f32, current_inspector_h: f32, avail_h: f32) {
    let t = Tokens::get();
    let (rect, response) = ui
        .allocate_exact_size(egui::vec2(width, BOTTOM_SPLITTER_HEIGHT), egui::Sense::click_and_drag())
        .pipe_cursor(egui::CursorIcon::ResizeVertical);
    crate::scenario::publish_target("params:wb:splitter_bottom", rect);
    let hot = response.hovered() || response.dragged();
    let line_color = if response.dragged() {
        t.accent
    } else if hot {
        t.form_primary.gamma_multiply(0.75)
    } else {
        t.border.gamma_multiply(0.55)
    };
    let cy = rect.center().y;
    let grip_w = if hot { (width * 0.16).clamp(28.0, 64.0) } else { 24.0 };
    let mid_x = rect.center().x;
    ui.painter().hline((mid_x - grip_w * 0.5)..=(mid_x + grip_w * 0.5), cy, egui::Stroke::new(if hot { 2.5 } else { 1.5 }, line_color));
    if response.double_clicked() {
        set_bottom_height(ui.ctx(), None);
        ui.ctx().request_repaint();
    } else if response.dragged() {
        let dy = response.drag_delta().y;
        if dy.is_finite() && dy != 0.0 {
            let min_table_h = (t.control_height * 4.0).min((avail_h - BOTTOM_SPLITTER_HEIGHT) * 0.52).max(t.control_height * 2.5);
            let min_h = (t.control_height * 3.8).min((avail_h - min_table_h - BOTTOM_SPLITTER_HEIGHT).max(t.control_height * 2.5));
            let max_h = (avail_h - min_table_h - BOTTOM_SPLITTER_HEIGHT).max(min_h);
            let next = (current_inspector_h - dy).clamp(min_h, max_h);
            set_bottom_height(ui.ctx(), Some(next));
            ui.ctx().request_repaint();
        }
    }
}

trait CursorExt {
    fn pipe_cursor(self, icon: egui::CursorIcon) -> (egui::Rect, egui::Response);
}

impl CursorExt for (egui::Rect, egui::Response) {
    fn pipe_cursor(self, icon: egui::CursorIcon) -> (egui::Rect, egui::Response) {
        (self.0, self.1.on_hover_cursor(icon))
    }
}
