//! The Auxiliary View tool (Drawing › Layout › Views › Auxiliary View): two clicks on the sheet. The
//! first picks a line of a view, with the Dimension tool's picker: a straight edge, or a flat face the
//! view sees edge-on (its line is one of its edges, and both give the same view). The view square to
//! it then follows the pointer along the side of the line the pointer is on, lined up with its
//! parent, and the second click places it there (`drawing.view.auxiliary`), one undo step. The right
//! panel says what the next click does. Esc, like every tool's, puts the tool away; nothing is made
//! until the last click.
//!
//! Where the view lines up is the command's own rule. At the pick the command runs on a scratch copy
//! of the session, once for each side, and the tool keeps the side and the centre each gives. Any
//! point along the side keeps the view lined up, so the pointer moves it only along it.

use egui::Stroke;
use serde_json::{Value, json};
use solidcore_record::Vec2;
use solidcraft_engine::doc::drawing::view::ViewKind;
use solidcraft_engine::doc::ids;
use solidcraft_kernel::affine;
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::drawing_sheet_page::OnScreen;
use crate::ui_kit;

const COMMAND: &str = "drawing.view.auxiliary";

/// One side of the picked line: where the view goes there, as the command places it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Side {
    /// The side, a unit on the parent's paper, as the command saves it.
    pub(crate) toward: Vec2,
    /// The view's centre lined up with its parent, a gap past it, on the sheet.
    pub(crate) centre: Vec2,
    /// Its boundary's corners about that centre.
    pub(crate) low: Vec2,
    pub(crate) high: Vec2,
}

/// The tool's pick, on one sheet as of one revision of the design: an undo, a change to the model or
/// another sheet drops it.
pub(crate) struct Draft {
    sheet: u64,
    revision: u64,
    /// `drawing.view.auxiliary`'s parent and its edge or face.
    pick: Value,
    /// Where the line was clicked, on the sheet: the pointer's side of the line is judged from it.
    at: Vec2,
    /// The command's own side first, then the other.
    sides: [Side; 2],
}

