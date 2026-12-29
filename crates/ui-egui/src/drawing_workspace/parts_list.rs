//! Parts List: placing a parts list on a sheet (`drawing.table.add`) and the tool card that edits
//! a placed one (`drawing.table.edit`). The card keeps what is typed in a draft, which the table's
//! own rule ([`Table::validate`]) checks whenever it changes; Apply and OK send what differs in one
//! edit, so each is one undo step.
use serde_json::{Map, Value, json};
use solidcraft_engine::{
    doc::{
        drawing::{
            Sheet,
            table::{BlockPoint, Corner, Kind, Place},
        },
        ids,
    },
    geom::{
        Aabb2,
        table::{BALLOONED, Heading, Table},
    },
};
use solidcraft_kernel::api::record::Vec2;
use solidcraft_kernel::points::point_distance;
use solidcraft_theme::Tokens;

use super::{Tool, close_panel};
use crate::{
    SolveApp,
    drawing_parts_list_tool_panel::{self, ColumnFields, ListFields},
    drawing_sheet_page::OnScreen,
    ui_kit,
};

/// The panel's fields for one list, as typed.
pub(super) struct Draft {
    table: u64,
    /// The list as saved when the fields were filled: a change made elsewhere, such as an undo,
    /// fills them again.
    saved: Table,
    /// Where it was saved: the corner field changes an anchored place's corner.
    place: Place,
    /// 0: the heading at the top; 1: at the bottom.
    heading: usize,
    row_height: String,
    /// The place's corner, in the card's order (top left, top right, bottom left, bottom right):
    /// none for a list placed free.
    corner: Option<usize>,
    /// One per column of the saved list, in its order.
    columns: Vec<ColumnDraft>,
    /// The definition the fields make, or why they make none.
    checked: Result<Table, String>,
}

#[derive(Clone, PartialEq)]
struct ColumnDraft {
    shown: bool,
    width: String,
}

impl Draft {
    fn of(table: u64, saved: &Table, place: Place) -> Self {
        let columns =
            saved.columns.iter().map(|c| ColumnDraft { shown: c.printed, width: c.width_mm.map_or_else(String::new, |w| w.to_string()) }).collect();
        Draft {
            table,
            saved: saved.clone(),
            heading: usize::from(saved.heading == Heading::Bottom),
            row_height: saved.row_height_mm.to_string(),
            place,
            corner: corner_of(place).map(|corner| CORNERS.iter().position(|one| *one == corner).unwrap_or(0)),
            columns,
            checked: Ok(saved.clone()),
        }
    }

    /// The saved list with these fields, when the table's rules allow it. The column only the
    /// editor reads ([`BALLOONED`]) stays as it is.
    fn definition(&self) -> Result<Table, String> {
        let mut table = self.saved.clone();
        table.heading = if self.heading == 1 { Heading::Bottom } else { Heading::Top };
        table.row_height_mm = millimetres(&self.row_height)?;
        for (column, field) in table.columns.iter_mut().zip(&self.columns).filter(|(column, _)| column.name != BALLOONED) {
            column.printed = field.shown;
            column.width_mm = if field.width.trim().is_empty() { None } else { Some(millimetres(&field.width)?) };
        }
        table.validate().map_err(|e| e.to_string())?;
        Ok(table)
    }

    /// What the typed corner puts the list in the way of on `sheet`, for a list standing on a
    /// corner of its title block: none for one anchored to the drawing space, placed free, or on a
    /// sheet without a block.
    fn clash(&self, sheet: &Sheet) -> Option<Clash> {
        let corner = self.corner.and_then(|at| CORNERS.get(at))?;
        let Place::OnTitleBlock { point, .. } = self.place else { return None };
        let block = sheet.title_block_outline().ok().flatten()?;
        let space = sheet.drawing_space().ok()?;
        let at = if point == BlockPoint::TopRight { block.max } else { block.min };
        clash(space, point, at, lying_from(*corner))
    }

    /// What is typed, to tell a change: a few short strings, so a copy each frame costs little.
    fn typed(&self) -> (usize, String, Option<usize>, Vec<ColumnDraft>) {
        (self.heading, self.row_height.clone(), self.corner, self.columns.clone())
    }

