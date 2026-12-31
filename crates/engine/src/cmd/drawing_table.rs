//! `drawing.table.add`, `.edit` and `.delete` (#3874): a parts list or a revision table saved on a
//! sheet of the open drawing. Its definition is the record's ([`solidcraft_doc::drawing::table`]).
//! Each is one undo step of the drawing, and none evaluates the model. `drawing.table.inspect` says
//! where a table sits and what it shows, laid out as the sheet draws it
//! ([`crate::drawing_table_paper`]), or why it can't be.
//!
//! Placing a parts list saves the item numbers its view shows, once for each view, so what is
//! printed doesn't move. Numbers are the design's, not the drawing's: undoing the placing puts back
//! only the drawing, as every drawing step does, and the numbers stay, which are the ones the view
//! showed anyway. `drawing.parts_list.renumber` numbers a list's view again, as
//! `assembly.bom.renumber` does, in a step of the drawing: its undo puts back the numbers it changed
//! ([`crate::Snapshot::numbers`]), and every list of that view and every balloon follow.

use std::sync::Arc;

use cad_values::Vec2;
use serde_json::Value;
use solidcraft_doc::bom::Order;
use solidcraft_doc::drawing::table::{Corner, Kind, MassFormat, PartsList, Place, SheetTable};
use solidcraft_doc::drawing::{Drawing, OnSheet, SheetComponent};
use solidcraft_doc::ids;
use solidcraft_geom::Aabb2;
use solidcraft_geom::cell::Warning;
use solidcraft_geom::table::{BALLOONED, Row};
use solidcraft_sketch::PaperFonts;

