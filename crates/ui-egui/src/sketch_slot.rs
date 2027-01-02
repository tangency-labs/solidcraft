//! The straight slot tools' own options, in the Sketch Palette while one of them runs: how the round
//! ends meet the sides, tangent (arcs, as slots always had) or curvature continuous, and then how
//! long the lead-ins are. Both are kept for the next slot. The slots along an arc have curved sides,
//! which a lead-in does not leave, so they have neither.
use serde_json::{Value, json};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::kernel::Continuity;
use solidcraft_engine::sketch::Sketch;

use crate::SolveApp;
use crate::tools::Tool;
use cad_geom::sketch::{along, line_direction};
use cad_values::Vec2;

/// The [`crate::UiState::slot_continuity`] of plain round ends, the command's default.
pub(crate) const TANGENT: usize = 1;

/// Whether `cmd` draws a slot with straight sides.
pub(crate) fn straight(cmd: &str) -> bool {
    matches!(cmd, "sketch.slot.center_to_center" | "sketch.slot.overall" | "sketch.slot.center_point")
}

/// The options' rows, on copies of what [`crate::UiState`] keeps.
pub(crate) fn rows(ui: &mut egui::Ui, continuity: &mut usize, lead_in: &mut String) {
    let levels = crate::dialogs_surface::levels(&[Continuity::G1, Continuity::G2]);
    crate::ui_kit::continuity::row_ui(ui, "Continuity", "slot_continuity", continuity, levels);
    if *continuity > TANGENT {
        crate::ui_kit::with_row_label_tooltip(ui, tr!("ui.slot_lead_in_tip"), |ui| {
            crate::ui_kit::expr_row_positive(ui, tr!("ui.fillet_lead_in"), lead_in)
        });
    }
}

/// Ask for the ends the options say, in the `params` of a command `cmd` that is about to draw a slot:
/// nothing for plain round ends, and no `lead_in` for the usual one.
pub(crate) fn ask(app: &SolveApp, cmd: &str, params: &mut Value) {
    if !straight(cmd) || app.ui.slot_continuity <= TANGENT {
        return;
    }
    params["continuity"] = json!(crate::ui_kit::continuity::word(app.ui.slot_continuity));
    if let Some(lead_in) = crate::sketch_modify_ui::unusual_lead_in(&app.ui.slot_lead_in) {
        params["lead_in"] = json!(lead_in);
    }
}

/// The slot a click at `hover` would draw with the ends the options say, once its two ends are
/// placed: `None` for any other tool or stage and for plain round ends, which `tools::preview_curve`
/// has; `Some(None)` where the command would refuse the slot.
pub(crate) fn preview(app: &SolveApp, t: &Tool, hover: Vec2) -> Option<Option<Sketch>> {
    let [(a, _), (b, _)] = t.pts.as_slice() else { return None };
    if !straight(t.cmd) || app.ui.slot_continuity <= TANGENT {
        return None;
    }
    let draw = || {
        let across = line_direction(*a, *b)?.perp();
        let width = crate::sketch_dims::locked_value(app, t, "Width").unwrap_or_else(|| (2.0 * along(hover - *a, across).abs()).max(1e-3));
        let lead_in = match crate::sketch_modify_ui::unusual_lead_in(&app.ui.slot_lead_in) {
            Some(text) => app.session.doc.eval(text, solidcraft_engine::doc::expr::Kind::Unitless).ok()?,
            None => 1.0,
        };
        let first = if t.cmd == "sketch.slot.center_point" { *a * 2.0 - *b } else { *a };
        solidcraft_engine::cmd::curvature_slot_outline([first, *b], t.cmd == "sketch.slot.overall", width, lead_in)
    };
    Some(draw())
}