    /// What `drawing.table.edit` is given to make the saved list into `table`: the fields that differ.
    fn changes(&self, table: &Table) -> Map<String, Value> {
        let mut set = Map::new();
        if table.heading != self.saved.heading {
            set.insert("heading".into(), json!(table.heading));
        }
        if table.row_height_mm != self.saved.row_height_mm {
            set.insert("row_height_mm".into(), json!(table.row_height_mm));
        }
        if table.columns != self.saved.columns {
            set.insert("columns".into(), json!(table.columns));
        }
        let place = self.corner.and_then(|at| CORNERS.get(at)).map_or(self.place, |corner| with_corner(self.place, *corner));
        if place != self.place {
            set.insert("place".into(), json!(place));
        }
        set
    }
}

/// The card's corners, in its order.
const CORNERS: [Corner; 4] = [Corner::TopLeft, Corner::TopRight, Corner::BottomLeft, Corner::BottomRight];

/// The corner of the list on its anchor: none when it is placed free.
fn corner_of(place: Place) -> Option<Corner> {
    match place {
        Place::Anchor { corner, .. } | Place::OnTitleBlock { corner, .. } => Some(corner),
        Place::At(_) => None,
    }
}

/// `place` with the list's `corner` on its anchor; a free place as it is. The offset keeps its
/// gap: along each axis where the new corner is on the other side, it turns round, so a list 30 mm
/// down from the top right stands 30 mm up from the bottom right.
fn with_corner(place: Place, corner: Corner) -> Place {
    // Whether a corner is on the left, and on the top.
    let sides = |corner| match corner {
        Corner::TopLeft => (true, true),
        Corner::TopRight => (false, true),
        Corner::BottomLeft => (true, false),
        Corner::BottomRight => (false, false),
    };
    let kept = |was: Corner, [dx, dy]: [f64; 2]| {
        let ((left, top), (now_left, now_top)) = (sides(was), sides(corner));
        [if left == now_left { dx } else { -dx }, if top == now_top { dy } else { -dy }]
    };
    match place {
        Place::Anchor { corner: was, offset_mm } => Place::Anchor { corner, offset_mm: kept(was, offset_mm) },
        Place::OnTitleBlock { point, corner: was, offset_mm } => Place::OnTitleBlock { point, corner, offset_mm: kept(was, offset_mm) },
        Place::At(_) => place,
    }
}

/// A typed length in millimetres ("9" or "9 mm"): a finite number only. The revision tag's card
/// reads its size with it too.
pub(super) fn millimetres(text: &str) -> Result<f64, String> {
    let text = text.trim();
    let number = text.strip_suffix("mm").unwrap_or(text).trim();
    number.parse::<f64>().ok().filter(|value| value.is_finite()).ok_or_else(|| tr!("ui.drawing_parts_list.number").to_owned())
}

