//! Parts List: placing a parts list on a sheet (`drawing.table.add`) and the panel that edits a
//! placed one (`drawing.table.edit`). The panel keeps what is typed in a draft, which the table's
//! own rule ([`Table::validate`]) checks whenever it changes; Apply and OK send what differs in one
//! edit, so each is one undo step. Adding or removing a column is its own edit and undo step at
//! once, and keeps what is typed in the other columns' fields.
use serde_json::{Map, Value, json};
use solidcore_record::Vec2;
use solidcraft_engine::{
    doc::{
        drawing::{
            Sheet,
            table::{Corner, Kind, PARTS_LIST_FIELDS, Place, column_for_property, parts_list_field, without_column},
        },
        ids,
    },
    geom::{
        Aabb2,
        cell::Part,
        table::{BALLOONED, Column, Heading, Table},
    },
};
use solidcraft_kernel::points::point_distance;
use solidcraft_theme::Tokens;

use super::close_panel;
use crate::{
    SolveApp,
    drawing_sheet_page::OnScreen,
    ui_kit::{self, BackingTooltipExt as _, Button},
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
    /// One per column of the saved list.
    columns: Vec<ColumnDraft>,
    /// The definition the fields make, or why they make none.
    checked: Result<Table, String>,
    /// The field names the list's rows have, asked for once each time the Add column menu opens.
    fields: Option<Vec<String>>,
    /// The Add column menu was open in the last frame.
    menu_open: bool,
    /// "New column…" as typed: the property it shows and its heading.
    new_column: Option<(String, String)>,
}

/// One column's fields. They follow the column by its name, so adding or removing a column leaves
/// what is typed with the column it was typed for.
struct ColumnDraft {
    name: String,
    shown: bool,
    width: String,
}

impl ColumnDraft {
    fn of(column: &Column) -> Self {
        ColumnDraft { name: column.name.clone(), shown: column.printed, width: column.width_mm.map_or_else(String::new, |w| w.to_string()) }
    }
}

/// A column added to or removed from the saved list.
enum Change {
    Add(Column),
    Remove(String),
}

impl Change {
    /// The list `saved` with this change; a removed column takes its overrides and filters along.
    fn on(self, saved: &Table) -> Table {
        match self {
            Change::Add(column) => {
                let mut table = saved.clone();
                table.columns.push(column);
                table
            }
            Change::Remove(name) => without_column(saved, &name),
        }
    }
}

impl Draft {
    fn of(table: u64, saved: &Table) -> Self {
        Draft {
            table,
            saved: saved.clone(),
            heading: usize::from(saved.heading == Heading::Bottom),
            row_height: saved.row_height_mm.to_string(),
            columns: saved.columns.iter().map(ColumnDraft::of).collect(),
            checked: Ok(saved.clone()),
            fields: None,
            menu_open: false,
            new_column: None,
        }
    }

    /// Makes `table`, the saved list with a column added or removed, the one the fields edit, keeping
    /// what is typed for the other columns.
    fn saved_as(&mut self, table: Table) {
        self.columns.retain(|field| table.columns.iter().any(|c| c.name == field.name));
        for column in &table.columns {
            if !self.columns.iter().any(|field| field.name == column.name) {
                self.columns.push(ColumnDraft::of(column));
            }
        }
        self.saved = table;
        self.checked = self.definition();
    }

    /// The saved list with these fields, when the table's rules allow it. The column only the
    /// editor reads ([`BALLOONED`]) stays as it is.
    fn definition(&self) -> Result<Table, String> {
        let mut table = self.saved.clone();
        table.heading = if self.heading == 1 { Heading::Bottom } else { Heading::Top };
        table.row_height_mm = millimetres(&self.row_height)?;
        for column in table.columns.iter_mut().filter(|column| column.name != BALLOONED) {
            let Some(field) = self.columns.iter().find(|field| field.name == column.name) else { continue };
            column.printed = field.shown;
            column.width_mm = if field.width.trim().is_empty() { None } else { Some(millimetres(&field.width)?) };
        }
        table.validate().map_err(|e| e.to_string())?;
        Ok(table)
    }

    /// What `drawing.table.edit` is given to make the saved list into `table`: the fields that
    /// differ.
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
        if table.overrides != self.saved.overrides {
            set.insert("overrides".into(), json!(table.overrides));
        }
        if table.filter != self.saved.filter {
            set.insert("filter".into(), json!(table.filter));
        }
        set
    }
}

/// The field names list `id`'s rows have, sorted (`drawing.table.inspect`'s `fields`); none when
/// it can't be laid out.
fn row_fields(app: &mut SolveApp, id: u64) -> Vec<String> {
    let inspected = app.run("drawing.table.inspect", json!({"table": ids::encode(id)}));
    inspected.ok().and_then(|reply| serde_json::from_value(reply.get("fields")?.clone()).ok()).unwrap_or_default()
}