use super::CommandSpec;
use crate::drawing_scene::sheet_id;
use crate::drawing_table_paper::{Unplaced, drawing_space, place, rows_of};
use crate::drawing_view::Room;
use crate::params::bad;
use crate::schema::drawing_table::{
    AddParams, DeleteParams, DeleteResult, EditParams, InspectOverride, InspectParams, InspectResult, InspectRow, InspectWarning, KindParam, ListSet,
    RenumberParams, RenumberResult, RevisionTableParams, TableResult, TableSet,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const ADD: &str = "drawing.table.add";
/// Paper gap kept between a default-placed table and existing tables it moves past (#28974).
const TABLE_GAP_MM: f64 = 5.0;
const ADD_CONTRACT: TypedContract<AddParams> = TypedContract::new();
const REVISION_TABLE: &str = "drawing.revision_table";
const REVISION_TABLE_CONTRACT: TypedContract<RevisionTableParams> = TypedContract::new();
const EDIT: &str = "drawing.table.edit";
const EDIT_CONTRACT: TypedContract<EditParams> = TypedContract::new();
const DELETE: &str = "drawing.table.delete";
const DELETE_CONTRACT: TypedContract<DeleteParams> = TypedContract::new();
const INSPECT: &str = "drawing.table.inspect";
const INSPECT_CONTRACT: TypedContract<InspectParams> = TypedContract::new();
const RENUMBER: &str = "drawing.parts_list.renumber";
const RENUMBER_CONTRACT: TypedContract<RenumberParams> = TypedContract::new();
/// Why Renumber can't run on a drawing with no parts list: the ribbon's tooltip and the command's refusal.
const NO_PARTS_LIST: &str = "the drawing has no parts list: place one first";

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(ADD, "Add Table", crate::checked!("drawing.table.add", add)).begins_edit()
        .icon("new")
        .in_drawing()
        .doc_only()
        .contract(&ADD_CONTRACT)
        .output(output_schema_for::<TableResult>)
        .params(
            "sheet: id or name; kind: parts_list (at the top right; lists the component its sheet documents, else the design) or \
             revision (at the bottom left); set?: as drawing.table.edit → {table, sheet, record: as saved, warnings?}. A parts \
             list saves the numbers its view shows, if it has none saved, so what is printed doesn't move. One undo step; no \
             model is evaluated.",
        ),
    CommandSpec::new(REVISION_TABLE, "Revision Table", crate::checked!("drawing.revision_table", add_revision_table)).begins_edit()
        .at("DRAWING PARTS", "TABLES")
        .icon("drawing_revision_table")
        .in_drawing()
        .doc_only()
        .contract(&REVISION_TABLE_CONTRACT)
        .output(output_schema_for::<TableResult>)
        .params("sheet: id or name; first?: {revision?, description?, designer?, checker?, date?, hidden?}: when the drawing has no revision yet, its first row, added with the table (the revision, when not given, the drawing's first number) → as drawing.table.add with kind revision: the drawing's revision rows, at the sheet's bottom left. The ribbon's button gives the first row First Issue, today's date and Drawn the name last given. One undo step; no model is evaluated."),
    CommandSpec::new(EDIT, "Edit Table", crate::checked!("drawing.table.edit", edit)).begins_edit_when(crate::edit_start::changes_editor_fields)
        .icon("edit")
        .in_drawing()
        .doc_only()
        .contract(&EDIT_CONTRACT)
        .output(output_schema_for::<TableResult>)
        .params(
            "table: its id; set: {sheet?, list?: {component?, levels?, group_by?, group_children?, show_purchased_contents?, press_in_hardware?: a row for each kind of press-in hardware, true on a new list, mass?: \
             {unit: g|kg|lb, decimals}}, columns?, heading?: top|bottom, row_height_mm?, padding_horizontal_mm? and padding_vertical_mm?: from a cell's text to its lines, 1 on a new table, cap_mm?, filter?, overrides?, place?: \
             {anchor: {corner, offset_mm?}} or {at: [x, y]}}, columns, filter ({only?, ballooned?: sheet|drawing: only the rows \
             a balloon there reads, text?}) and overrides ([{row, column, text}]: row, a row's key or its part number, saved \
             as the key) as a drawing saves them → as drawing.table.add, warnings naming any override that names no row. \
             One undo step, none when nothing changes.",
        ),
    CommandSpec::new(DELETE, "Delete Table", crate::checked!("drawing.table.delete", delete))
        .icon("delete")
        .in_drawing()
        .doc_only()
        .contract(&DELETE_CONTRACT)
        .output(output_schema_for::<DeleteResult>)
        .params("table: its id → {table, balloons?: those that named it, which name no list now}. A sheet's delete counts the tables on it and takes them with `contents: delete`. One undo step."),
    CommandSpec::new(INSPECT, "Inspect Table", crate::checked!("drawing.table.inspect", inspect))
        .icon("inspect")
        .in_drawing()
        .noundo()
        .doc_only()
        .contract(&INSPECT_CONTRACT)
        .output(output_schema_for::<InspectResult>)
        .params(
            "table: its id → {table, sheet, status: ok|failed, why?, outline_mm?: [x0, y0, x1, y1] on the sheet, rows?: [{key, \
             rect_mm, balloons?: how many point at it}] those it shows, listed: how many before its filter, overrides?: [{row, column, text, replaced}], warnings?: \
             [{row?, column, warning: width|height|chars}]}, laid out in the drawing's font as the sheet draws it. Read-only; a parts \
             list showing a mass weighs the design.",
        ),
    CommandSpec::new(RENUMBER, "Renumber", crate::checked!("drawing.parts_list.renumber", renumber))
        .icon("drawing_parts_renumber")
        .in_drawing()
        .enabled(has_parts_list)
        .doc_only()
        .contract(&RENUMBER_CONTRACT)
        .output(output_schema_for::<RenumberResult>)
        .params(
            "table?: a parts list's id (default: the sheet's only parts list when `sheet` is given, else the drawing's only \
             one; with several, give one); sheet?: id or name; start?: 1; step?: 1 (whole numbers, 1 to 999999); order?: \
             item (default: the order the list shows, closing the gaps) | list (by part number). Numbers the rows of the \
             list's view as assembly.bom.renumber does: each level on its own (in all levels, within its parent); locked \
             rows keep their numbers and the others skip them; rows that are gone are forgotten. The numbers are the \
             design's, so every parts list of that view and every balloon that reads one shows them, on every sheet. A \
             list of a linked design is refused. One undo step of the drawing, none when nothing changes; no model is \
             evaluated → {table, component, levels, numbered, rows: as assembly.bom gives them, total_occurrences}",
        ),
];

