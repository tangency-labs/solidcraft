//! Context-menu actions for History controls, timeline rows and 2D Timeline options.

use crate::SolveApp;
use crate::context_menu::id_of;
use crate::ui_kit::Item;
use egui::Pos2;
use serde_json::{Value, json};

pub(crate) fn run(app: &mut SolveApp, item: &Item, p: &Value, _bodies: &[String], _at: Pos2) -> bool {
    match item.id.as_str() {
        "ui.pickHistory" => {
            if let Some(id) = id_of(p, "feature") {
                crate::timeline_pick::open(app, id);
            }
        }
        "ui.copyMessage" => {
            if let Some(text) = id_of(p, "feature").and_then(|f| crate::timeline::feature_message(app, f)) {
                crate::edit_clipboard::leave_text(app, text);
            }
        }
        "ui.showNotes" => crate::design_notes_window::open(app, id_of(p, "feature")),
        "ui.deleteFeatures" | "ui.deleteAfterMarker" => {
            let ids: Vec<u64> = p.get("features").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_u64).collect();
            if !ids.is_empty() {
                crate::timeline::delete_features(app, ids);
            }
        }
        "ui.historyPlayButton" => {
            if let Err(e) = crate::prefs::set(app, &json!({ "history_play_button": p["show"] })) {
                app.set_status(e, true);
            }
        }
        "ui.historyTransport" => {
            if let Some(control) = crate::ui_kit::HistoryTransport::WITH_PLAY.into_iter().find(|c| Some(c.id()) == p["control"].as_str()) {
                crate::timeline::run_transport(app, control);
            }
        }
        "ui.historyShowHidden" => app.tree.history_show_hidden = p["show"].as_bool().unwrap_or(false),
        "ui.historyClear" => crate::timeline::clear_history(app),
        "ui.timeline2dCellDots" | "ui.timeline2dActivation" | "ui.timeline2dUnsuppress" => {
            let (field, value) = match item.id.as_str() {
                "ui.timeline2dCellDots" => ("timeline_2d_cell_dots", &p["on"]),
                "ui.timeline2dActivation" => ("timeline_2d_component_activation", &p["on"]),
                _ => ("timeline_2d_unsuppress_mode", &p["mode"]),
            };
            if let Err(e) = crate::prefs::set(app, &json!({ field: value })) {
                app.set_status(e, true);
            }
        }
        _ => return false,
    }
    true
}
