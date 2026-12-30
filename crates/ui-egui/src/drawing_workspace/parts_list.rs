//! Parts List: placing a parts list on a sheet (`drawing.table.add`) and the tool card that edits
//! a placed one (`drawing.table.edit`). The card keeps what is typed in a draft, which the table's
//! own rule ([`Table::validate`]) checks whenever it changes; Apply and OK send what differs in one
//! edit, so each is one undo step.
use serde_json::{Map, Value, json};
use solidcraft_engine::{
    doc::{
        drawing::{
            Drawing, Owner, Sheet,
            table::{AnchorPoint, BlockPoint, Corner, Kind, Place},
        },
        ids,
    },
    drawing_scene::SheetObject,
    geom::{
        Aabb2,
        paper::ObjectKind,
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
    pub(super) table: u64,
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
    /// Whether the next click on the sheet puts the list on a new anchor (Pick anchor).
    pub(super) picking: bool,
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
            corner: corner_of(&place).map(|corner| CORNERS.iter().position(|one| *one == corner).unwrap_or(0)),
            place,
            columns,
            checked: Ok(saved.clone()),
            picking: false,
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
        let place = self.corner.and_then(|at| CORNERS.get(at)).map_or_else(|| self.place.clone(), |corner| with_corner(&self.place, *corner));
        if place != self.place {
            set.insert("place".into(), json!(place));
        }
        set
    }
}

/// The card's corners, in its order.
const CORNERS: [Corner; 4] = [Corner::TopLeft, Corner::TopRight, Corner::BottomLeft, Corner::BottomRight];

/// The corner of the list on its anchor: none when it is placed free.
fn corner_of(place: &Place) -> Option<Corner> {
    match *place {
        Place::Anchor { corner, .. } | Place::OnTitleBlock { corner, .. } | Place::OnPoint { corner, .. } => Some(corner),
        Place::At(_) => None,
    }
}

/// `place` with the list's `corner` on its anchor; a free place as it is. The offset keeps its
/// gap: along each axis where the new corner is on the other side, it turns round, so a list 30 mm
/// down from the top right stands 30 mm up from the bottom right.
fn with_corner(place: &Place, corner: Corner) -> Place {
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
        Place::Anchor { corner: was, offset_mm } => Place::Anchor { corner, offset_mm: kept(*was, *offset_mm) },
        Place::OnTitleBlock { point, corner: was, offset_mm } => Place::OnTitleBlock { point: *point, corner, offset_mm: kept(*was, *offset_mm) },
        Place::OnPoint { on, corner: was, offset_mm } => Place::OnPoint { on: on.clone(), corner, offset_mm: kept(*was, *offset_mm) },
        Place::At(_) => place.clone(),
    }
}

