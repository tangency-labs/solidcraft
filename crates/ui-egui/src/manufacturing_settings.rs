//! The Manufacturing entry of Document Settings (#21070, RFC 0023): the design's fabrication mode
//! (none, FDM, CNC) and the FDM settings (print direction, layer height), which the design
//! saves. OK applies them through `intent.mode.set` and `intent.settings.set` (each one undo
//! step); Cancel and the close button change nothing. Whether the view shows the manufacturing
//! intent is not here: it is a view toggle (the display menu of the viewer toolbar) and is not
//! saved.

use serde_json::json;
use solidcraft_engine::doc::FabricationMode;

use crate::SolveApp;
use crate::ui_kit::{self, choice_row, expr_row};

/// The directions offered, as the layers' up: +Z first (the design default). A design direction
/// that is none of them is kept as it is.
const AXES: &[[f64; 3]] = &[[0.0, 0.0, 1.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0]];

/// What is being typed; the settings themselves live in the document.
pub struct ManufacturingSettings {
    /// The design the window was opened for: it closes when another is shown.
    uid: u64,
    /// An index into [`FabricationMode::ALL`].
    mode: usize,
    /// The layer height as typed ("0.2 mm").
    layer_height: String,
    /// An index into [`AXES`], or `AXES.len()` for the design's own direction.
    direction: usize,
    /// The last refusal.
    error: Option<String>,
}

/// Open the window on the design's current settings.
pub fn open(app: &mut SolveApp) {
    let intent = &app.session.doc.manufacturing_intent;
    let mode = FabricationMode::ALL.iter().position(|m| *m == intent.mode).unwrap_or(0);
    let direction = AXES.iter().position(|a| *a == intent.fdm.direction).unwrap_or(AXES.len());
    app.manufacturing_settings =
        Some(ManufacturingSettings { uid: app.session.uid, mode, layer_height: format!("{} mm", intent.fdm.layer_height), direction, error: None });
}

/// Close it, changing nothing.
pub fn close(app: &mut SolveApp) {
    app.manufacturing_settings = None;
}

/// Apply the edits; the window stays open with the reason when they are refused.
fn apply(app: &mut SolveApp, d: &mut ManufacturingSettings) -> bool {
    let mode = FabricationMode::ALL.get(d.mode).copied().unwrap_or_default();
    if mode != app.session.doc.fabrication_mode()
        && let Err(e) = app.run("intent.mode.set", json!({"mode": mode.name()}))
    {
        d.error = Some(e);
        return false;
    }
    if mode == FabricationMode::Fdm {
        let Ok(layer) = d.layer_height.trim().trim_end_matches("mm").trim().parse::<f64>() else {
            d.error = Some(solidcraft_ui_text::tr_by_id("error.intent_layer").to_string());
            return false;
        };
        let direction = AXES.get(d.direction).copied().unwrap_or(app.session.doc.manufacturing_intent.fdm.direction);
        let fdm = &app.session.doc.manufacturing_intent.fdm;
        if (direction != fdm.direction || layer != fdm.layer_height)
            && let Err(e) = app.run("intent.settings.set", json!({"mode": "fdm", "direction": direction, "layer_height": layer}))
        {
            d.error = Some(e);
            return false;
        }
    }
    true
}

/// Draw the window when it is open. Called once per frame.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut d) = app.manufacturing_settings.take() else { return };
    if d.uid != app.session.uid {
        return;
    }
    let title = solidcraft_ui_text::tr_by_id("ui.intent.manufacturing");
    let window = ui_kit::Window::new(egui::Id::unique("sc_manufacturing_settings"), "settings", title).fields();
    let (pivot, at) = crate::shell::floating_editor_anchor(app, ctx);
    let window = window.placed(pivot, at);
    let (closed, action) = window.show(ctx, true, |ui| {
        let t = solidcraft_ui_text::tr_by_id;
        choice_row(
            ui,
            t("ui.intent.mode"),
            "manufacturing_mode",
            &mut d.mode,
            &[t("ui.intent.mode_none"), t("ui.intent.mode_fdm"), t("ui.intent.mode_cnc")],
        );
        if FabricationMode::ALL.get(d.mode) == Some(&FabricationMode::Fdm) {
            let labels = [
                t("ui.intent.up_z"),
                t("ui.intent.down_z"),
                t("ui.intent.up_x"),
                t("ui.intent.down_x"),
                t("ui.intent.up_y"),
                t("ui.intent.down_y"),
                t("ui.intent.as_set"),
            ];
            let available = if d.direction == AXES.len() { labels.len() } else { labels.len() - 1 };
            choice_row(ui, t("ui.intent.direction"), "manufacturing_direction", &mut d.direction, &labels[..available]);
            expr_row(ui, t("ui.intent.layer_height"), &mut d.layer_height);
        }
        if let Some(error) = &d.error {
            ui_kit::text(ui, error, ui_kit::Text::Report("error", true));
        }
    });
    if closed || action == ui_kit::Action::Cancel || (action == ui_kit::Action::Ok && apply(app, &mut d)) {
        return;
    }
    app.manufacturing_settings = Some(d);
}
