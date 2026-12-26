//! The Drawing workspace's Balloon tool, and a placed balloon's panel (#19029).
//!
//! The tool picks an edge of a part in a view with the drawing tools' shared pick, and shades the edge
//! under the pointer before the click ([`edge_pick::pick`], [`edge_pick::hovered`]). The next click on
//! the sheet places the balloon there with `drawing.balloon.add`: its leader ends on that edge, and it
//! numbers the part the edge is placed through. What a balloon may point at, its number and how it is
//! drawn are the engine's. The tool stays in hand for the next balloon; Esc drops the pick, then
//! leaves the tool.
//!
//! A placed balloon's panel shows its number, as `drawing.balloon.inspect` reads it, and chooses the
//! parts list it reads. Apply and OK send the change through `drawing.balloon.edit`, one undo step.
use serde_json::json;
use solidcraft_engine::doc::{
    drawing::{Drawing, table::Kind},
    ids,
};
use solidcraft_kernel::api::record::Vec2;

use super::{close_panel, edge_pick};
use crate::{SolveApp, drawing_sheet_page::OnScreen, ui_kit::Action};

/// The edge picked for the next balloon, on one sheet as of one revision of the design: a moved
/// view or an undo drops it.
pub(super) struct Draft {
    sheet: u64,
    revision: u64,
    view: u64,
    picked: edge_pick::Picked,
}

/// A placed balloon's panel fields: the parts list chosen, by its id (none: the one it works out
/// itself), and its number as read at revision `read_at` of the design. An id, not a row, so a
/// list deleted while the panel is open can't move the choice onto another list.
pub(super) struct Edit {
    balloon: u64,
    list: Option<u64>,
    read_at: Option<u64>,
    number: Option<String>,
}

/// Whether an edge is picked for the next balloon.
pub(crate) fn has_pick(app: &SolveApp) -> bool {
    app.drawing_workspace.balloon.is_some()
}

/// Drops the picked edge and keeps the tool: the first Esc, as in the Dimension tool. Whether there
/// was one.
pub(crate) fn clear_picks(app: &mut SolveApp) -> bool {
    app.drawing_workspace.balloon.take().is_some()
}

/// The tool's card: the edge picked, in the shared selector (its clear drops the pick, as the first
/// Esc does), what the next click does, then Finish (D08).
pub(super) fn card(app: &mut SolveApp, ctx: &egui::Context) {
    let picked = app.drawing_workspace.balloon.as_ref().map(|draft| draft.picked.body.clone());
    let step = if has_pick(app) { "ui.drawing_balloon_tool.place" } else { "ui.drawing_balloon_tool.pick" };
    let (clear, answer) = crate::drawing_balloon_tool_panel::placing(app, ctx, picked.as_deref(), step);
    if clear {
        clear_picks(app);
    }
    if answer.is_some() {
        close_panel(app);
    }
}

/// The tool at paper point `point` of sheet `sheet`: a click within `band` millimetres of an edge of
/// a drawn view picks it, and the next click places the balloon with its centre there. The edge a
/// click would pick, and the one picked, are shaded. An outline line is a curved face's, not an edge,
/// so a balloon's leader can't end on it: the tool passes over it. An edge of the design's own body
/// isn't shaded, and a click on one says a balloon needs a component.
pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, sheet: u64, point: Vec2, band: f64, clicked: bool) {
    let revision = app.session.revision;
    let mut draft = app.drawing_workspace.balloon.take().filter(|d| d.sheet == sheet && d.revision == revision);
    if clicked {
        draft = match draft {
            // Placed or refused, the next click picks again.
            Some(ready) => {
                place(app, ready, point);
                None
            }
            None => match edge_pick::pick(app, sheet, point, band, true) {
                // A balloon numbers a part placed as a component (the engine's rule, `check_balloon`):
                // an edge of the design's own body is refused here, in plain words, not after the
                // second click in the engine's.
                Ok(Some((_, edge))) if !edge.is_outline() && edge.path.is_empty() => {
                    app.set_status(tr!("ui.drawing_balloon_tool.not_component").to_owned(), true);
                    None
                }
                Ok(None) => {
                    edge_pick::say_if_waiting(app, sheet, point, band);
                    None
                }
                Ok(hit) => hit.filter(|(_, edge)| !edge.is_outline()).map(|(view, picked)| Draft { sheet, revision, view, picked }),
                Err(error) => {
                    app.set_status(error, true);
                    None
                }
            },
        };
    }
    let hovered = edge_pick::hovered(app, at, sheet, point, band, draft.is_none()).filter(|(_, edge)| !edge.is_outline() && !edge.path.is_empty());
    if let Some((_, edge)) = hovered {
        edge_pick::paint_pick(painter, at, edge.shape, &edge.stroke);
    }
    if let Some(d) = &draft {
        edge_pick::paint_pick(painter, at, d.picked.shape, &d.picked.stroke);
        painter.ctx().request_repaint();
    }
    app.drawing_workspace.balloon = draft;
}