fn tr(id: &'static str) -> &'static str {
    solidcraft_ui_text::tr(id)
}

/// How far `point` stands from `origin` along the unit `direction`, on the sheet, through the
/// kernel ([`affine::distance_along`] in the sheet's plane).
fn along(origin: Vec2, direction: Vec2, point: Vec2) -> f64 {
    affine::distance_along([origin.x, origin.y, 0.0], [direction.x, direction.y, 0.0], [point.x, point.y, 0.0])
}

/// The side of the line picked at `at` that `point` is on: the first of `sides` (the command's own)
/// on its half, the other across the line.
pub(crate) fn side_for(sides: &[Side; 2], at: Vec2, point: Vec2) -> Side {
    let [own, other] = *sides;
    if along(at, own.toward, point) >= 0.0 { own } else { other }
}

/// Where the view's centre goes on `side` for the pointer at `point`: along the side from where it
/// lines up, never nearer its parent than that.
pub(crate) fn place_along(side: Side, point: Vec2) -> Vec2 {
    side.centre + side.toward * along(side.centre, side.toward, point).max(0.0)
}

/// The view the command makes on side `toward` of the pick (its own side when `None`), on a scratch
/// copy of the session, so nothing is saved: its side, centre and boundary. The command's refusal,
/// in its words.
fn lined_up(app: &SolveApp, pick: &Value, toward: Option<Vec2>) -> Result<Option<Side>, String> {
    let mut params = pick.clone();
    if let Some(toward) = toward {
        params["toward"] = json!([toward.x, toward.y]);
    }
    let mut copy = app.session.scratch();
    let made = copy.execute(COMMAND, &params).map_err(|error| error.to_string())?;
    let drawing = copy.drawing(COMMAND).map_err(|error| error.to_string())?;
    Ok(made["view"].as_str().and_then(ids::decode).and_then(|id| {
        let ViewKind::Auxiliary { toward, .. } = &drawing.view(id)?.kind else { return None };
        let centre = drawing.view_centre(id).ok()?;
        let corner = |key: &str| Some(Vec2::new(made["boundary_mm"][key][0].as_f64()?, made["boundary_mm"][key][1].as_f64()?) - centre);
        Some(Side { toward: Vec2::from(*toward), centre, low: corner("min")?, high: corner("max")? })
    }))
}

/// [`lined_up`] on the command's own side of the pick, then on the other.
fn both_sides(app: &SolveApp, pick: &Value) -> Result<Option<[Side; 2]>, String> {
    let Some(own) = lined_up(app, pick, None)? else { return Ok(None) };
    Ok(lined_up(app, pick, Some(-own.toward))?.map(|other| [own, other]))
}

/// The line under `point` picked, and the view square to it worked out on each side. A click off any
/// line, or on one the command refuses, says why and picks nothing.
fn picked(app: &mut SolveApp, sheet: u64, point: Vec2, band: f64) -> Option<Draft> {
    let (view, line) = match super::dimension::pick(app, sheet, point, band) {
        Ok(Some(hit)) => hit,
        Ok(None) => {
            app.set_status(tr("ui.drawing_auxiliary.pick_line"), true);
            return None;
        }
        Err(error) => {
            app.set_status(error, true);
            return None;
        }
    };
    let mut pick = json!({"parent": ids::encode(view)});
    pick[if line.is_outline() { "face" } else { "edge" }] = line.edge();
    match both_sides(app, &pick) {
        Ok(sides) => Some(Draft { sheet, revision: app.session.revision, pick, at: point, sides: sides? }),
        Err(error) => {
            app.set_status(error, true);
            None
        }
    }
}

/// Where the projector from the line picked at `from` ends: along `side` from there, level with the
/// view's centre at `place`, so it stays square to the line.
pub(crate) fn projector_foot(from: Vec2, side: Side, place: Vec2) -> Vec2 {
    from + side.toward * along(from, side.toward, place)
}

/// Draws the view's boundary centred at `place`, and the projector from the picked line square to it.
fn paint(painter: &egui::Painter, at: OnScreen, from: Vec2, side: Side, place: Vec2) {
    let t = Tokens::get();
    let (a, b) = (at.screen(place + side.low), at.screen(place + side.high));
    painter.rect_stroke(egui::Rect::from_two_pos(a, b), 0.0, Stroke::new(1.5, t.accent), egui::StrokeKind::Middle);
    let foot = projector_foot(from, side, place);
    painter.line_segment([at.screen(from), at.screen(foot)], Stroke::new(1.0, t.accent.gamma_multiply(0.45)));
}

/// The tool on the sheet, the pointer at `point`: the first click picks a line, then the view follows
/// the pointer and the next click places it.
pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, sheet: u64, point: Vec2, band: f64, clicked: bool) {
    let revision = app.session.revision;
    let Some(draft) = app.drawing_workspace.auxiliary.take().filter(|draft| draft.sheet == sheet && draft.revision == revision) else {
        if clicked {
            app.drawing_workspace.auxiliary = picked(app, sheet, point, band);
        }
        return;
    };
    let side = side_for(&draft.sides, draft.at, point);
    let place = place_along(side, point);
    paint(painter, at, draft.at, side, place);
    if clicked {
        let mut params = draft.pick.clone();
        params["toward"] = json!([side.toward.x, side.toward.y]);
        params["place"] = json!({"at": [place.x, place.y]});
        match app.run(COMMAND, params) {
            Ok(_) => {
                super::close_panel(app);
                return;
            }
            Err(error) => app.set_status(error, true),
        }
    }
    app.drawing_workspace.auxiliary = Some(draft);
}

/// The right panel: what the next click does. True when it closes.
pub(super) fn panel(app: &SolveApp, ui: &mut egui::Ui) -> bool {
    let step = if has_pick(app) { "ui.drawing_auxiliary.step_place" } else { "ui.drawing_auxiliary.step_pick" };
    super::inset(ui, |ui| {
        ui_kit::text(ui, tr(step), ui_kit::Text::Note(step));
        ui.separator();
        ui_kit::button(ui, tr("ui.cancel"), ui_kit::Button::Normal).clicked()
    })
}

/// Whether the tool has picked a line for the view it is making.
pub(crate) fn has_pick(app: &SolveApp) -> bool {
    app.drawing_workspace.auxiliary.as_ref().is_some_and(|draft| draft.revision == app.session.revision)
}