/// The Add column menu for list `saved`: the built-in fields and the row properties `fields` no
/// column shows yet, then "New column…".
fn add_items(saved: &Table, fields: &[String]) -> Vec<ui_kit::Item> {
    let shown = |key: &str| saved.columns.iter().any(|c| c.content.0.iter().any(|part| matches!(part, Part::Field { key: read, .. } if read == key)));
    let built_in = |key: &str| PARTS_LIST_FIELDS.iter().any(|field| field.0 == key);
    let mut items: Vec<ui_kit::Item> = PARTS_LIST_FIELDS
        .iter()
        .filter(|field| !shown(field.0))
        .map(|&(key, heading, _)| ui_kit::Item::action(&format!("field:{key}"), heading, ""))
        .collect();
    let properties = fields.iter().filter(|key| !built_in(key) && !shown(key));
    let properties: Vec<ui_kit::Item> = properties.map(|key| ui_kit::Item::action(&format!("property:{key}"), key, "")).collect();
    if !properties.is_empty() {
        items.push(ui_kit::Item::sep());
        items.extend(properties);
    }
    items.push(ui_kit::Item::sep());
    items.push(ui_kit::Item::action("new", tr!("ui.drawing_parts_list.new_column"), ""));
    items
}

/// A new column of list `saved` for row property `key` under `heading`, named as no other is.
fn property_column(saved: &Table, key: &str, heading: &str) -> Column {
    let taken: Vec<&str> = saved.columns.iter().map(|c| c.name.as_str()).collect();
    column_for_property(key, heading, &taken)
}

/// Sends `set` to list `id`'s `drawing.table.edit`, one undo step: whether it went in. A refusal
/// goes to the status bar; an empty `set` sends nothing.
fn edit(app: &mut SolveApp, id: u64, set: Map<String, Value>) -> bool {
    if set.is_empty() {
        return true;
    }
    match app.run("drawing.table.edit", json!({"table": ids::encode(id), "set": set})) {
        Ok(_) => true,
        Err(error) => {
            app.set_status(error, true);
            false
        }
    }
}

/// A typed length in millimetres ("9" or "9 mm"): a finite number only.
fn millimetres(text: &str) -> Result<f64, String> {
    let text = text.trim();
    let number = text.strip_suffix("mm").unwrap_or(text).trim();
    number.parse::<f64>().ok().filter(|value| value.is_finite()).ok_or_else(|| tr!("ui.drawing_parts_list.number").to_owned())
}

