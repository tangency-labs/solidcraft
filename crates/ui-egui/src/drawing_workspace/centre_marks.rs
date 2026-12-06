//! The Drawing workspace's Centre Mark tool (#19942): pick the holes of one view, and OK adds what
//! they make through `drawing.center_marks.from_holes`, in one undo step: one hole a centre mark,
//! two a mark on each and a centre line between them, three or more a pitch circle through them.
//! A hole is a round edge seen face on, picked and shaded as the Dimension tool picks and shades an
//! edge; a click on a picked hole drops it. Esc drops the picks, then leaves the tool, through the
//! workspace's own Esc. The tool stays in hand after OK, for the next holes.
use serde_json::json;
use solidcraft_kernel::api::record::Vec2;
use solidcraft_engine::doc::{Document, expr::Kind, ids};
use solidcraft_ui_text::tr;

use super::close_panel;
use super::dimension::{self, Picked, Shape};
use crate::{
    SolveApp,
    drawing_sheet_page::OnScreen,
    ui_kit::{self, Button},
};

const COMMAND: &str = "drawing.center_marks.from_holes";
const PICK: &str = "ui.drawing_centre_tool.pick";
const OVERSHOOT: &str = "ui.drawing_centre_tool.overshoot";

/// The tool's overshoot, kept while it is in hand, and the holes picked so far.
pub(super) struct Draft {
    overshoot: String,
    picks: Option<Picks>,
    /// Why the last OK made nothing, shown until the picks change.
    refused: Option<String>,
}

impl Default for Draft {
    fn default() -> Self {
        // A length on paper, so in millimetres whatever the design's unit: #16132's tests and
        // ours draw the lines 2 mm past the rim.
        Self { overshoot: "2 mm".into(), picks: None, refused: None }
    }
}

/// Holes picked on one view of one sheet, as of one revision of the design: their strokes are the
/// view's as it was drawn then.
struct Picks {
    sheet: u64,
    revision: u64,
    view: u64,
    holes: Vec<Picked>,
}

pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, sheet: u64, point: Vec2, band: f64, clicked: bool) {
    let revision = app.session.revision;
    let mut draft = app.drawing_workspace.centre_marks.take().unwrap_or_default();
    if draft.picks.as_ref().is_some_and(|picks| picks.sheet != sheet || picks.revision != revision) {
        draft.picks = None;
    }
    if clicked {
        match dimension::pick(app, sheet, point, band, true) {
            Ok(Some((view, hole))) if is_hole(&hole) => toggle(app, &mut draft, (sheet, revision, view), hole),
            Ok(_) => {}
            Err(error) => app.set_status(error, true),
        }
    }
    // The hole a click would take is shaded before the click: a round edge of the picked view,
    // not picked yet.
    let view = draft.picks.as_ref().map(|picks| picks.view);
    if let Some((on, hole)) = dimension::hovered(app, at, sheet, point, band, true)
        && is_hole(&hole)
        && view.is_none_or(|view| view == on)
        && !draft.picks.as_ref().is_some_and(|picks| picks.holes.iter().any(|picked| picked.same(&hole)))
    {
        dimension::paint_pick(painter, at, hole.shape, &hole.stroke);
    }
    for hole in draft.picks.iter().flat_map(|picks| &picks.holes) {
        dimension::paint_pick(painter, at, hole.shape, &hole.stroke);
    }
    app.drawing_workspace.centre_marks = Some(draft);
}

/// Whether a pick is a hole: a round edge seen face on. A curved face's round outline (a sphere's)
/// is no edge, so it is not one.
fn is_hole(pick: &Picked) -> bool {
    matches!(pick.shape, Shape::Round(_)) && !pick.is_outline()
}

/// A click on a hole picks it, or drops it if it is picked. Every hole is on the first one's view.
fn toggle(app: &mut SolveApp, draft: &mut Draft, (sheet, revision, view): (u64, u64, u64), hole: Picked) {
    let picks = draft.picks.get_or_insert_with(|| Picks { sheet, revision, view, holes: Vec::new() });
    if picks.view != view {
        app.set_status(tr("ui.drawing_centre_tool.one_view"), true);
        return;
    }
    match picks.holes.iter().position(|picked| picked.same(&hole)) {
        Some(at) => {
            picks.holes.remove(at);
        }
        None => picks.holes.push(hole),
    }
    if picks.holes.is_empty() {
        draft.picks = None;
    }
    draft.refused = None;
}

