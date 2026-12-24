//! Parts List: placing a parts list on a sheet (`drawing.table.add`) and the tool card that edits
//! a placed one (`drawing.table.edit`). The card keeps what is typed in a draft, which the table's
//! own rule ([`Table::validate`]) checks whenever it changes; Apply and OK send what differs in one
//! edit, so each is one undo step.
use serde_json::{Map, Value, json};
use solidcraft_engine::{
    doc::{
        drawing::{
            Sheet,
            table::{Corner, Kind, Place},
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
    /// 0: the heading at the top; 1: at the bottom.
    heading: usize,
    row_height: String,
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
    fn of(table: u64, saved: &Table) -> Self {
        let columns =
            saved.columns.iter().map(|c| ColumnDraft { shown: c.printed, width: c.width_mm.map_or_else(String::new, |w| w.to_string()) }).collect();
        Draft {
            table,
            saved: saved.clone(),
            heading: usize::from(saved.heading == Heading::Bottom),
            row_height: saved.row_height_mm.to_string(),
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

    /// What is typed, to tell a change: a few short strings, so a copy each frame costs little.
    fn typed(&self) -> (usize, String, Vec<ColumnDraft>) {
        (self.heading, self.row_height.clone(), self.columns.clone())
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
        set
    }
}

/// A typed length on paper, in millimetres: one number, with a decimal point or comma, and any unit
/// of length ("9", "0,25", "9 mm", "0.01 in"). The revision tag's card reads its size with it too, and
/// the Hatch card its line width.
pub(super) fn millimetres(text: &str) -> Result<f64, String> {
    use solidcraft_engine::doc::{Document, expr};
    let value = expr::is_literal(text).then(|| Document::eval_in(&Default::default(), text, expr::Kind::Length).ok()).flatten();
    value.filter(|value| value.is_finite()).ok_or_else(|| tr!("ui.drawing_parts_list.number").to_owned())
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
        Some((id, table.table.clone(), list.hardware))
    });
    let Some((id, saved, hardware)) = saved else {
        // Placing, or an undo took the list away: nothing to edit, and the fields typed for it are
        // forgotten, so a redo that brings it back shows it as saved.
        app.drawing_workspace.parts_list = None;
        // Finish, Escape or the close button: each list was made at its click.
        if drawing_parts_list_tool_panel::placing(app, ctx, title, selected.is_none()).is_some() {
            close_panel(app);
        }
        return;
    };
    let mut draft = app.drawing_workspace.parts_list.take().filter(|d| d.table == id && d.saved == saved).unwrap_or_else(|| Draft::of(id, &saved));
    let typed = draft.typed();
    let model = app.session.doc.name.clone();
    // The box changes the list at once, as it did before the card had fields (PR 20112): its own
    // undo step, outside Cancel, Apply and OK.
    let mut ticked = hardware;
    let mut renumber = false;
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
        columns,
        hardware: &mut ticked,
        renumber: &mut renumber,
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
/// corner of the sheet's drawing space when the point is within `band` millimetres of one. A click
/// places the list there, anchored to that corner or free, and opens its panel.
pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, sheet: &Sheet, point: Vec2, band: f64, clicked: bool) {
    // The space anchored lists sit in: the drawing border's inside, or the paper without one.
    let snapped = sheet.drawing_space().ok().and_then(|space| snap(space, point, band));
    let (corner, mark) = snapped.unwrap_or((Corner::TopLeft, point));
    paint_mark(painter, at.screen(mark), corner, snapped.is_some());
    if !clicked {
        return;
    }
    let place = match snapped {
        Some((corner, _)) => Place::Anchor { corner, offset_mm: [0.0, 0.0] },
        None => Place::At([point.x, point.y]),
    };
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

/// The corner of `space` nearest `point`, if it is within `band`. The distance is the kernel's
/// ([`point_distance`] in the sheet's plane); a point it refuses is near no corner.
fn snap(space: Aabb2, point: Vec2, band: f64) -> Option<(Corner, Vec2)> {
    [
        (Corner::TopLeft, Vec2::new(space.min.x, space.max.y)),
        (Corner::TopRight, space.max),
        (Corner::BottomLeft, space.min),
        (Corner::BottomRight, Vec2::new(space.max.x, space.min.y)),
    ]
    .into_iter()
    .filter_map(|(corner, at)| Some((corner, at, point_distance([at.x, at.y, 0.0], [point.x, point.y, 0.0]).ok()?.value)))
    .filter(|(_, _, distance)| *distance <= band)
    .min_by(|a, b| a.2.total_cmp(&b.2))
    .map(|(corner, at, _)| (corner, at))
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

#[cfg(test)]
mod tests {
    use super::*;

    /// One number of millimetres, however it is written, or of another unit of length. Nothing else.
    #[test]
    fn a_typed_length_takes_a_decimal_comma_and_any_unit_of_length() {
        for (typed, mm) in [("9", 9.0), ("9 mm", 9.0), ("9mm", 9.0), (" 0,25 ", 0.25), (",5", 0.5), ("0.01 in", 0.254), ("1 cm", 10.0), ("-2", -2.0)]
        {
            let read = millimetres(typed).unwrap_or(f64::NAN);
            assert!((read - mm).abs() < 1e-12, "{typed}: {read}");
        }
        for typed in ["", "abc", "NaN", "inf", "1e400", "1,2,3", "9 deg", "2 * 3", "Width", "w = 3"] {
            assert_eq!(millimetres(typed), Err(tr!("ui.drawing_parts_list.number").to_owned()), "{typed}");
        }
    }

    /// Whatever is typed, it is a finite length or is refused with the reason, and a number reads the
    /// same with a decimal comma as with a point.
    #[test]
    fn any_typed_text_is_a_finite_length_or_is_refused() {
        const PARTS: [&str; 26] = [
            "0",
            "9",
            "12345678901234567890",
            "1e308",
            "1e-320",
            ".",
            ",",
            "-",
            "+",
            " ",
            "mm",
            "in",
            "ft",
            "\"",
            "'",
            "deg",
            "(",
            ")",
            "*",
            "/",
            "^",
            "=",
            "w",
            "\u{663}",
            "\u{202e}",
            "e",
        ];
        let mut state = 1_u64;
        let mut next = |below: usize| {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            usize::try_from(state >> 33).unwrap() % below
        };
        for _ in 0..5_000 {
            let typed: String = (0..next(8)).map(|_| PARTS[next(PARTS.len())]).collect();
            match millimetres(&typed) {
                Ok(mm) => assert!(mm.is_finite(), "{typed:?}: {mm}"),
                Err(why) => assert_eq!(why, tr!("ui.drawing_parts_list.number"), "{typed:?}"),
            }
            let (whole, part) = (next(100_000), next(100));
            let point = millimetres(&format!("{whole}.{part:02}"));
            assert!(point.is_ok(), "{whole}.{part:02}");
            assert_eq!(point, millimetres(&format!("{whole},{part:02}")), "{whole},{part:02}");
        }
    }
}