/// The Parts List tool's own card ([`drawing_parts_list_tool_panel`]). While placing, it says how
/// to place a list, and Finish puts the tool down. For list `selected` it shows the list's fields:
/// Apply and OK send what differs in one edit, so each is one undo step, and OK closes the card;
/// Cancel and Esc close it and leave the list as it is.
pub(super) fn card(app: &mut SolveApp, ctx: &egui::Context, selected: Option<u64>) {
    let title = Tool::PartsList(selected).title();
    let saved = selected.and_then(|id| {
        let drawing = app.session.drawing("drawing.inspect").ok()?;
        let table = drawing.tables.by_id(id)?;
        let Kind::PartsList(list) = &table.kind else { return None };
        let sheet = drawing.sheets.iter().find(|sheet| sheet.id == table.sheet).cloned();
        Some((id, table.table.clone(), table.place, list.hardware, sheet))
    });
    let Some((id, saved, place, hardware, sheet)) = saved else {
        // Placing, or an undo took the list away: nothing to edit, and the fields typed for it are
        // forgotten, so a redo that brings it back shows it as saved.
        app.drawing_workspace.parts_list = None;
        // Finish, Escape or the close button: each list was made at its click.
        if drawing_parts_list_tool_panel::placing(app, ctx, title, selected.is_none()).is_some() {
            close_panel(app);
        }
        return;
    };
    let mut draft = app
        .drawing_workspace
        .parts_list
        .take()
        .filter(|d| d.table == id && d.saved == saved && d.place == place)
        .unwrap_or_else(|| Draft::of(id, &saved, place));
    let typed = draft.typed();
    let model = app.session.doc.name.clone();
    // The box changes the list at once, as it did before the card had fields (PR 20112): its own
    // undo step, outside Cancel, Apply and OK.
    let mut ticked = hardware;
    let mut renumber = false;
    let clash = sheet.and_then(|sheet| draft.clash(&sheet)).map(|clash| match clash {
        Clash::Block => tr!("ui.drawing_parts_list.corner_over_block"),
        Clash::Edge => tr!("ui.drawing_parts_list.corner_past_border"),
    });
    let columns = saved
        .columns
        .iter()
        .zip(&mut draft.columns)
        .filter(|(column, _)| column.name != BALLOONED)
        .map(|(column, field)| ColumnFields { name: &column.name, heading: &column.heading, shown: &mut field.shown, width: &mut field.width })
        .collect();
    let list = ListFields {
        model: &model,
        heading: &mut draft.heading,
        row_height: &mut draft.row_height,
        corner: draft.corner.as_mut(),
        columns,
        hardware: &mut ticked,
        renumber: &mut renumber,
        clash,
        refused: draft.checked.as_ref().err().map(String::as_str),
    };
    let answer = drawing_parts_list_tool_panel::editing(app, ctx, title, list);
    if draft.typed() != typed {
        draft.checked = draft.definition();
    }
    if ticked != hardware
        && let Err(error) = app.run("drawing.table.edit", json!({"table": ids::encode(id), "set": {"list": {"press_in_hardware": ticked}}}))
    {
        app.set_status(error, true);
    }
    // Renumber runs the command the list's own menu runs, with the same table: its own undo step, outside
    // Cancel, Apply and OK. A refusal goes to the status line, as for any command run.
    if renumber {
        let _ = app.run("drawing.parts_list.renumber", json!({"table": ids::encode(id)}));
    }
    match answer {
        Some(ui_kit::Action::Cancel) => {
            close_panel(app);
        }
        Some(action @ (ui_kit::Action::Ok | ui_kit::Action::Apply)) => {
            let set = draft.checked.as_ref().map(|table| draft.changes(table)).unwrap_or_default();
            app.drawing_workspace.parts_list = Some(draft);
            if !set.is_empty()
                && let Err(error) = app.run("drawing.table.edit", json!({"table": ids::encode(id), "set": set}))
            {
                // The card stays open with what was typed, and the status says why.
                app.set_status(error, true);
            } else if action == ui_kit::Action::Ok {
                close_panel(app);
            }
        }
        _ => app.drawing_workspace.parts_list = Some(draft),
    }
}

/// The placing tool at paper point `point` of `sheet`: a mark where the list's corner goes, on a
/// corner of the sheet's drawing space, or on the top right or bottom left corner of its title block,
/// when the point is within `band` millimetres of one. A click places the list there, anchored to that
/// corner or free, and opens its panel.
pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, sheet: &Sheet, point: Vec2, band: f64, clicked: bool) {
    // The space anchored lists sit in: the drawing border's inside, or the paper without one.
    let block = sheet.title_block_outline().ok().flatten();
    let snapped = sheet.drawing_space().ok().and_then(|space| snap(space, block, point, band));
    let (corner, mark) = snapped.map_or((Corner::TopLeft, point), |(_, corner, at)| (corner, at));
    paint_mark(painter, at.screen(mark), corner, snapped.is_some());
    if !clicked {
        return;
    }
    let place = snapped.map_or(Place::At([point.x, point.y]), |(place, ..)| place);
    match app.run("drawing.table.add", json!({"sheet": ids::encode(sheet.id), "kind": "parts_list", "set": {"place": place}})) {
        Ok(reply) => match reply["table"].as_str().and_then(ids::decode) {
            Some(id) => super::edit_object(app, "parts_list", id),
            None => {
                close_panel(app);
            }
        },
        Err(error) => app.set_status(error, true),
    }
}

/// How near an edge of the drawing space a corner of the title block is on it, in millimetres.
const EDGE_MM: f64 = 1e-6;

/// What a list standing on a corner of the title block would be in the way of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clash {
    /// It would lie over the block.
    Block,
    /// It would lie out of the drawing space, past an edge the block's corner is on.
    Edge,
}

/// The side of its `corner` a list lies on, right and up: right of a left corner, up from a
/// bottom one.
fn lying_from(corner: Corner) -> (bool, bool) {
    match corner {
        Corner::TopLeft => (true, false),
        Corner::TopRight => (false, false),
        Corner::BottomLeft => (true, true),
        Corner::BottomRight => (false, true),
    }
}