/// The panel: while placing, how to place a list; for list `selected`, its fields, ending with
/// Cancel, Apply and OK.
pub(super) fn editor(app: &mut SolveApp, ui: &mut egui::Ui, selected: Option<u64>) {
    let saved = selected.and_then(|id| {
        let drawing = app.session.drawing("drawing.inspect").ok()?;
        drawing.tables.by_id(id).filter(|table| matches!(table.kind, Kind::PartsList(_))).map(|table| (id, table.table.clone()))
    });
    let Some((id, saved)) = saved else {
        // Placing, or an undo took the list away: nothing to edit.
        let cancel = super::inset(ui, |ui| {
            if selected.is_none() {
                ui_kit::text(ui, tr!("ui.drawing_parts_list.place"), ui_kit::Text::Note("drawing_parts_list_place"));
            }
            ui.separator();
            ui_kit::button(ui, tr!("ui.cancel"), Button::Normal).clicked()
        });
        if cancel {
            close_panel(app);
        }
        return;
    };
    let mut draft = app.drawing_workspace.parts_list.take().filter(|d| d.table == id && d.saved == saved).unwrap_or_else(|| Draft::of(id, &saved));
    let model = app.session.doc.name.clone();
    let (cancel, apply, ok, change) = super::inset(ui, |ui| {
        let mut changed = false;
        let mut change = None;
        ui_kit::value_row(ui, tr!("ui.drawing_panel.model"), &model);
        ui_kit::row(ui, tr!("ui.drawing_panel.heading"), |ui| {
            let targets = ["drawing:parts_list:heading:top", "drawing:parts_list:heading:bottom"];
            let segments = ui_kit::Segments { workspace_accent: true, targets: &targets, ..Default::default() };
            changed |= ui_kit::segmented(ui, &mut draft.heading, &[tr!("ui.top"), tr!("ui.bottom")], segments);
        });
        let (_, height) = ui_kit::row(ui, tr!("ui.drawing_panel.row_height"), |ui| super::panels::unit_field(ui, &mut draft.row_height, "", "mm"));
        crate::scenario::publish_target("drawing:parts_list:row_height", height.rect);
        changed |= height.changed();
        ui_kit::section_heading(ui, tr!("ui.drawing_panel.columns"));
        // A list prints at least one column ([`Table::validate`]): its last printed one stays.
        let printed = saved.columns.iter().filter(|c| c.printed).count();
        for column in saved.columns.iter().filter(|column| column.name != BALLOONED) {
            let Some(field) = draft.columns.iter_mut().find(|field| field.name == column.name) else { continue };
            ui_kit::row(ui, &column.heading, |ui| {
                ui.horizontal(|ui| {
                    let shown = ui_kit::checkbox(ui, "", &mut field.shown);
                    crate::scenario::publish_target(&format!("drawing:parts_list:column:{}:shown", column.name), shown.rect);
                    let (_, width) = super::panels::unit_field(ui, &mut field.width, tr!("ui.drawing_panel.auto"), "mm");
                    crate::scenario::publish_target(&format!("drawing:parts_list:column:{}:width", column.name), width.rect);
                    changed |= shown.changed() || width.changed();
                    let removable = !column.printed || printed > 1;
                    let remove = ui
                        .add_enabled_ui(removable, |ui| ui_kit::bin_button(ui, tr!("ui.drawing_parts_list.remove_column")))
                        .inner
                        .backing_on_disabled_hover_text(tr!("ui.drawing_parts_list.last_column"));
                    crate::scenario::publish_target(&format!("drawing:parts_list:column:{}:remove", column.name), remove.rect);
                    if remove.clicked() {
                        change = Some(Change::Remove(column.name.clone()));
                    }
                });
            });
        }
        let just_opened = !draft.menu_open;
        let menu = ui_kit::add_column_button(ui, |ui| {
            let fields = draft.fields.get_or_insert_with(|| row_fields(app, id));
            let output = ui_kit::Menu::items(ui, ui.make_persistent_id("parts_list_add_column"), &add_items(&saved, fields), just_opened);
            if output.close {
                ui.close();
            }
            output.picked
        });
        draft.menu_open = menu.is_some();
        if !draft.menu_open {
            draft.fields = None;
        }
        if let Some(item) = menu.flatten() {
            if let Some(key) = item.id.strip_prefix("field:") {
                change = parts_list_field(key).map(Change::Add);
            } else if let Some(key) = item.id.strip_prefix("property:") {
                change = Some(Change::Add(property_column(&saved, key, &key.to_uppercase())));
            } else if item.id == "new" {
                draft.new_column = Some((String::new(), String::new()));
            }
        }
        if let Some((property, heading)) = &mut draft.new_column {
            let (_, typed) = ui_kit::row(ui, tr!("ui.drawing_parts_list.property"), |ui| ui_kit::text_field_reserving(ui, property, "", 0.0));
            crate::scenario::publish_target("drawing:parts_list:new_column:property", typed.rect);
            let key = property.trim().to_string();
            // Left empty, the heading is the property's name in capitals, as the built-in columns' are.
            let (_, typed) = ui_kit::row(ui, tr!("ui.drawing_parts_list.column_heading"), |ui| {
                ui_kit::text_field_reserving(ui, heading, &key.to_uppercase(), 0.0)
            });
            crate::scenario::publish_target("drawing:parts_list:new_column:heading", typed.rect);
            let heading = if heading.trim().is_empty() { key.to_uppercase() } else { heading.trim().to_string() };
            let (cancel, add) = ui
                .horizontal(|ui| {
                    let cancel = ui_kit::button(ui, tr!("ui.cancel"), Button::Normal).clicked();
                    let add = ui.add_enabled_ui(!key.is_empty(), |ui| ui_kit::button(ui, tr!("ui.drawing_parts_list.add"), Button::Normal));
                    (cancel, add.inner.clicked())
                })
                .inner;
            if add {
                change = Some(Change::Add(property_column(&saved, &key, &heading)));
            }
            if cancel || add {
                draft.new_column = None;
            }
        }
        if changed {
            draft.checked = draft.definition();
        }
        if let Err(why) = &draft.checked {
            ui_kit::text(ui, why, ui_kit::Text::Error("drawing_parts_list_refused"));
        }
        ui_kit::section_heading(ui, tr!("ui.drawing_panel.items"));
        ui_kit::button(ui, tr!("ui.drawing_panel.renumber"), ui_kit::Button::Enabled(false))
            .backing_on_disabled_hover_text(tr!("ui.drawing_parts_list.renumber"));
        ui.separator();
        let valid = draft.checked.is_ok();
        let (cancel, apply, ok) = ui
            .horizontal(|ui| {
                let cancel = ui_kit::button(ui, tr!("ui.cancel"), Button::Normal).clicked();
                let apply = ui.add_enabled_ui(valid, |ui| ui_kit::button(ui, tr!("ui.apply"), Button::Normal)).inner.clicked();
                let ok = ui.add_enabled_ui(valid, |ui| ui_kit::button(ui, tr!("ui.heading_ok"), Button::Normal)).inner.clicked();
                (cancel, apply, ok)
            })
            .inner;
        (cancel, apply, ok, change)
    });
    if cancel {
        close_panel(app);
        return;
    }
    if let Some(change) = change {
        let table = change.on(&draft.saved);
        if edit(app, id, draft.changes(&table)) {
            draft.saved_as(table);
        }
        app.drawing_workspace.parts_list = Some(draft);
        return;
    }
    let set = match &draft.checked {
        Ok(table) if apply || ok => draft.changes(table),
        _ => Map::new(),
    };
    app.drawing_workspace.parts_list = Some(draft);
    if edit(app, id, set) && ok {
        close_panel(app);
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