/// What a list placed at `place` in `drawing` is anchored to, as its card names it: another table's
/// corner, or a point of one of its sheet's sketches. None for any other place.
fn anchor_name(drawing: &Drawing, place: &Place) -> Option<String> {
    let Place::OnPoint { on, .. } = place else { return None };
    Some(match on {
        AnchorPoint::Table { table, corner } => {
            let corner = match corner {
                Corner::TopLeft => tr!("ui.top_left"),
                Corner::TopRight => tr!("ui.top_right"),
                Corner::BottomLeft => tr!("ui.bottom_left"),
                Corner::BottomRight => tr!("ui.bottom_right"),
            };
            let lists = drawing.tables.iter().filter(|one| matches!(one.kind, Kind::PartsList(_)));
            match lists.map(|one| one.id).position(|one| one == *table) {
                Some(at) => tr!("ui.drawing_parts_list.on_parts_list", number = (at + 1).to_string().as_str(), corner = corner),
                None => tr!("ui.drawing_parts_list.on_revision_table", corner = corner),
            }
        }
        // "Sketch 1 · Point (line 1 end)", as the selection names a sketch's point.
        AnchorPoint::SketchPoint { sketch, point } => match drawing.sheet_sketch(*sketch) {
            Some(record) => {
                let id = record.sketch.point_by_ref(point).map_or(point.as_str(), |found| found.id.as_str());
                format!("{} · {}", record.name, crate::select_other::point_label(&record.sketch, id))
            }
            None => point.clone(),
        },
    })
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
        let anchor = anchor_name(drawing, &table.place);
        Some((id, table.table.clone(), table.place.clone(), list.hardware, sheet, anchor))
    });
    let Some((id, saved, place, hardware, sheet, anchor)) = saved else {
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
    let mut pick_anchor = false;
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
        anchor: anchor.as_deref(),
        corner: draft.corner.as_mut(),
        columns,
        hardware: &mut ticked,
        renumber: &mut renumber,
        pick_anchor: &mut pick_anchor,
        picking: draft.picking,
        clash,
        refused: draft.checked.as_ref().err().map(String::as_str),
    };
    let answer = drawing_parts_list_tool_panel::editing(app, ctx, title, list);
    if draft.typed() != typed {
        draft.checked = draft.definition();
    }
    if pick_anchor {
        draft.picking = !draft.picking;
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

/// The placing tool at paper point `point` of `sheet`, or the card's Pick anchor for a placed
/// list: a mark where the list's corner goes, on a
/// corner of the sheet's drawing space, on the top right or bottom left corner of its title block,
/// on a corner of another table among `objects` (the sheet's, as drawn) or on a point of one of the
/// sheet's own sketches, when the point is within `band` millimetres of one, and the list's outline
/// from it. A click places the list there, anchored to that point or free, and opens its panel; for
/// Pick anchor, it moves the list there.
pub(crate) fn on_sheet(
    app: &mut SolveApp,
    painter: &egui::Painter,
    at: OnScreen,
    objects: &[SheetObject],
    sheet: &Sheet,
    point: Vec2,
    band: f64,
    clicked: bool,
) {
    // The list whose anchor Pick anchor is picking, if it is: it can't stand on its own corners.
    let picking = app.drawing_workspace.parts_list.as_ref().filter(|draft| draft.picking).map(|draft| draft.table);
    // The space anchored lists sit in: the drawing border's inside, or the paper without one.
    let block = sheet.title_block_outline().ok().flatten();
    let mut points = sheet_points(app, sheet.id, objects);
    points.retain(|(on, _)| !matches!(on, AnchorPoint::Table { table, .. } if Some(*table) == picking));
    let snapped = sheet.drawing_space().ok().and_then(|space| snap(space, block, &points, point, band));
    let (corner, mark) = snapped.as_ref().map_or((Corner::TopLeft, point), |(_, corner, at)| (*corner, *at));
    let size = match picking {
        Some(list) => objects.iter().find(|object| object.object == list).map(|object| object.bounds_mm.size()),
        None => new_size(app, sheet.id),
    };
    if let Some(size) = size {
        paint_outline(painter, at, mark, corner, size);
    }
    paint_mark(painter, at.screen(mark), corner, snapped.is_some());
    if !clicked {
        return;
    }
    let place = snapped.map_or(Place::At([point.x, point.y]), |(place, ..)| place);
    if let Some(list) = picking {
        // One edit, one undo step; the card fills again from the list as it now is.
        if let Err(error) = app.run("drawing.table.edit", json!({"table": ids::encode(list), "set": {"place": place}})) {
            app.set_status(error, true);
        }
        return;
    }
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

/// The points of sheet `sheet` a list can be anchored to besides the drawing space's and title
/// block's corners: each corner of each table among `objects`, then each point of each of the
/// sheet's own sketches, where it was last solved.
fn sheet_points(app: &SolveApp, sheet: u64, objects: &[SheetObject]) -> Vec<(AnchorPoint, Vec2)> {
    let tables = objects
        .iter()
        .filter(|object| matches!(object.kind, ObjectKind::PartsList | ObjectKind::RevisionTable))
        .flat_map(|object| CORNERS.map(|corner| (AnchorPoint::Table { table: object.object, corner }, corner_of_box(object.bounds_mm, corner))));
    let Ok(drawing) = app.session.drawing("drawing.inspect") else { return tables.collect() };
    let sketches = drawing.sketches.iter().filter(|record| record.owner == Owner::Sheet(sheet)).flat_map(|record| {
        record.sketch.points.iter().map(|point| (AnchorPoint::SketchPoint { sketch: record.id, point: point.id.clone() }, point.pos))
    });
    tables.chain(sketches).collect()
}

/// Corner `corner` of `outline`.
fn corner_of_box(outline: Aabb2, corner: Corner) -> Vec2 {
    match corner {
        Corner::TopLeft => Vec2::new(outline.min.x, outline.max.y),
        Corner::TopRight => outline.max,
        Corner::BottomLeft => outline.min,
        Corner::BottomRight => Vec2::new(outline.max.x, outline.min.y),
    }
}

/// The size of the list the tool would place on `sheet`, measured once while the tool is on that
/// sheet: none until it can be ([`solidcraft_engine::cmd::new_parts_list_size`]).
fn new_size(app: &mut SolveApp, sheet: u64) -> Option<Vec2> {
    let drawing = app.session.drawing("drawing.inspect").ok()?.id;
    if let Some((on, of, size)) = app.drawing_workspace.parts_list_size
        && (on, of) == (drawing, sheet)
    {
        return Some(size);
    }
    let size = solidcraft_engine::cmd::new_parts_list_size(&app.session, sheet)?;
    app.drawing_workspace.parts_list_size = Some((drawing, sheet, size));
    Some(size)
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
/// `space`, which the list's same corner goes on; the top right or bottom left corner of title
/// block `block`, or one of the sheet's `points`, which the list's corner on the far side from
/// `point` goes on, so the list lies on the pointer's side. On the block, a side that would lay
/// the list over it, or out of the space past an edge the block's corner is on, gives way to the
/// nearest that doesn't, turning up or down first. Of points in the same place the first wins: the
/// space's, then the block's, then the sheet's in their order. The distance is the kernel's
/// ([`point_distance`] in the sheet's plane); a point it refuses is near none.
fn snap(space: Aabb2, block: Option<Aabb2>, points: &[(AnchorPoint, Vec2)], point: Vec2, band: f64) -> Option<(Place, Corner, Vec2)> {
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
    let on_point = |(on, at): &(AnchorPoint, Vec2)| {
        let corner = lying(point.x > at.x, point.y >= at.y);
        (Place::OnPoint { on: on.clone(), corner, offset_mm: [0.0, 0.0] }, corner, *at)
    };
    [
        anchor(Corner::TopLeft, Vec2::new(space.min.x, space.max.y)),
        anchor(Corner::TopRight, space.max),
        anchor(Corner::BottomLeft, space.min),
        anchor(Corner::BottomRight, Vec2::new(space.max.x, space.min.y)),
    ]
    .into_iter()
    .chain(block.into_iter().flat_map(|block| [on_block(BlockPoint::TopRight, block.max), on_block(BlockPoint::BottomLeft, block.min)]).flatten())
    .chain(points.iter().map(on_point))
    .filter_map(|(place, corner, at)| Some((place, corner, at, point_distance([at.x, at.y, 0.0], [point.x, point.y, 0.0]).ok()?.value)))
    .filter(|(.., distance)| *distance <= band)
    // The first of equals: a corner of the space before a corner of the block on it.
    .min_by(|a, b| a.3.total_cmp(&b.3))
    .map(|(place, corner, at, _)| (place, corner, at))
}

/// The outline of a list of `size` with its `corner` on paper point `mark`, thin, as the list
/// will lie there.
fn paint_outline(painter: &egui::Painter, at: OnScreen, mark: Vec2, corner: Corner, size: Vec2) {
    let t = Tokens::get();
    // The list laid from the origin, moved so its corner is on the mark.
    let laid = Aabb2 { min: Vec2::ZERO, max: size };
    let shift = mark - corner_of_box(laid, corner);
    let outline = Aabb2 { min: laid.min + shift, max: laid.max + shift };
    let rect = egui::Rect::from_two_pos(at.screen(outline.min), at.screen(outline.max));
    painter.rect_stroke(rect, 0.0, egui::Stroke::new(1.0, t.accent), egui::StrokeKind::Middle);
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
