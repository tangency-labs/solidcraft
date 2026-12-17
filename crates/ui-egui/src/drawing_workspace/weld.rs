//! The Drawing workspace's Weld tool, and a placed weld symbol's card (W50, #24180).
//!
//! The tool's first click on a line of a view picks the weld whose joint the view draws nearest the
//! click, within the pick band ([`drawing_scene::weld_joints_near`]): the symbol's arrow lands
//! there. The next click on the sheet places the symbol's elbow there with `drawing.weld.add`, which
//! refuses a joint the view hides, in its own words on the status line. What the symbol says, the
//! standard it is drawn to and which side is the arrow side are the engine's. The tool stays in hand
//! for the next symbol; Esc drops the pick, then leaves the tool.
//!
//! A placed symbol's card shows its weld and where it stands, as `drawing.weld.inspect` reads it.
use serde_json::json;
use solidcraft_engine::doc::ids;
use solidcraft_engine::drawing_scene;
use solidcraft_kernel::api::record::Vec2;

use super::{close_panel, edge_pick};
use crate::{SolveApp, drawing_sheet_page::OnScreen, ui_kit::Action};

/// The weld picked for the next symbol, on one sheet as of one revision of the design: a moved view
/// or an undo drops it.
pub(super) struct Draft {
    sheet: u64,
    revision: u64,
    view: u64,
    weld: u64,
    /// Where along its joint the arrow lands, 0 to 1.
    along: f64,
    /// The line clicked, shaded while the pick stands.
    picked: edge_pick::Picked,
}

/// A placed symbol's card: what `drawing.weld.inspect` read at revision `read_at` of the design.
pub(super) struct Edit {
    symbol: u64,
    read_at: Option<u64>,
    name: Option<String>,
    status: Option<String>,
}

/// Whether a weld is picked for the next symbol.
pub(crate) fn has_pick(app: &SolveApp) -> bool {
    app.drawing_workspace.weld.is_some()
}

/// Drops the picked weld and keeps the tool: the first Esc. Whether there was one.
pub(crate) fn clear_picks(app: &mut SolveApp) -> bool {
    app.drawing_workspace.weld.take().is_some()
}

/// The weld's name as the design has it: its own label, else `W<number>`.
fn weld_name(app: &SolveApp, weld: u64) -> Option<String> {
    let record = app.session.doc.welds.iter().find(|record| record.id == weld)?;
    Some(solidcraft_engine::doc::drawing::weld_symbol::name_of(record))
}

/// The tool's card: the weld picked, in the shared selector (its clear drops the pick, as the first
/// Esc does), what the next click does, then Finish.
pub(super) fn card(app: &mut SolveApp, ctx: &egui::Context) {
    let picked = app.drawing_workspace.weld.as_ref().map(|draft| draft.weld).and_then(|weld| weld_name(app, weld));
    let step = if has_pick(app) { "ui.drawing_weld_tool.place" } else { "ui.drawing_weld_tool.pick" };
    let (clear, answer) = crate::drawing_weld_tool_panel::placing(app, ctx, picked.as_deref(), step);
    if clear {
        clear_picks(app);
    }
    if answer.is_some() {
        close_panel(app);
    }
}

/// The tool at paper point `point` of sheet `sheet`: a click within `band` millimetres of a weld's
/// joint on a drawn view picks the weld, and the next click places the symbol's elbow there. The
/// line a click would pick, and the one picked, are shaded.
pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, sheet: u64, point: Vec2, band: f64, clicked: bool) {
    let revision = app.session.revision;
    let mut draft = app.drawing_workspace.weld.take().filter(|d| d.sheet == sheet && d.revision == revision);
    if clicked {
        draft = match draft {
            // Placed or refused, the next click picks again.
            Some(ready) => {
                place(app, ready, point);
                None
            }
            None => pick(app, sheet, revision, point, band),
        };
    }
    let hovered = edge_pick::hovered(app, at, sheet, point, band, draft.is_none());
    if let Some((_, line)) = hovered {
        edge_pick::paint_pick(painter, at, line.shape, &line.stroke);
    }
    if let Some(d) = &draft {
        edge_pick::paint_pick(painter, at, d.picked.shape, &d.picked.stroke);
        painter.ctx().request_repaint();
    }
    app.drawing_workspace.weld = draft;
}

/// The weld whose joint the line under `point` shows, nearest the click: none, and a word on the
/// status line, when no weld's joint is there.
fn pick(app: &mut SolveApp, sheet: u64, revision: u64, point: Vec2, band: f64) -> Option<Draft> {
    let (view, picked) = match edge_pick::pick(app, sheet, point, band, true) {
        Ok(hit) => hit?,
        Err(error) => {
            app.set_status(error, true);
            return None;
        }
    };
    let centre = app.session.drawing("drawing.inspect").ok().and_then(|drawing| drawing.view_centre(view).ok())?;
    let Some((weld, along, why)) = drawing_scene::weld_joints_near(&app.session, view, point - centre, band).into_iter().next() else {
        app.set_status(tr!("ui.drawing_weld_tool.no_weld").to_owned(), true);
        return None;
    };
    // A weld that says nothing a symbol can show is named, not passed over.
    if let Some(why) = why {
        app.set_status(why, true);
        return None;
    }
    Some(Draft { sheet, revision, view, weld, along, picked })
}

/// Adds the symbol `draft` picks, its elbow at paper point `point`. A refusal (a joint the view
/// hides) goes on the status line in the engine's words.
fn place(app: &mut SolveApp, draft: Draft, point: Vec2) {
    let centre = app.session.drawing("drawing.inspect").ok().and_then(|drawing| drawing.view_centre(draft.view).ok());
    let Some(centre) = centre else { return };
    // On paper, from the view's centre, so it moves with the view.
    let at = point - centre;
    let params = json!({"view": ids::encode(draft.view), "weld": draft.weld, "at": [at.x, at.y], "along": draft.along});
    if let Err(error) = app.run("drawing.weld.add", params) {
        app.set_status(error, true);
    }
}

/// A placed symbol's card: its weld's name and where it stands, read again whenever the design
/// changes. OK and Cancel close it, and so does an undo that takes the symbol away.
pub(super) fn editor(app: &mut SolveApp, ctx: &egui::Context, selected: u64) {
    let placed = app.session.drawing("drawing.inspect").ok().is_some_and(|drawing| drawing.weld_symbols.by_id(selected).is_some());
    if !placed {
        close_panel(app);
        return;
    }
    let mut edit = app.drawing_workspace.weld_edit.take().filter(|edit| edit.symbol == selected).unwrap_or(Edit {
        symbol: selected,
        read_at: None,
        name: None,
        status: None,
    });
    let revision = app.session.revision;
    if edit.read_at != Some(revision) {
        let read = app.run("drawing.weld.inspect", json!({"symbol": ids::encode(selected)})).ok();
        let word = |key: &str| read.as_ref().and_then(|read| read[key].as_str()).map(str::to_owned);
        edit.name = word("name");
        // Why it has no leader, else that it is drawn.
        edit.status = word("why").or_else(|| word("status").filter(|status| status == "ok").map(|_| tr!("ui.drawing_weld.drawn").to_owned()));
        edit.read_at = Some(revision);
    }
    let answer = crate::drawing_weld_tool_panel::editing(app, ctx, edit.name.as_deref(), edit.status.as_deref());
    app.drawing_workspace.weld_edit = Some(edit);
    if matches!(answer, Some(Action::Ok | Action::Cancel)) {
        close_panel(app);
    }
}
