//! The Configurations table as a shared panel, like Parameters: it docks, floats or opens in a
//! window of its own. The table and its rules are `configurations_ui`'s; this owns the panel's
//! state, the hint above the table and the OK and Cancel footer. Edits go into the design as they
//! are made, so OK and Cancel both close the table.

use super::configuration_rules_ui;
use super::configurations_ui::configurations_rows;
use crate::{SolveApp, ui_kit};

/// The open Configurations panel.
#[derive(Default)]
pub struct ConfigTable {
    new_row: String,
    error: Option<String>,
    rule_editor: configuration_rules_ui::Editor,
    /// The body starts at its top when the panel opens.
    reset_scroll: bool,
    /// The panel host closed the panel: the next frame drops the state.
    closing: bool,
    /// The pass that took the last scroll reset.
    reset_pass: Option<u64>,
}

/// The panel's size when it first opens, before the user moves or resizes it: three form cards
/// wide (264 pt each), as the card was, and tall enough for the table and a rule below it. The
/// panel host keeps it inside the window.
pub(crate) const PANEL_WIDTH: f32 = 792.0;
pub(crate) const PANEL_HEIGHT: f32 = 720.0;

/// Open the table (Configurations on the toolbar, `config.table` or `config.configure`).
pub fn open(app: &mut SolveApp) {
    if !shown(app) {
        app.config_table = Some(ConfigTable { reset_scroll: true, ..Default::default() });
    }
}

/// Whether the Configurations panel is open. A panel the host just closed counts as closed.
pub(crate) fn shown(app: &SolveApp) -> bool {
    app.config_table.as_ref().is_some_and(|c| !c.closing)
}

/// Open or close the panel for the panel host: its close button, or a workspace that hides it.
pub(crate) fn set_shown(app: &mut SolveApp, visible: bool) {
    match app.config_table.as_mut() {
        None if visible => open(app),
        Some(c) if !visible => c.closing = true,
        _ => {}
    }
}

/// Once per frame: the end of a close the panel host asked for.
pub(crate) fn show(app: &mut SolveApp) {
    if app.config_table.as_ref().is_some_and(|c| c.closing) {
        app.config_table = None;
    }
}

/// Draw the panel's body: the hint and the table, which scroll, and the OK and Cancel footer,
/// which stays at the bottom.
pub(crate) fn shared_content(app: &mut SolveApp, ui: &mut egui::Ui) {
    let Some(mut c) = app.config_table.take() else { return };
    if c.closing {
        app.config_table = Some(c);
        return;
    }
    let t = solidcraft_theme::Tokens::get();
    let top = ui.cursor().top();
    let height = ui.available_height().max(0.0);
    let body_height = (height - t.form_footer_height - ui.spacing().item_spacing.y).max(0.0);
    let reset = crate::params_dialog::reset_this_pass(ui.ctx(), &mut c.reset_scroll, &mut c.reset_pass);
    crate::params_dialog::panel_body(ui, "sc_configurations_body", reset, body_height, |ui| {
        ui_kit::text(ui, solidcraft_ui_text::tr_by_id("manage.config_hint"), ui_kit::Text::Hint("manage"));
        configurations_rows(app, ui, &mut c.new_row, &mut c.error, &mut c.rule_editor);
    });
    // The table's cells own Enter: what they leave must not reach the footer's OK.
    ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    let action = ui_kit::footer(ui, "OK", "Cancel", true, ui_kit::Footer::default());
    crate::panel_runtime::report_content_extent(ui, top, height, true);
    if !matches!(action, ui_kit::Action::Ok | ui_kit::Action::Cancel) {
        app.config_table = Some(c);
    }
}
