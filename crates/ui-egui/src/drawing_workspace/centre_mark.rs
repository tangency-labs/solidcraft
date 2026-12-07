//! The Drawing workspace's Center Mark tool (#25430): a click on a circle or an arc in a view marks
//! its centre with `drawing.center_mark.add`, one undo step, with the automatic marks' overshoot
//! ([`CENTRE_MARK_OVERSHOOT_MM`]). It picks with the drawing tools' shared pick ([`edge_pick`]) and
//! shades only what it can mark: a round edge, not a line, an outline or an ellipse. The tool stays
//! in hand for the next hole; Esc leaves it.
use serde_json::json;
use solidcraft_engine::{doc::ids, drawing_scene::CENTRE_MARK_OVERSHOOT_MM};
use solidcraft_kernel::api::record::Vec2;

use super::close_panel;
use super::edge_pick::{self, Picked, Shape};
use crate::{SolveApp, drawing_sheet_page::OnScreen, ui_kit};

/// The tool's panel, as the Dimension and Detail View tools' (@Nathan-Dane on #25430): one line on
/// what a click does, then Finish (D08), which leaves the tool and keeps the marks it made.
pub(super) fn panel(app: &mut SolveApp, ui: &mut egui::Ui) {
    let finished = super::inset(ui, |ui| {
        ui_kit::text(ui, tr!("ui.drawing_centre_mark_tool.pick"), ui_kit::Text::Note("ui.drawing_centre_mark_tool.pick"));
        super::panels::finish_placement(ui)
    });
    if finished {
        close_panel(app);
    }
}

/// The tool at paper point `point` of sheet `sheet`: the round edge within `band` millimetres is
/// shaded, and a click marks its centre. A click on any other line says what to pick.
pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, sheet: u64, point: Vec2, band: f64, clicked: bool) {
    if clicked {
        match edge_pick::pick(app, sheet, point, band, true) {
            Ok(Some((view, edge))) if round(app, &edge) => mark(app, view, &edge),
            Ok(Some(_)) => app.set_status(tr!("ui.drawing_centre_mark_tool.not_round").to_owned(), true),
            Ok(None) => {}
            Err(error) => app.set_status(error, true),
        }
    }
    if let Some((_, edge)) = edge_pick::hovered(app, at, sheet, point, band, true).filter(|(_, edge)| round(app, edge)) {
        edge_pick::paint_pick(painter, at, edge.shape, &edge.stroke);
    }
}

/// Whether `edge` has a centre to mark: a circle or an arc in the model, not a line, an outline,
/// an ellipse or a curve round only as the view sees it ([`Picked::has_centre`]).
fn round(app: &SolveApp, edge: &Picked) -> bool {
    !edge.is_outline() && matches!(edge.shape, Shape::Round(_)) && edge.has_centre(app)
}

/// Marks the centre of `edge` in view `view`, one undo step. A refusal (a part the view leaves
/// out, an exploded view) goes on the status line in the engine's words.
fn mark(app: &mut SolveApp, view: u64, edge: &Picked) {
    let params = json!({"view": ids::encode(view), "edge": edge.edge(), "overshoot_mm": CENTRE_MARK_OVERSHOOT_MM});
    if let Err(error) = app.run("drawing.center_mark.add", params) {
        app.set_status(error, true);
    }
}
