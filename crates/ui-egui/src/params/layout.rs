//! Responsive width and dock budgeting for Generation 3 Parameter Manager.
//!
//! Enforces the hard `<= 900 pt` opening width ceiling (`ui_layout` & `window_widths` gates):
//! - Default opening width is `880.0 pt` (`form_card_width * 10 / 3`, matching Preferences).
//! - On initial open (no parameter selected), the inspector stays hidden so the table receives
//!   the full inner width (`~856 pt`) with `Comment`, `Unit`, and `Used by` all visible.
//! - Once a parameter is selected at `avail >= 840.0 pt`, the inspector docks to the Right
//!   (`252 pt`, expanding smoothly up to `300 pt` on wide drag-resized cards) while `Comment`
//!   yields cleanly into the inspector so `Name`, `Expression`, `Value`, `Unit`, and `Used by`
//!   stay unclipped inside `880 pt`.
//! - Below `840.0 pt` (laptop / narrow windows), the inspector docks automatically to the Bottom.

use solidcraft_theme::Tokens;

/// Default opening width in logical points (`264 * 10 / 3 = 880.0`, 20 pt margin under 900 pt).
pub(crate) const DEFAULT_WIDTH: f32 = 880.0;
/// Inner width threshold at which the contextual inspector docks on the right instead of bottom.
pub(crate) const RIGHT_INSPECTOR_MIN_WIDTH: f32 = 820.0;
/// Minimum table viewport width needed to keep the inline Comment column alongside Unit/Used by.
pub(crate) const TABLE_COMMENT_MIN_WIDTH: f32 = 720.0;
/// Width below which Unit and Comment move out of the table into the row menu / bottom inspector.
/// At `sc_params_width = 520 pt`, table viewport width is ~472 pt (`< 520`); at `880 pt` with
/// the Right inspector open, table viewport width is ~556 pt (`>= 520`, keeping Unit & Used by).
pub(crate) const NARROW_TABLE_WIDTH: f32 = 520.0;
/// Fixed width for the `Type ▾` dropdown button so counts never jitter adjacent controls.
pub(crate) const TYPE_FILTER_WIDTH: f32 = 120.0;
/// Right-docked inspector width at default opening size (`856 - 252 - 8 = 596 pt` table).
pub(crate) const RIGHT_INSPECTOR_BASE_WIDTH: f32 = 252.0;
/// Maximum right-docked inspector width on wide drag-resized windows (`>= 1,100 pt`).
pub(crate) const RIGHT_INSPECTOR_MAX_WIDTH: f32 = 300.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum InspectorDock {
    #[default]
    Hidden,
    Right,
    Bottom,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct LayoutPlan {
    pub dock: InspectorDock,
    pub table_width: f32,
    pub table_height: f32,
    pub inspector_width: f32,
    pub inspector_height: f32,
}

pub(super) fn compute_layout(avail_width: f32, avail_height: f32, show_inspector: bool) -> LayoutPlan {
    let t = Tokens::get();
    let total_h = avail_height.clamp(t.control_height * 4.0, 960.0);
    if !show_inspector {
        return LayoutPlan {
            dock: InspectorDock::Hidden,
            table_width: avail_width,
            table_height: total_h,
            inspector_width: 0.0,
            inspector_height: 0.0,
        };
    }
    if avail_width >= RIGHT_INSPECTOR_MIN_WIDTH {
        let gap = t.space_8;
        let extra = ((avail_width - 1040.0).max(0.0) * 0.25).min(RIGHT_INSPECTOR_MAX_WIDTH - RIGHT_INSPECTOR_BASE_WIDTH);
        let inspector_width = (RIGHT_INSPECTOR_BASE_WIDTH + extra).min((avail_width * 0.34).max(220.0));
        let table_width = (avail_width - inspector_width - gap).max(360.0);
        LayoutPlan { dock: InspectorDock::Right, table_width, table_height: total_h, inspector_width, inspector_height: total_h }
    } else {
        let gap = t.space_6;
        let inspector_height = (t.control_height * if avail_width < 530.0 { 6.2 } else { 5.8 }).min(total_h * 0.48).max(t.control_height * 4.0);
        let table_height = (total_h - inspector_height - gap).max(t.control_height * 3.0);
        LayoutPlan { dock: InspectorDock::Bottom, table_width: avail_width, table_height, inspector_width: avail_width, inspector_height }
    }
}
