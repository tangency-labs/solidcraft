//! The Drawing workspace's Center Line tool (#19942): pick the holes of one view, and OK adds, in
//! one undo step, a centre line through the centres of two (`drawing.center_line.add`) or a pitch
//! circle through the centres of three or more (`drawing.center_marks.from_holes`). One hole is the
//! Center Mark tool's (#25430). A click on a hole's or a shaft's outline seen side on picks its axis
//! instead: OK adds a centre line between its two rims' centres (#32740). A hole is a circle or an arc in the model seen face on, picked and
//! shaded with the drawing tools' shared pick ([`edge_pick`]); a click on a picked hole drops it.
//! Esc drops the picks, then leaves the tool, through the workspace's own Esc. The tool stays in
//! hand after OK, for the next holes.
use serde_json::json;
use solidcraft_engine::doc::{Document, expr::Kind, ids};
use solidcraft_kernel::api::record::Vec2;
use solidcraft_ui_text::tr;

use super::close_panel;
use super::edge_pick::{self, Picked, Shape};
use crate::{
    SolveApp,
    drawing_sheet_page::{OnScreen, active_sheet},
    ui_kit,
};

const OVERSHOOT: &str = "ui.drawing_centre_line_tool.overshoot";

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
    /// A hole's or a shaft's outline seen side on, in place of holes: OK adds a centre line along
    /// its axis, between the centres of its face's two rims (#32740).
    axis: Option<Picked>,
}

pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, sheet: u64, point: Vec2, band: f64, clicked: bool) {
    let revision = app.session.revision;
    let mut draft = app.drawing_workspace.centre_line.take().unwrap_or_default();
    if draft.picks.as_ref().is_some_and(|picks| !current(picks, sheet, revision)) {
        draft.picks = None;
    }
    if clicked {
        match edge_pick::pick(app, sheet, point, band, true) {
            Ok(Some((view, hole))) if is_hole(app, &hole) => toggle(app, &mut draft, (sheet, revision, view), hole),
            Ok(Some((view, line))) if line.is_outline() => {
                let line = edge_pick::with_outline(app, view, line);
                if line.ends.is_some() && !line.is_part_of_cylinder() {
                    take_axis(&mut draft, (sheet, revision, view), line);
                } else {
                    app.set_status(tr("ui.drawing_centre_line_tool.part_round").to_owned(), true);
                }
            }
            Ok(Some(_)) => app.set_status(tr("ui.drawing_centre_line_tool.not_round").to_owned(), true),
            Ok(None) => {}
            Err(error) => app.set_status(error, true),
        }
    }
    // The hole a click would take is shaded before the click: a round edge of the picked view,
    // not picked yet.
    let view = draft.picks.as_ref().map(|picks| picks.view);
    if let Some((on, hole)) = edge_pick::hovered(app, at, sheet, point, band, true)
        && (is_hole(app, &hole) || hole.is_outline())
        && view.is_none_or(|view| view == on)
        && !draft.picks.as_ref().is_some_and(|picks| picks.holes.iter().chain(&picks.axis).any(|picked| picked.same(&hole)))
    {
        edge_pick::paint_pick(painter, at, hole.shape, &hole.stroke);
    }
    for hole in draft.picks.iter().flat_map(|picks| picks.holes.iter().chain(&picks.axis)) {
        edge_pick::paint_pick(painter, at, hole.shape, &hole.stroke);
    }
    app.drawing_workspace.centre_line = Some(draft);
}

/// Whether a pick is a hole: a round edge seen face on with a centre in the model, as the Center
/// Mark tool asks. A curved face's round outline (a sphere's) is no edge, and a curve round only as
/// the view sees it has no centre ([`Picked::has_centre`]).
fn is_hole(app: &SolveApp, pick: &Picked) -> bool {
    matches!(pick.shape, Shape::Round(_)) && !pick.is_outline() && pick.has_centre(app)
}