/// `drawing.revision_table`: `drawing.table.add` with kind `revision`, the ribbon's Revision Table.
/// With `first`, a drawing with no revision yet gets its first row too, in the same undo step.
fn add_revision_table(s: &mut Session, p: &Value) -> Result<Value> {
    let request: RevisionTableParams = crate::schema::read(REVISION_TABLE, p)?;
    let first = match request.first {
        Some(set) if s.drawing(REVISION_TABLE)?.revisions.rows().is_empty() => {
            let id = s.drawing(REVISION_TABLE)?.clone().allocate_id(&mut s.ids).map_err(|e| bad(REVISION_TABLE, e.to_string()))?;
            Some((id, set))
        }
        _ => None,
    };
    let add_params = serde_json::json!({"sheet": request.sheet, "kind": "revision"});
    add_with(s, &add_params, first)
}

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    add_with(s, p, None)
}

/// `drawing.table.add`, and with `first` a revision row added in the same undo step.
fn add_with(s: &mut Session, p: &Value, first: Option<(u64, crate::schema::drawing_revision::RowSet)>) -> Result<Value> {
    let request: AddParams = crate::schema::read(ADD, p)?;
    let record = s.drawing(ADD)?.clone();
    let sheet = sheet_id(&record, &request.sheet, ADD)?;
    let kind = match request.kind {
        KindParam::Revision => Kind::Revision,
        KindParam::PartsList => Kind::PartsList(new_list(s, &record, sheet)?),
    };
    let id = record.allocate_id(&mut s.ids).map_err(|e| bad(ADD, e.to_string()))?;
    let has_place = request.set.place.is_some();
    let overridden = request.set.overrides.is_some();
    let mut table = SheetTable { id, sheet, table: kind.default_table(), place: kind.default_place(), kind };
    apply(s, &record, &mut table, request.set, ADD)?;
    // The first row is part of the table's size: it is cleared of the others with the row in it.
    let add_first = |d: &mut Drawing| -> Result<Vec<String>> {
        if let Some((row, set)) = &first {
            let format = d.dates;
            let record = Arc::make_mut(&mut d.revisions);
            record.add(None, *row).map_err(|e| bad(REVISION_TABLE, e.to_string()))?;
            return super::drawing_revision::apply(record, *row, set, format, REVISION_TABLE);
        }
        Ok(Vec::new())
    };
    let mut warnings = if overridden { named_rows(s, &record, &mut table, ADD)? } else { Vec::new() };
    if !has_place {
        let mut with_first = record.clone();
        add_first(Arc::make_mut(&mut with_first))?;
        clear_default_place(s, &with_first, &mut table);
    }
    let list = listed(&table);
    warnings.extend(s.edit_drawing(ADD, |d| {
        d.tables.add([Arc::new(table)]);
        add_first(d)
    })?);
    answer(s, ADD, id, list, warnings)
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let request: EditParams = crate::schema::read(EDIT, p)?;
    let id = request.table.0;
    let record = s.drawing(EDIT)?.clone();
    let mut table = record.tables.by_id(id).ok_or_else(|| bad(EDIT, format!("the drawing has no table {}", ids::encode(id))))?.clone();
    let before = listed(&table);
    let overridden = request.set.overrides.is_some();
    apply(s, &record, &mut table, request.set, EDIT)?;
    let warnings = if overridden { named_rows(s, &record, &mut table, EDIT)? } else { Vec::new() };
    let list = listed(&table).filter(|list| Some(*list) != before);
    s.edit_drawing(EDIT, |d| {
        let at = d.tables.index_of(id).ok_or_else(|| bad(EDIT, format!("the drawing has no table {}", ids::encode(id))))?;
        if let Some(old) = d.tables.get_mut(at) {
            *old = Arc::new(table);
        }
        Ok(())
    })?;
    answer(s, EDIT, id, list, warnings)
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let request: DeleteParams = crate::schema::read(DELETE, p)?;
    let id = request.table.0;
    let balloons = s.edit_drawing(DELETE, |d| {
        d.tables.by_id(id).ok_or_else(|| bad(DELETE, format!("the drawing has no table {}", ids::encode(id))))?;
        let named = d.balloons.iter().filter(|b| b.parts_list == Some(id)).map(|b| ids::encode(b.id)).collect();
        d.remove_objects(&OnSheet { tables: vec![id], ..Default::default() });
        Ok(named)
    })?;
    serde_json::to_value(DeleteResult { table: ids::encode(id), balloons }).map_err(|e| EngineError::Other(e.to_string()))
}

