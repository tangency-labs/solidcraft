//! The Drawing workspace's Center Mark tool (#25430): a click on a circle or an arc in a view marks
//! its centre with `drawing.center_mark.add`, one undo step, with the automatic marks' overshoot
//! ([`CENTRE_MARK_OVERSHOOT_MM`]). It picks with the drawing tools' shared pick ([`edge_pick`]) and
//! shades only what it can mark: a round edge, not a line, an outline or an ellipse. The tool stays
//! in hand for the next hole; Esc leaves it.
use serde_json::json;
use solidcraft_engine::{doc::ids, drawing_scene::CENTRE_MARK_OVERSHOOT_MM};
use solidcraft_kernel::api::record::Vec2;

use super::close_panel;
use super::edge_pick::{self, Of, Picked, Want};
use crate::{SolveApp, drawing_sheet_page::OnScreen};

/// The tool's card, as Detail View's (@Nathan-Dane on #25430 and #25431): one line on what a click
/// does, then Finish (D08), which leaves the tool and keeps the marks it made.
pub(super) fn card(app: &mut SolveApp, ctx: &egui::Context) {
    let title = tr!("ui.drawing_panel.center_mark");
    if crate::drawing_tool_panel::hint(app, ctx, "drawing:centre_mark", "drawing.centre_mark", title, "ui.drawing_centre_mark_tool.pick").is_some() {
        close_panel(app);
    }
}

/// The tool at paper point `point` of sheet `sheet`: the round edge nearest within `band` millimetres is
/// shaded, and a click marks its centre. A click on any other line says what to pick.
pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, sheet: u64, point: Vec2, band: f64, clicked: bool) {
    if clicked {
        match edge_pick::pick_want(app, sheet, point, band, true, Want::Centre) {
            Ok(Some((view, edge))) if round(app, &edge) => mark(app, view, &edge),
            Ok(Some((view, edge))) => match rim_of_outline(app, view, &edge, point) {
                Some(rim) => mark(app, view, &rim),
                None => app.set_status(tr!("ui.drawing_centre_mark_tool.not_round").to_owned(), true),
            },
            Ok(None) => {}
            Err(error) => app.set_status(error, true),
        }
    }
    if let Some((_, edge)) = edge_pick::hovered_want(app, at, sheet, point, band, true, Want::Centre).filter(|(_, edge)| round(app, edge)) {
        edge_pick::paint_pick(painter, at, edge.shape, &edge.stroke);
    }
}

/// Whether `edge` has a centre to mark ([`Picked::marks_centre`]).
fn round(app: &SolveApp, edge: &Picked) -> bool {
    edge.marks_centre(app)
}

/// Where the click landed on the outline of a round face (a fillet's torus) with no edge drawn under
/// it: the face's round edge whose circle the outline traces there, picked as that edge (#33115).
fn rim_of_outline(app: &SolveApp, view: u64, outline: &Picked, point: Vec2) -> Option<Picked> {
    let Of::Outline(face) = outline.of else { return None };
    let index = solidcraft_engine::cmd::drawing_traced_edge(&app.session, view, &outline.body, face, &outline.path, &outline.stroke, point, true)?;
    Some(Picked { of: Of::Edge(index), ..outline.clone() })
}

/// Marks the centre of `edge` in view `view`, one undo step. A refusal (a part the view leaves
/// out, an exploded view) goes on the status line in the engine's words.
fn mark(app: &mut SolveApp, view: u64, edge: &Picked) {
    let params = json!({"view": ids::encode(view), "edge": edge.edge(), "overshoot_mm": CENTRE_MARK_OVERSHOOT_MM});
    if let Err(error) = app.run("drawing.center_mark.add", params) {
        app.set_status(error, true);
    }
}