/// What a list lying on `side` (right, up) of the title block's corner `point_of`, at `at`, would
/// be in the way of in drawing space `space`: the block lies down and left of its top right, up
/// and right of its bottom left.
fn clash(space: Aabb2, point_of: BlockPoint, at: Vec2, (right, up): (bool, bool)) -> Option<Clash> {
    let over = if point_of == BlockPoint::TopRight { (false, false) } else { (true, true) };
    if (right, up) == over {
        return Some(Clash::Block);
    }
    let out = (right && at.x >= space.max.x - EDGE_MM)
        || (!right && at.x <= space.min.x + EDGE_MM)
        || (up && at.y >= space.max.y - EDGE_MM)
        || (!up && at.y <= space.min.y + EDGE_MM);
    out.then_some(Clash::Edge)
}

/// The place nearest `point` within `band`, with the list's corner that goes there: a corner of
/// `space`, which the list's same corner goes on, or the top right or bottom left corner of title
/// block `block`, which the list's corner on the far side from `point` goes on, so the list lies on
/// the pointer's side. A side that would lay the list over the block, or out of the space past an
/// edge the block's corner is on, gives way to the nearest that doesn't, turning up or down first.
/// A corner the two share is the space's. The distance is the kernel's
/// ([`point_distance`] in the sheet's plane); a point it refuses is near none.
fn snap(space: Aabb2, block: Option<Aabb2>, point: Vec2, band: f64) -> Option<(Place, Corner, Vec2)> {
    let anchor = |corner, at| (Place::Anchor { corner, offset_mm: [0.0, 0.0] }, corner, at);
    // A list lies right of (up from) its corner when it is a left (bottom) one.
    let lying = |right: bool, up: bool| match (right, up) {
        (false, true) => Corner::BottomRight,
        (true, true) => Corner::BottomLeft,
        (false, false) => Corner::TopRight,
        (true, false) => Corner::TopLeft,
    };
    let on_block = |point_of: BlockPoint, at: Vec2| {
        let (right, up) = (point.x > at.x, point.y >= at.y);
        let side = [(right, up), (right, !up), (!right, up), (!right, !up)].into_iter().find(|&side| clash(space, point_of, at, side).is_none())?;
        let corner = lying(side.0, side.1);
        Some((Place::OnTitleBlock { point: point_of, corner, offset_mm: [0.0, 0.0] }, corner, at))
    };
    [
        anchor(Corner::TopLeft, Vec2::new(space.min.x, space.max.y)),
        anchor(Corner::TopRight, space.max),
        anchor(Corner::BottomLeft, space.min),
        anchor(Corner::BottomRight, Vec2::new(space.max.x, space.min.y)),
    ]
    .into_iter()
    .chain(block.into_iter().flat_map(|block| [on_block(BlockPoint::TopRight, block.max), on_block(BlockPoint::BottomLeft, block.min)]).flatten())
    .filter_map(|(place, corner, at)| Some((place, corner, at, point_distance([at.x, at.y, 0.0], [point.x, point.y, 0.0]).ok()?.value)))
    .filter(|(.., distance)| *distance <= band)
    // The first of equals: a corner of the space before a corner of the block on it.
    .min_by(|a, b| a.3.total_cmp(&b.3))
    .map(|(place, corner, at, _)| (place, corner, at))
}

/// Two short lines from `at` along the edges a list grows along from its `corner`; thicker, with a
/// dot, when the corner snapped.
fn paint_mark(painter: &egui::Painter, at: egui::Pos2, corner: Corner, snapped: bool) {
    let t = Tokens::get();
    // Screen y grows down: a list anchored at a top corner grows down the screen.
    let (right, down) = match corner {
        Corner::TopLeft => (1.0, 1.0),
        Corner::TopRight => (-1.0, 1.0),
        Corner::BottomLeft => (1.0, -1.0),
        Corner::BottomRight => (-1.0, -1.0),
    };
    let stroke = egui::Stroke::new(if snapped { t.space_2 } else { 1.0 }, t.accent);
    painter.line_segment([at, at + egui::vec2(right * t.space_16, 0.0)], stroke);
    painter.line_segment([at, at + egui::vec2(0.0, down * t.space_16)], stroke);
    if snapped {
        painter.circle_filled(at, t.space_4, t.accent);
    }
}