/// A click on a hole picks it, or drops it if it is picked. Every hole is on the first one's view.
fn toggle(app: &mut SolveApp, draft: &mut Draft, (sheet, revision, view): (u64, u64, u64), hole: Picked) {
    // Holes and an axis make different lines: a hole picked starts again from the axis.
    if draft.picks.as_ref().is_some_and(|picks| picks.axis.is_some()) {
        draft.picks = None;
    }
    let picks = draft.picks.get_or_insert_with(|| Picks { sheet, revision, view, holes: Vec::new(), axis: None });
    if picks.view != view {
        app.set_status(tr("ui.drawing_centre_line_tool.one_view"), true);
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

/// A click on a round's outline seen side on takes its axis in place of any picks, or drops it if
/// it is the axis picked.
fn take_axis(draft: &mut Draft, (sheet, revision, view): (u64, u64, u64), line: Picked) {
    let again = draft.picks.as_ref().and_then(|picks| picks.axis.as_ref()).is_some_and(|axis| axis.same(&line));
    draft.picks = (!again).then(|| Picks { sheet, revision, view, holes: Vec::new(), axis: Some(line) });
    draft.refused = None;
}

/// Whether picks still stand: made on `sheet` at this `revision` of the design. Picks from another
/// sheet, or from before an edit or undo, name holes that may have moved.
fn current(picks: &Picks, sheet: u64, revision: u64) -> bool {
    picks.sheet == sheet && picks.revision == revision
}

/// Drops picks that no longer stand ([`current`]) on the sheet shown now.
fn drop_stale(app: &mut SolveApp) {
    let (sheet, revision) = (active_sheet(app), app.session.revision);
    if let Some(draft) = app.drawing_workspace.centre_line.as_mut()
        && draft.picks.as_ref().is_some_and(|picks| sheet.is_none_or(|sheet| !current(picks, sheet, revision)))
    {
        draft.picks = None;
    }
}

/// OK: adds what the picked holes make, in one step, and the tool starts again: a centre mark on
/// each of two and a centre line between them, a pitch circle through three or more
/// (`drawing.center_marks.from_holes`). A refusal stays in the panel, with the picks, so a hole can
/// be dropped or the overshoot changed. One hole makes nothing; stale picks make nothing.
pub(crate) fn apply(app: &mut SolveApp) {
    drop_stale(app);
    let command = {
        let Some(Draft { overshoot, picks: Some(picks), .. }) = &app.drawing_workspace.centre_line else { return };
        let view = ids::encode(picks.view);
        overshoot_mm(&app.session.doc, overshoot).map(|overshoot_mm| match (&picks.axis, picks.holes.as_slice()) {
            // Along the axis, from one rim's centre to the other's: the line follows the rims.
            (Some(axis), _) => axis.ends.map(|[a, b]| {
                let line = json!({"view": view, "a": axis.centre_of(a), "b": axis.centre_of(b), "overshoot_mm": overshoot_mm});
                ("drawing.center_line.add", line)
            }),
            (None, [] | [_]) => None,
            (None, holes) => {
                let holes: Vec<_> = holes.iter().map(Picked::edge).collect();
                Some(("drawing.center_marks.from_holes", json!({"view": view, "holes": holes, "overshoot_mm": overshoot_mm})))
            }
        })
    };
    let made = match command {
        Ok(Some((command, params))) => app.run(command, params),
        Ok(None) => return,
        Err(why) => Err(why),
    };
    let Some(draft) = app.drawing_workspace.centre_line.as_mut() else { return };
    match made {
        Ok(_) => (draft.picks, draft.refused) = (None, None),
        Err(why) => draft.refused = Some(why),
    }
}

/// Enter with the sheet, not a field, taking keys: OK, when OK is on (two or more holes picked, as
/// of this revision). Whether the tool took the key; otherwise Enter is left to the rest of the app,
/// as the Dimension tool's Enter is ([`super::dimension::place_preview`]).
pub(crate) fn apply_by_enter(app: &mut SolveApp) -> bool {
    if !super::placing_centre_line(app) {
        return false;
    }
    drop_stale(app);
    let ready = app
        .drawing_workspace
        .centre_line
        .as_ref()
        .and_then(|draft| draft.picks.as_ref())
        .is_some_and(|picks| picks.holes.len() >= 2 || picks.axis.is_some());
    if ready {
        apply(app);
    }
    ready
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
    if draft.picks.as_ref().is_some_and(|picks| picks.axis.is_some()) {
        return tr("ui.drawing_centre_line_tool.axis").to_owned();
    }
    match draft.picks.as_ref().map_or(0, |picks| picks.holes.len()) {
        0 => tr("ui.drawing_centre_line_tool.none").to_owned(),
        1 => tr("ui.drawing_centre_line_tool.one").to_owned(),
        2 => tr("ui.drawing_centre_line_tool.line").to_owned(),
        count => solidcraft_ui_text::format("ui.drawing_centre_line_tool.circle", &[("count", &count.to_string())]),
    }
}

/// The tool's card, drawn every frame while the tool is in hand ([`crate::drawing_center_line_tool_panel`]
/// builds it). Apply adds what the picks make and keeps the tool; the Holes selector's × drops the
/// picks; Escape drops them first, then, like Finish and the close button, puts the tool away.
pub(super) fn card(app: &mut SolveApp, ctx: &egui::Context) {
    drop_stale(app);
    let mut draft = app.drawing_workspace.centre_line.take().unwrap_or_default();
    let holes = draft.picks.as_ref().map_or(0, |picks| picks.holes.len() + usize::from(picks.axis.is_some()));
    let result = result_line(&draft);
    let mut clear = false;
    let rows = crate::drawing_center_line_tool_panel::Rows {
        holes,
        result: &result,
        refused: draft.refused.is_some(),
        overshoot: &mut draft.overshoot,
        clear: &mut clear,
    };
    let answer = crate::drawing_center_line_tool_panel::placing(app, ctx, rows);
    app.drawing_workspace.centre_line = Some(draft);
    if clear {
        clear_picks(app);
    }
    match answer {
        Some(ui_kit::Action::Apply) => apply(app),
        // The first Escape only drops the picks; the next puts the tool away.
        Some(ui_kit::Action::Cancel) if app.esc_handled && clear_picks(app) => {}
        Some(ui_kit::Action::Cancel) => {
            close_panel(app);
        }
        _ => {}
    }
}

/// Drops the tool's picks, keeping the tool: the first Esc. Whether there were any.
pub(crate) fn clear_picks(app: &mut SolveApp) -> bool {
    let Some(draft) = app.drawing_workspace.centre_line.as_mut() else { return false };
    draft.refused = None;
    draft.picks.take().is_some()
}

/// How many holes are picked, for tests.
#[cfg(test)]
pub(crate) fn picked(app: &SolveApp) -> usize {
    app.drawing_workspace
        .centre_line
        .as_ref()
        .and_then(|draft| draft.picks.as_ref())
        .map_or(0, |picks| picks.holes.len() + usize::from(picks.axis.is_some()))
}

/// The panel's result line, for tests.
#[cfg(test)]
pub(crate) fn result(app: &SolveApp) -> Option<String> {
    app.drawing_workspace.centre_line.as_ref().map(result_line)
}

/// Types `text` into the Overshoot field, for tests.
#[cfg(test)]
pub(crate) fn set_overshoot(app: &mut SolveApp, text: &str) {
    if let Some(draft) = app.drawing_workspace.centre_line.as_mut() {
        draft.overshoot = text.into();
    }
}