/// Renumber is offered while the open drawing has a parts list on any sheet (`in_drawing` refuses
/// first when no drawing is open).
fn has_parts_list(s: &Session) -> std::result::Result<(), String> {
    match s.drawing(RENUMBER).map(|d| d.only_parts_list(None)) {
        Ok(Err(lists)) if lists.is_empty() => Err(NO_PARTS_LIST.into()),
        _ => Ok(()),
    }
}

fn renumber(s: &mut Session, p: &Value) -> Result<Value> {
    let request: RenumberParams = crate::schema::read(RENUMBER, p)?;
    let how = super::bom::renumbering(p, Order::Item, RENUMBER)?;
    let record = s.drawing(RENUMBER)?.clone();
    let sheet = request.sheet.as_deref().map(|named| sheet_id(&record, named, RENUMBER)).transpose()?;
    let (id, list) = match request.table {
        Some(table) => {
            let list = record.tables.by_id(table.0).and_then(listed);
            (table.0, list.ok_or_else(|| bad(RENUMBER, format!("`table` {} is no parts list of the drawing", ids::encode(table.0))))?)
        }
        None => record.only_parts_list(sheet).map_err(|lists| {
            let named: Vec<String> = lists.iter().map(|id| ids::encode(*id)).collect();
            match named.as_slice() {
                [] => bad(RENUMBER, NO_PARTS_LIST),
                _ => bad(RENUMBER, format!("give `table`: the drawing has parts lists {}", named.join(", "))),
            }
        })?,
    };
    // Never this design's view in place of a linked design's.
    s.drawn(&record, list.of.source).map_err(|why| bad(RENUMBER, why.to_string()))?;
    let request = list.request();
    let (mut reply, bom) = super::bom::renumber_view(s, &request, how, RENUMBER)?;
    let rows = match reply.get_mut("rows").map(Value::take) {
        Some(Value::Array(rows)) => rows,
        _ => Vec::new(),
    };
    let reply = RenumberResult {
        table: ids::encode(id),
        component: request.source,
        levels: request.view.as_str().to_string(),
        numbered: bom.numbered,
        rows,
        total_occurrences: bom.total.occurrences,
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let request: InspectParams = crate::schema::read(INSPECT, p)?;
    let id = request.table.0;
    let d = s.drawing(INSPECT)?.clone();
    let table = d.tables.by_id(id).ok_or_else(|| bad(INSPECT, format!("the drawing has no table {}", ids::encode(id))))?;
    let sheet = d.sheets.iter().find(|one| one.id == table.sheet).ok_or_else(|| bad(INSPECT, "its sheet is gone"))?;
    let mut reply = InspectResult {
        table: ids::encode(id),
        sheet: ids::encode(table.sheet),
        status: "ok",
        why: None,
        outline_mm: None,
        rows: Vec::new(),
        listed: 0,
        overrides: Vec::new(),
        warnings: Vec::new(),
    };
    // A command waits for a font search, as an export does, so the answer is final.
    let resolved = d.resolved_sheet(sheet).map_err(|error| crate::params::bad(INSPECT, error.to_string()))?;
    match place(s, &d, table, drawing_space(&resolved), &PaperFonts::new(&d.font, &d.language, true)) {
        Err(Unplaced::Failed(why)) => (reply.status, reply.why) = ("failed", Some(why)),
        Err(Unplaced::Pending) => (reply.status, reply.why) = ("failed", Some("its font is still being looked for".into())),
        Ok(placed) => {
            // A row's cells are its printed columns', in order.
            let printed: Vec<&str> = table.table.columns.iter().filter(|c| c.printed).map(|c| c.name.as_str()).collect();
            let column = |at: usize| printed.get(at).map_or_else(String::new, |name| (*name).to_string());
            reply.outline_mm = Some(corners(placed.layout.outline));
            reply.listed = placed.rows.len();
            for row in std::iter::once(&placed.layout.heading).chain(&placed.layout.rows) {
                for (at, cell) in row.cells.iter().enumerate() {
                    if let Some(warning) = cell.warning {
                        reply.warnings.push(InspectWarning { row: row.key.clone(), column: column(at), warning: warning_word(warning) });
                    }
                    if let (Some(replaced), Some(key)) = (&cell.replaced, &row.key) {
                        let text = cell.lines.iter().map(|line| line.text.as_str()).collect::<Vec<_>>().join("\n");
                        reply.overrides.push(InspectOverride { row: key.clone(), column: column(at), text, replaced: replaced.clone() });
                    }
                }
                if let Some(key) = &row.key {
                    let read = placed.rows.iter().find(|one| one.key == *key);
                    let balloons = read.and_then(|one| one.fields.get(BALLOONED)).and_then(|count| count.parse().ok());
                    reply.rows.push(InspectRow { key: key.clone(), rect_mm: corners(row.rect), balloons });
                }
            }
        }
    }
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// The size a new parts list on `sheet` of the open drawing would have, as
/// `drawing.table.add` makes it with nothing `set`: its first columns and the rows it would read, laid out
/// in the drawing's font. The placing tool sizes the outline it snaps by this, once when it starts (#32740).
/// None while a word's font is still being looked for: the tool asks again on a later frame.
pub fn new_size(s: &Session, sheet: u64) -> Result<Option<Vec2>> {
    let d = s.drawing(ADD)?.clone();
    let on = d.sheets.iter().find(|one| one.id == sheet).ok_or_else(|| bad(ADD, format!("the drawing has no sheet {}", ids::encode(sheet))))?;
    let on = d.resolved_sheet(on).map_err(|error| bad(ADD, error.to_string()))?;
    let kind = Kind::PartsList(new_list(s, &d, sheet)?);
    // Not saved, so it needs no id of its own.
    let table = SheetTable { id: 0, sheet, table: kind.default_table(), place: kind.default_place(), kind };
    match place(s, &d, &table, drawing_space(&on), &PaperFonts::new(&d.font, &d.language, false)) {
        Ok(placed) => Ok(Some(placed.layout.outline.size())),
        Err(Unplaced::Pending) => Ok(None),
        Err(Unplaced::Failed(why)) => Err(bad(ADD, why)),
    }
}

fn corners(rect: Aabb2) -> [f64; 4] {
    [rect.min.x, rect.min.y, rect.max.x, rect.max.y]
}

fn warning_word(warning: Warning) -> &'static str {
    match warning {
        Warning::Chars { .. } => "chars",
        Warning::Height => "height",
        Warning::Width => "width",
        Warning::Clipped => "clipped",
        Warning::TooLong => "too_long",
    }
}

/// Move a default-placed table clear of tables already on its sheet and its sheet's title block
/// (#28974), keeping it anchored to its default corner. Does nothing when the sheet has no other
/// tables, when layout fails, or when no direction fits inside the drawing space.
fn clear_default_place(s: &Session, d: &Drawing, table: &mut SheetTable) {
    let Place::Anchor { corner, offset_mm: [dx, dy] } = table.place else { return };
    if !d.tables.iter().any(|other| other.sheet == table.sheet) {
        return;
    }
    let Some(sheet) = d.sheets.iter().find(|one| one.id == table.sheet) else { return };
    // The sheet as it is drawn: on an explicit-ASME sheet the zone strip moves the drawing space
    // and the title block in, as the inspect reply above reads them.
    let Ok(sheet) = d.resolved_sheet(sheet) else { return };
    let Ok(room) = Room::on(&sheet, ADD) else { return };
    let fonts = PaperFonts::new(&d.font, &d.language, true);
    let others: Vec<Aabb2> = d
        .tables
        .iter()
        .filter(|other| other.sheet == table.sheet)
        .filter_map(|other| place(s, d, other, room.space, &fonts).ok())
        .map(|placed| placed.layout.outline)
        .collect();
    if others.is_empty() {
        return;
    }
    let Ok(ours) = place(s, d, table, room.space, &fonts).map(|placed| placed.layout.outline) else { return };
    let ways = match corner {
        Corner::TopRight => [(Vec2::ZERO, Vec2::new(0.0, -1.0)), (Vec2::ZERO, Vec2::new(-1.0, 0.0))],
        Corner::BottomLeft => [(Vec2::ZERO, Vec2::new(0.0, 1.0)), (Vec2::ZERO, Vec2::new(1.0, 0.0))],
        Corner::TopLeft => [(Vec2::ZERO, Vec2::new(0.0, -1.0)), (Vec2::ZERO, Vec2::new(1.0, 0.0))],
        Corner::BottomRight => [(Vec2::ZERO, Vec2::new(0.0, 1.0)), (Vec2::ZERO, Vec2::new(-1.0, 0.0))],
    };
    if let Some(shift) = super::drawing_view::clear_of_with_gap(ours, &others, &room, &ways, TABLE_GAP_MM)
        && (shift.x != 0.0 || shift.y != 0.0)
    {
        table.place = Place::Anchor { corner, offset_mm: [dx + shift.x, dy + shift.y] };
    }
}

/// The list a parts list on `sheet` starts with: what its sheet documents, else the design the
/// drawing is in, else the first it draws; a design `s` can read ([`Session::drawn`]).
fn new_list(s: &Session, d: &Drawing, sheet: u64) -> Result<PartsList> {
    let documents = d.sheets.iter().find(|s| s.id == sheet).and_then(|s| s.documents);
    let design = || d.own_source().or_else(|| d.sources.first().map(|source| source.id)).map(|source| SheetComponent { source, component: 0 });
    let of = documents.or_else(design).ok_or_else(|| bad(ADD, "the drawing draws no design to list"))?;
    s.drawn(d, of.source).map_err(|why| bad(ADD, why.to_string()))?;
    Ok(PartsList {
        of,
        view: Default::default(),
        group: Default::default(),
        fold: false,
        purchased_contents: false,
        mass: MassFormat::default(),
        hardware: true,
    })
}

fn listed(table: &SheetTable) -> Option<PartsList> {
    match table.kind {
        Kind::PartsList(list) => Some(list),
        Kind::Revision => None,
    }
}

/// `set` on `table`, a record not in `d` yet, which `Drawing::validate` checks when it goes in.
fn apply(s: &Session, d: &Drawing, table: &mut SheetTable, set: TableSet, cmd: &str) -> Result<()> {
    if let Some(named) = &set.sheet {
        table.sheet = sheet_id(d, named, cmd)?;
    }
    if let Some(list) = set.list {
        let Kind::PartsList(old) = &mut table.kind else { return Err(bad(cmd, "`list` is for a parts list")) };
        apply_list(s, d, old, list, cmd)?;
    }
    if let Some(place) = set.place {
        table.place = serde_json::from_value(place).map_err(|e| bad(cmd, format!("`place`: {e}")))?;
    }
    table.table = merged(
        &table.table,
        [
            ("columns", set.columns),
            ("heading", set.heading),
            ("row_height_mm", set.row_height_mm),
            ("padding_horizontal_mm", set.padding_horizontal_mm),
            ("padding_vertical_mm", set.padding_vertical_mm),
            ("cap_mm", set.cap_mm),
            ("filter", set.filter),
            ("overrides", set.overrides),
        ],
        cmd,
    )?;
    Ok(())
}

/// `table`'s overrides, just given, each naming its row by the row's key. One that names a row by
/// its part number instead is saved under that row's key, when one row has the number; one that
/// names no row changes nothing on the sheet, so it is kept and said (#29787).
fn named_rows(s: &Session, d: &Drawing, table: &mut SheetTable, cmd: &str) -> Result<Vec<String>> {
    // Too many overrides, or too long, are refused before each is looked for among the rows.
    table.table.validate().map_err(|e| bad(cmd, e.to_string()))?;
    let Ok(rows) = rows_of(s, d, table) else { return Ok(Vec::new()) };
    let mut warnings = Vec::new();
    for o in &mut table.table.overrides {
        if rows.iter().any(|row| row.key == o.row) {
            continue;
        }
        let numbered: Vec<&Row> =
            rows.iter().filter(|row| row.fields.get("part_number").is_some_and(|number| !number.is_empty() && *number == o.row)).collect();
        match numbered.as_slice() {
            [row] => o.row = row.key.clone(),
            [] => warnings.push(format!(
                "the override of `{}` for row `{}` names no row: name a row by its key (drawing.table.inspect lists them) or its part number",
                o.column, o.row
            )),
            _ => warnings.push(format!(
                "the override of `{}` for row `{}` names {} rows by part number: name one by its key (drawing.table.inspect lists them)",
                o.column,
                o.row,
                numbered.len()
            )),
        }
    }
    table.table.validate().map_err(|e| bad(cmd, e.to_string()))?;
    Ok(warnings)
}

/// `set` on a parts list of `d`, in the words it saves them in: a component found in the design it
/// lists ([`Session::drawn`]).
fn apply_list(s: &Session, d: &Drawing, list: &mut PartsList, set: ListSet, cmd: &str) -> Result<()> {
    if let Some(component) = set.component {
        let key = match &component {
            Value::String(key) => key.clone(),
            Value::Number(id) => id.to_string(),
            _ => return Err(bad(cmd, "`component` must be a component id or name")),
        };
        let design = s.drawn(d, list.of.source).map_err(|why| bad(cmd, why.to_string()))?;
        let found = design.doc.resolve_component(&key).map_err(|why| bad(cmd, why.to_string()))?;
        list.of.component = found.ok_or_else(|| bad(cmd, format!("no component `{key}`")))?;
    }
    *list = merged(
        list,
        [
            ("levels", set.levels),
            ("group_by", set.group_by),
            ("group_children", set.group_children),
            ("show_purchased_contents", set.show_purchased_contents),
            ("press_in_hardware", set.press_in_hardware),
            ("mass", set.mass),
        ],
        cmd,
    )?;
    Ok(())
}

/// `record` with `fields`, those given, in place of its own: the record's own reader judges them.
fn merged<T: serde::Serialize + serde::de::DeserializeOwned, const N: usize>(record: &T, fields: [(&str, Option<Value>); N], cmd: &str) -> Result<T> {
    let mut v = serde_json::to_value(record).map_err(|e| EngineError::Other(e.to_string()))?;
    if let Some(saved) = v.as_object_mut() {
        saved.extend(fields.into_iter().filter_map(|(key, value)| Some((key.to_string(), value?))));
    }
    serde_json::from_value(v).map_err(|e| bad(cmd, e.to_string()))
}

/// Table `id` of the open drawing, with `list`'s view numbered when it is new here.
fn answer(s: &mut Session, cmd: &str, id: u64, list: Option<PartsList>, mut warnings: Vec<String>) -> Result<Value> {
    if let Some(list) = list
        && let Err(why) = super::bom::keep_shown_numbers(s, &list.request())
    {
        warnings.push(format!("its item numbers can still move: {why}"));
    }
    let d = s.drawing(cmd)?;
    let table = d.tables.by_id(id).ok_or_else(|| bad(cmd, format!("the drawing has no table {}", ids::encode(id))))?;
    let reply = TableResult {
        table: ids::encode(id),
        sheet: ids::encode(table.sheet),
        record: serde_json::to_value(table).map_err(|e| EngineError::Other(e.to_string()))?,
        warnings,
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

#[cfg(test)]
#[path = "drawing_table_tests.rs"]
mod tests;