/// OK: adds what the picked holes make, in one step, and the tool starts again. A refusal stays in
/// the panel, with the picks, so a hole can be dropped or the overshoot changed.
pub(crate) fn apply(app: &mut SolveApp) {
    let params = {
        let Some(Draft { overshoot, picks: Some(picks), .. }) = &app.drawing_workspace.centre_marks else { return };
        let holes: Vec<_> = picks.holes.iter().map(Picked::edge).collect();
        overshoot_mm(&app.session.doc, overshoot)
            .map(|overshoot_mm| json!({"view": ids::encode(picks.view), "holes": holes, "overshoot_mm": overshoot_mm}))
    };
    let made = params.and_then(|params| app.run(COMMAND, params));
    let Some(draft) = app.drawing_workspace.centre_marks.as_mut() else { return };
    match made {
        Ok(_) => draft.picks = None,
        Err(why) => draft.refused = Some(why),
    }
}

/// The overshoot field's length on paper in millimetres: a number, a parameter or a formula.
fn overshoot_mm(doc: &Document, text: &str) -> Result<f64, String> {
    let label = tr(OVERSHOOT);
    crate::length_input::no_definition(text, label)?;
    doc.eval(text, Kind::Length).map_err(|error| format!("{label}: {error}"))
}

/// What OK will make from the holes picked, or why the last OK made nothing.
fn result_line(draft: &Draft) -> String {
    if let Some(why) = &draft.refused {
        return why.clone();
    }
    match draft.picks.as_ref().map_or(0, |picks| picks.holes.len()) {
        0 => tr("ui.drawing_centre_tool.none").to_owned(),
        1 => tr("ui.drawing_centre_tool.mark").to_owned(),
        2 => tr("ui.drawing_centre_tool.line").to_owned(),
        count => solidcraft_ui_text::format("ui.drawing_centre_tool.circle", &[("count", &count.to_string())]),
    }
}

pub(super) fn panel(app: &mut SolveApp, ui: &mut egui::Ui) {
    let draft = app.drawing_workspace.centre_marks.get_or_insert_with(Draft::default);
    let (line, refused, picked) = (result_line(draft), draft.refused.is_some(), draft.picks.is_some());
    let (ok, cancel) = super::inset(ui, |ui| {
        ui_kit::text(ui, tr(PICK), ui_kit::Text::Note(PICK));
        ui_kit::text(ui, &line, ui_kit::Text::Report("drawing_centre_tool:result", refused));
        let enter = ui_kit::expr_row(ui, tr(OVERSHOOT), &mut draft.overshoot);
        ui.separator();
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let ok = ui_kit::button(ui, tr("ui.heading_ok"), if picked { Button::Primary } else { Button::Enabled(false) }).clicked();
                let cancel = ui_kit::button(ui, tr("ui.cancel"), Button::Normal).clicked();
                (ok || (enter && picked), cancel)
            })
            .inner
        })
        .inner
    });
    if cancel {
        close_panel(app);
    } else if ok {
        apply(app);
    }
}

/// Drops the tool's picks, keeping the tool: the first Esc. Whether there were any.
pub(crate) fn clear_picks(app: &mut SolveApp) -> bool {
    let Some(draft) = app.drawing_workspace.centre_marks.as_mut() else { return false };
    draft.refused = None;
    draft.picks.take().is_some()
}

/// How many holes are picked, for tests.
#[cfg(test)]
pub(crate) fn picked(app: &SolveApp) -> usize {
    app.drawing_workspace.centre_marks.as_ref().and_then(|draft| draft.picks.as_ref()).map_or(0, |picks| picks.holes.len())
}

/// The panel's result line, for tests.
#[cfg(test)]
pub(crate) fn result(app: &SolveApp) -> Option<String> {
    app.drawing_workspace.centre_marks.as_ref().map(result_line)
}