/// Adds the balloon `draft` points, its centre at paper point `point`. A refusal (a body of the
/// design itself, a part its view leaves out) goes on the status line in the engine's words.
fn place(app: &mut SolveApp, draft: Draft, point: Vec2) {
    let centre = app.session.drawing("drawing.inspect").ok().and_then(|drawing| drawing.view_centre(draft.view).ok());
    let Some(centre) = centre else { return };
    // On paper, from the view's centre, so it moves with the view.
    let at = point - centre;
    let params = json!({"view": ids::encode(draft.view), "edge": draft.picked.edge(), "at": [at.x, at.y]});
    if let Err(error) = app.run("drawing.balloon.add", params) {
        app.set_status(error, true);
    }
}

/// The drawing's parts lists in order, each with its name in the panel: "Parts list 2 · Sheet 1".
fn parts_lists(drawing: &Drawing) -> Vec<(u64, String)> {
    let lists = drawing.tables.iter().filter(|table| matches!(table.kind, Kind::PartsList(_)));
    lists
        .enumerate()
        .map(|(at, table)| {
            let sheet = drawing.sheets.iter().find(|sheet| sheet.id == table.sheet).map_or("", |sheet| sheet.name.as_str());
            let number = (at + 1).to_string();
            (table.id, tr!("ui.drawing_balloon.parts_list", number = number.as_str(), sheet = sheet))
        })
        .collect()
}

/// Balloon `id`'s number as `drawing.balloon.inspect` reads it: its row's item, none without one.
fn number(app: &mut SolveApp, id: u64) -> Option<String> {
    let read = app.run("drawing.balloon.inspect", json!({"balloon": ids::encode(id)})).ok()?;
    read["item"].as_str().map(str::to_owned)
}

/// A placed balloon's card: its number, read again whenever the design changes, and the parts list
/// it reads. Apply and OK send a changed choice through `drawing.balloon.edit`, one undo step; OK and
/// Cancel close the card, and so does an undo that takes the balloon away.
pub(super) fn editor(app: &mut SolveApp, ctx: &egui::Context, selected: u64) {
    let placed = app.session.drawing("drawing.inspect").ok().and_then(|drawing| {
        let named = drawing.balloons.by_id(selected)?.parts_list;
        Some((named, parts_lists(drawing)))
    });
    let Some((named, lists)) = placed else {
        close_panel(app);
        return;
    };
    let mut edit = app.drawing_workspace.balloon_edit.take().filter(|edit| edit.balloon == selected).unwrap_or(Edit {
        balloon: selected,
        list: named,
        read_at: None,
        number: None,
    });
    let revision = app.session.revision;
    if edit.read_at != Some(revision) {
        edit.number = number(app, selected);
        edit.list = named;
        edit.read_at = Some(revision);
    }
    let mut labels = vec![tr!("ui.drawing_panel.auto")];
    labels.extend(lists.iter().map(|(_, label)| label.as_str()));
    // The row of each list: 0 is Auto. A chosen list deleted since falls back to the balloon's own.
    let row_of = |id: Option<u64>| id.and_then(|id| lists.iter().position(|(list, _)| *list == id)).map(|at| at + 1);
    let mut row = if edit.list.is_none() { 0 } else { row_of(edit.list).or_else(|| row_of(named)).unwrap_or(0) };
    let answer = crate::drawing_balloon_tool_panel::editing(app, ctx, edit.number.as_deref(), &mut row, &labels);
    if answer == Some(Action::Cancel) {
        close_panel(app);
        return;
    }
    let wanted = row.checked_sub(1).and_then(|at| lists.get(at)).map(|(id, _)| *id);
    edit.list = wanted;
    app.drawing_workspace.balloon_edit = Some(edit);
    let ok = answer == Some(Action::Ok);
    if !matches!(answer, Some(Action::Ok | Action::Apply)) || wanted == named {
        if ok {
            close_panel(app);
        }
        return;
    }
    match app.run("drawing.balloon.edit", json!({"balloon": ids::encode(selected), "set": {"parts_list": wanted.map(ids::encode)}})) {
        // The number is read again from the balloon as it is now.
        Ok(_) if ok => {
            close_panel(app);
        }
        Ok(_) => {}
        Err(error) => app.set_status(error, true),
    }
}

/// The number the open balloon panel shows, for tests: none without a panel, `Some(None)` when it
/// has no number.
#[cfg(test)]
pub(crate) fn number_shown(app: &SolveApp) -> Option<Option<String>> {
    app.drawing_workspace.balloon_edit.as_ref().map(|edit| edit.number.clone())
}
