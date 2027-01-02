//! A drawing's sheets (#3875, W18 S4): add, change, reorder and delete them, each one undo step of
//! the drawing (none when nothing changes). A sheet is named by its id or, when only one has it,
//! its name.
//!
//! A new sheet takes the paper, border, title block, resolution and scale of the sheet it follows, so a
//! drawing's sheets match unless told otherwise. Changing a sheet's paper regrows its border and zones,
//! which nothing on it is saved against, and moves nothing (S5): the answer lists the sheet's views
//! whose boundary the new paper leaves outside its drawing space. Changing its scale redraws the views
//! that follow it, each about its place, and lists the same; taking the scale away leaves each view the
//! size it was, with the scale as its own. A sheet with anything on it is
//! deleted only with what is on it, when asked, in the same undo step.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Deserialize as _;
use serde_json::Value;
use solidcraft_doc::drawing::{Drawing, Excluded, OnSheet, Sheet, SheetComponent, fields, gost, template};
use solidcraft_doc::ids;
use solidcraft_geom::cell::{PaperText, Part, Source as CellSource};
use solidcraft_geom::drawing_sheet::{DrawingBorderProfile, Margins, Orientation, SheetSize};
use solidcraft_geom::drawing_view::Scale;
use solidcraft_geom::title_block::{CellKind, TitleBlock};

use super::CommandSpec;
use crate::params::{bad, num, str_};
use crate::schema::drawing_sheet::{SheetAddParams, SheetDeleteParams, SheetName, SheetReorderParams, SheetSetParams, SheetsResult};
use crate::schema::drawing_view::OutsideResult;
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const ADD: TypedContract<SheetAddParams> = TypedContract::new();
const SET: TypedContract<SheetSetParams> = TypedContract::new();
const REORDER: TypedContract<SheetReorderParams> = TypedContract::new();
const DELETE: TypedContract<SheetDeleteParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("drawing.sheet.add", "Add Sheet", crate::checked!("drawing.sheet.add", add))
        .icon("new")
        .in_drawing()
        .doc_only()
        .contract(&ADD)
        .output(output_schema_for::<SheetsResult>)
        .params(
            "after?: a sheet (id or name; default the last); name?; size?: {standard: a3} or {custom: {sides_mm: [w, h]}}; \
             orientation?: landscape|portrait; border?: \"iso\" for the ISO 5457 border or \"gost\" for GOST 2.104's; title_block?: a definition, \"built-in\", \"iso-7200\", \"compact\", \"gost-form-1\", \"gost-form-1-assembly\", \"gost-form-2\" or \"gost-form-2a\" (as drawing.sheet.set) or null; a later sheet of a GOST drawing with Form 1 or Form 2 on the GOST frame takes \"gost-form-2a\" unless told otherwise, and copies the typed entries both forms share, apart from the sheet's own number; dpi?: 25..2400; scale?: \"paper:model\" its views follow, or null for none; line_group?: 0.25, 0.35, 0.5, 0.7, 1, 1.4 or 2, or null for the drawing's; line_weights?: {layer: width or null}, its own over the drawing's; terminator?: how its dimension lines and leaders end, filled_arrow, closed_arrow, open_arrow, oblique, dot, open_circle or none, or null for filled_arrow (each defaulting to the sheet it follows); documents?: {source: id, \
             component: id (0 the design)}; excluded?: {count?, print?}; title_block_overrides?: {cell: text} (none of these unless given) → sheet: the new sheet's id, sheets. \
             One undo step.",
        ),
    CommandSpec::new("drawing.sheet.set", "Sheet Settings", crate::checked!("drawing.sheet.set", set)).begins_edit_when(crate::edit_start::changes_editor_fields)
        .icon("settings")
        .in_drawing()
        .doc_only()
        .contract(&SET)
        .output(output_schema_for::<SheetsResult>)
        .params(
            "sheet: id or name; name?, size?, orientation?, border?: \"iso\" for the ISO 5457 border or \"gost\" for GOST 2.104's; margins?: {left_mm?, right_mm?, top_mm?, bottom_mm?} on an existing border; filing_margin?: true for a 20 mm left margin or false to use the saved left margin; title_block?: a definition, \"built-in\", \"iso-7200\" (every ISO 7200 cell), \"compact\" (the built-in block's older 49 mm form, without scale, type, status, language, revision, units and department; its general tolerances empty), \"gost-form-1\" (GOST 2.104's Form 1, a part's, for a first sheet), \"gost-form-1-assembly\" (an assembly's Form 1, without the material), \"gost-form-2\" (Form 2, for a text document's first sheet) or \"gost-form-2a\" (its Form 2a, for a later sheet), or null \
             (a new block keeps the overrides of the text cells it still has), dpi?, scale?: \"paper:model\" such as \"1:2\", which its views with no scale of their own draw at, or null for none \
             (each view then keeps the scale it had as its own), line_group?: the ISO 128 line group its views are drawn in \
             (0.25, 0.35, 0.5, 0.7, 1, 1.4 or 2), or null for the drawing's; line_weights?: {layer: width in mm, text such as \"0.014 in\", or null}, \
             merged into its own (a layer it doesn't set follows the drawing's), or null to drop them all; terminator?: how its dimension lines, leaders and \
             balloons' leaders end, filled_arrow, closed_arrow, open_arrow, oblique, dot, open_circle or none, or null for filled_arrow, what every drawing had before; \
             documents?: {source: id, component: id (0 the design)} or null; excluded?: {count?, print?}; title_block_overrides?: {cell: text, shown in place of \
             its value, or null to drop it} or null to drop them all; sync_sheets?: true to copy the entries to every other GOST sheet that shows that cell, false to keep them on this sheet alone, or omitted to share them with sheets of the same documented component while their cell is empty or had the same text before, except the per-sheet \"sheet\" cell → the drawing's sheets, and after a change of paper, border margins, title block or scale `outside`: the sheet's views, and those the scale redraws on other sheets, whose \
             boundary leaves its drawing space or lies over its title block (none is moved), and after a new title block `lost`: the cells whose typed text \
             it drops. One undo step, none when nothing changes.",
        ),
    CommandSpec::new("drawing.sheet.reorder", "Reorder Sheets", crate::checked!("drawing.sheet.reorder", reorder))
        .icon("reorder")
        .in_drawing()
        .doc_only()
        .contract(&REORDER)
        .output(output_schema_for::<SheetsResult>)
        .params("sheets: every sheet's id, in the new order → the drawing's sheets. One undo step, none for the same order."),
    CommandSpec::new("drawing.sheet.delete", "Delete Sheet", crate::checked!("drawing.sheet.delete", delete))
        .icon("delete")
        .in_drawing()
        .doc_only()
        .contract(&DELETE)
        .output(output_schema_for::<SheetsResult>)
        .params(
            "sheet: id or name (a drawing keeps at least one); contents?: delete, to delete the views on it, their dimensions, notes, centre marks, centre lines and \
             balloons, and the images and sheet sketches and fills on it, with it (without it a sheet with anything on it is refused, naming what) → the drawing's sheets. One undo step.",
        ),
];

/// The drawing's sheets, as each command answers (`sheet`: the one `drawing.sheet.add` made;
/// `outside`: the views `drawing.sheet.set`'s paper, block or scale leaves outside).
fn answer(s: &Session, cmd: &str, sheet: Option<u64>, outside: Vec<OutsideResult>, lost: Vec<String>) -> Result<Value> {
    let sheets = s.drawing(cmd)?.sheets.iter().map(|sheet| SheetName { id: ids::encode(sheet.id), name: sheet.name.clone() }).collect();
    let reply = SheetsResult { sheet: sheet.map(ids::encode), sheets, outside, lost, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// At most this many ids of a kind in a message.
const NAMED: usize = 8;

/// Ids for a message: the first [`NAMED`], then how many more.
fn named(list: &[u64]) -> String {
    let mut named: Vec<String> = list.iter().take(NAMED).map(|id| format!("`{}`", ids::encode(*id))).collect();
    if list.len() > NAMED {
        named.push(format!("{} more", list.len() - NAMED));
    }
    named.join(", ")
}

/// What is on a sheet, for a message: `2 views (…), 1 dimension (…) and 3 balloons (…)`.
fn listed(on: &OnSheet) -> String {
    let kind = |what: &str, list: &[u64]| {
        let s = if list.len() == 1 { "" } else { "s" };
        (!list.is_empty()).then(|| format!("{} {what}{s} ({})", list.len(), named(list)))
    };
    let mut kinds: Vec<String> = [
        kind("view", &on.views),
        kind("dimension", &on.dimensions),
        kind("balloon", &on.balloons),
        kind("image", &on.images),
        kind("revision tag", &on.tags),
        kind("table", &on.tables),
        kind("note", &on.notes),
        kind("centre mark", &on.centre_marks),
        kind("centre line", &on.centre_lines),
        kind("centre circle", &on.centre_circles),
        kind("sheet sketch", &on.sketches),
        kind("sheet fill", &on.fills),
        kind("placed symbol", &on.placed_symbols),
    ]
    .into_iter()
    .flatten()
    .collect();
    let last = kinds.pop().unwrap_or_default();
    if kinds.is_empty() { last } else { format!("{} and {last}", kinds.join(", ")) }
}

/// The position of the sheet `p[key]` names ([`Drawing::sheet_index`]).
fn sheet_at(cmd: &str, d: &Drawing, p: &Value, key: &str) -> Result<usize> {
    let named = str_(p, key).ok_or_else(|| bad(cmd, format!("`{key}` must be a sheet's id or name")))?;
    d.sheet_index(named).map_err(|e| bad(cmd, e.to_string()))
}

/// The settings `p` gives a sheet, over the ones it has. Answers the cells whose typed text a new
/// title block drops ([`Sheet::set_title_block`]).
fn apply(cmd: &str, sheet: &mut Sheet, p: &Value) -> Result<Vec<String>> {
    if let Some(name) = p.get("name") {
        sheet.name = name.as_str().ok_or_else(|| bad(cmd, "`name` must be text"))?.to_string();
    }
    if let Some(size) = p.get("size") {
        sheet.sheet.size = serde_json::from_value::<SheetSize>(size.clone())
            .map_err(|_| bad(cmd, "`size` is {\"standard\": \"a3\"} or {\"custom\": {\"sides_mm\": [w, h]}}"))?;
    }
    if let Some(orientation) = p.get("orientation") {
        sheet.sheet.orientation =
            serde_json::from_value::<Orientation>(orientation.clone()).map_err(|_| bad(cmd, "`orientation` is landscape or portrait"))?;
    }
    if let Some(border) = p.get("border") {
        // A standard border replaces the whole profile; set_border below then applies any margin or filing edits.
        sheet.border = Some(match border.as_str() {
            Some("iso") => DrawingBorderProfile::iso(),
            Some("gost") => gost::border(),
            _ => return Err(bad(cmd, "`border` is \"iso\" or \"gost\"")),
        });
    }
    // Margins and filing change the frame layout the title block and overrides are checked against.
    set_border(cmd, sheet, p)?;
    let lost = match p.get("title_block") {
        None => Vec::new(),
        Some(Value::Null) => sheet.set_title_block(None),
        Some(Value::String(name)) if let Some(block) = template::named_block(name) => sheet.set_title_block(Some(block)),
        Some(block) => {
            let block = serde_json::from_value::<TitleBlock>(block.clone()).map_err(|e| bad(cmd, format!("`title_block`: {e}")))?;
            sheet.set_title_block(Some(block))
        }
    };
    match p.get("title_block_overrides") {
        None => {}
        Some(Value::Null) => sheet.title_block_overrides.clear(),
        Some(Value::Object(cells)) => {
            for (cell, text) in cells {
                let given = match text {
                    Value::Null => {
                        sheet.title_block_overrides.remove(cell);
                        continue;
                    }
                    text => PaperText::deserialize(text).map_err(|_| bad(cmd, format!("`title_block_overrides.{cell}` is text or null")))?,
                };
                // A built-in message as `drawing.inspect` gives one, so what it read can be sent back.
                if let Some(id) = given.message().filter(|id| crate::paper_words::english(id).is_none()) {
                    return Err(bad(cmd, format!("`title_block_overrides.{cell}`: SolidCraft has no built-in message `{id}`")));
                }
                sheet.title_block_overrides.insert(cell.clone(), given);
            }
        }
        Some(_) => return Err(bad(cmd, "`title_block_overrides` is {cell: text or null} or null")),
    }
    if p.get("dpi").is_some() {
        sheet.dpi = num(p, "dpi").ok_or_else(|| bad(cmd, "`dpi` must be a number"))?;
    }
    match p.get("scale") {
        None => {}
        Some(Value::Null) => sheet.scale = None,
        Some(scale) => {
            let scale = serde_json::from_value::<Scale>(scale.clone()).map_err(|e| bad(cmd, format!("`scale`: {e}")))?;
            sheet.scale = Some(scale);
        }
    }
    match p.get("line_group") {
        None => {}
        Some(Value::Null) => sheet.line_group = None,
        Some(group) => sheet.line_group = Some(super::drawing::line_group(cmd, group)?),
    }
    match p.get("terminator") {
        None => {}
        Some(Value::Null) => sheet.terminator = None,
        Some(style) => sheet.terminator = Some(super::drawing::end_style(cmd, style)?),
    }
    if let Some(given) = p.get("line_weights") {
        super::drawing::line_weights(cmd, &mut sheet.line_weights, given)?;
    }
    if let Some(documents) = documents(cmd, p)? {
        sheet.documents = documents;
    }
    if let Some(excluded) = p.get("excluded") {
        // An object of the two flags: anything else (a mistyped key) would change nothing unseen.
        let shape = || bad(cmd, "`excluded` is {count?: true|false, print?: true|false}");
        let excluded = excluded.as_object().filter(|o| o.keys().all(|k| matches!(k.as_str(), "count" | "print"))).ok_or_else(shape)?;
        let flag = |key: &str, was: bool| match excluded.get(key) {
            None => Ok(was),
            Some(Value::Bool(b)) => Ok(*b),
            Some(_) => Err(bad(cmd, format!("`excluded.{key}` is true or false"))),
        };
        sheet.excluded = Excluded { count: flag("count", sheet.excluded.count)?, print: flag("print", sheet.excluded.print)? };
    }
    Ok(lost)
}

/// `p`'s `documents`: `None` when not given, else the component the sheet documents, or none.
fn documents(cmd: &str, p: &Value) -> Result<Option<Option<SheetComponent>>> {
    let Some(documents) = p.get("documents").filter(|documents| !documents.is_null()) else {
        return Ok(p.get("documents").map(|_| None));
    };
    let source = str_(documents, "source").and_then(ids::decode).ok_or_else(|| bad(cmd, "`documents.source` must be a source's id"))?;
    let component =
        documents.get("component").map_or(Some(0), Value::as_u64).ok_or_else(|| bad(cmd, "`documents.component` must be a component id"))?;
    Ok(Some(Some(SheetComponent { source, component })))
}

/// Refuses `p`'s `documents` when its design can't be read ([`Session::drawn`]): the sheet's title
/// block would read another design's fields.
fn check_documents(s: &Session, cmd: &str, p: &Value) -> Result<()> {
    if let Some(Some(documents)) = documents(cmd, p)? {
        let source = documents.source;
        s.drawn(s.drawing(cmd)?, source).map_err(|why| bad(cmd, format!("it documents source {}: {why}", ids::encode(source))))?;
    }
    Ok(())
}

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "drawing.sheet.add";
    check_documents(s, cmd, p)?;
    let record = s.drawing(cmd)?.clone();
    let id = record.allocate_id(&mut s.ids).map_err(|e| bad(cmd, e.to_string()))?;
    let lost = s.edit_drawing(cmd, |d| {
        let after = if p.get("after").is_some() { sheet_at(cmd, d, p, "after")? } else { d.sheets.len().saturating_sub(1) };
        let model = d.sheets.get(after).ok_or_else(|| bad(cmd, "the drawing has no sheet to follow"))?;
        let free = (d.sheets.len() + 1..).map(|n| format!("Sheet {n}")).find(|name| d.sheets.iter().all(|s| s.name != *name)).unwrap_or_default();
        // A new sheet has the profile's border zones, also after one that keeps those it was saved with.
        let mut sheet = Sheet {
            id,
            name: free,
            documents: None,
            excluded: Excluded::default(),
            title_block_overrides: BTreeMap::new(),
            saved_zones: false,
            ..(**model).clone()
        };
        if p.get("title_block").is_none()
            && let Some(block) = gost::following_block(model)
        {
            sheet.set_title_block(Some(block));
        }
        let mut lost = apply(cmd, &mut sheet, p)?;
        // Typed entries shared by the sheets' forms travel to the new sheet, except sheet-only
        // data and component-specific cells of a different documented component. An explicit
        // override list in this call is the new sheet's own.
        if p.get("title_block_overrides").is_none() {
            for (cell, text) in &model.title_block_overrides {
                if shares_override(model, &sheet, cell) {
                    sheet.title_block_overrides.insert(cell.clone(), text.clone());
                }
            }
        }
        lost.extend(drop_unsupported_frame_fields(&mut sheet));
        let copied = p.get("title_block_overrides").is_none();
        let at = after + 1;
        d.sheets.insert(at, Arc::new(sheet));
        if copied {
            // The following sheet's values keep precedence; missing ones come from any other
            // compatible sheet of the same component.
            fill_gost_overrides(d, at);
        }
        Ok(lost)
    })?;
    answer(s, cmd, Some(id), Vec::new(), lost)
}

/// Drops only GOST frame-value overrides the sheet can no longer show: neither its final title
/// block has that text cell nor its final border lays out a GOST frame. Other overrides stay for
/// validation to name, and a title block's own text cell with a frame field's name is kept.
fn drop_unsupported_frame_fields(sheet: &mut Sheet) -> Vec<String> {
    let gost_frame = sheet.gost_frame();
    let dropped: Vec<String> = sheet
        .title_block_overrides
        .keys()
        .filter(|name| {
            solidcraft_geom::drawing_sheet::is_gost_frame_field(name) && !fields::overridable(sheet.title_block.as_ref(), gost_frame, name)
        })
        .cloned()
        .collect();
    for name in &dropped {
        sheet.title_block_overrides.remove(name);
    }
    dropped
}

/// A partial edit of the existing border: keep its grid, marks, line and unedited sides.
fn set_border(cmd: &str, sheet: &mut Sheet, p: &Value) -> Result<()> {
    if p.get("margins").is_none() && p.get("filing_margin").is_none() {
        return Ok(());
    }
    let edit: SheetSetParams = crate::schema::read(cmd, p)?;
    let border = sheet.border.as_mut().ok_or_else(|| bad(cmd, "this sheet has no drawing border to change"))?;
    if let Some(patch) = edit.margins {
        let old = border.margins;
        border.margins = Margins {
            left_mm: patch.left_mm.unwrap_or(old.left_mm),
            right_mm: patch.right_mm.unwrap_or(old.right_mm),
            top_mm: patch.top_mm.unwrap_or(old.top_mm),
            bottom_mm: patch.bottom_mm.unwrap_or(old.bottom_mm),
        };
    }
    if let Some(filing) = edit.filing_margin {
        border.filing_margin = filing;
    }
    Ok(())
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "drawing.sheet.set";
    check_documents(s, cmd, p)?;
    let sync_sheets = match p.get("sync_sheets") {
        None => None,
        Some(Value::Bool(all)) => Some(*all),
        Some(_) => return Err(bad(cmd, "`sync_sheets` is true or false")),
    };
    let before = s.drawing(cmd)?.clone();
    let (id, room, lost) = s.edit_drawing(cmd, |d| {
        let at = sheet_at(cmd, d, p, "sheet")?;
        let sheet = Arc::make_mut(d.sheets.get_mut(at).ok_or_else(|| bad(cmd, "no such sheet"))?);
        let previous = sheet.title_block_overrides.clone();
        let room = |s: &Sheet| (s.sheet, s.title_block.clone(), s.border.map(|b| b.laid_out_margins()));
        let was = room(sheet);
        let was_scale = sheet.scale;
        let mut lost = apply(cmd, sheet, p)?;
        lost.extend(drop_unsupported_frame_fields(sheet));
        let synced: Vec<(String, Option<PaperText>, Option<PaperText>)> = if gost::is_gost_block(sheet.title_block.as_ref()) || sheet.gost_frame() {
            match p.get("title_block_overrides") {
                Some(Value::Null) => previous
                    .iter()
                    .filter(|(cell, _)| cell.as_str() != "sheet")
                    .map(|(cell, before)| (cell.clone(), None, Some(before.clone())))
                    .collect(),
                Some(Value::Object(cells)) => cells
                    .iter()
                    .filter(|(cell, _)| cell.as_str() != "sheet")
                    .filter_map(|(cell, text)| {
                        let before = previous.get(cell).cloned();
                        if text.is_null() {
                            Some((cell.clone(), None, before))
                        } else {
                            sheet.title_block_overrides.get(cell).cloned().map(|now| (cell.clone(), Some(now), before))
                        }
                    })
                    .collect(),
                _ => Vec::new(),
            }
        } else {
            Vec::new()
        };
        let changed = (sheet.id, room(sheet) != was, lost);
        if let (Some(scale), None) = (was_scale, sheet.scale) {
            d.keep_scale(changed.0, scale);
        }
        sync_gost_overrides(d, at, &synced, sync_sheets);
        if p.get("title_block").is_some() && p.get("title_block_overrides").is_none() {
            fill_gost_overrides(d, at);
        }
        // A logo goes with the block that showed it.
        d.drop_unused_images();
        Ok(changed)
    })?;
    // Only a change of paper, laid-out margins or block changes the room views have, and only a change
    // of scale their size, on whichever sheet they are; each view measured once.
    let d = s.drawing(cmd)?;
    let mut on: Vec<u64> = if room { d.on_sheet(id).views } else { Vec::new() };
    if before.own_scale(id) != d.own_scale(id) {
        let drawn_at = |d: &Drawing, view: u64| d.resolve_view(view).ok().map(|r| r.scale.value);
        let resized = d.views.iter().map(|v| v.id).filter(|v| !on.contains(v) && drawn_at(&before, *v) != drawn_at(d, *v));
        let resized: Vec<u64> = resized.collect();
        on.extend(resized);
    }
    let outside = super::drawing_view::outside_results(crate::drawing_view::outside(s, d, &on, cmd)?);
    answer(s, cmd, None, outside, lost)
}

/// Whether `cell` is one of `sheet`'s own cells (scale, sheet number or count), which never
/// travel to another sheet.
fn sheet_only_cell(sheet: &Sheet, cell: &str) -> bool {
    let Some(text) = sheet.title_block.as_ref().and_then(|block| {
        block.cells.iter().find(|entry| entry.name == cell).and_then(|entry| match &entry.kind {
            CellKind::Text(text) => Some(text),
            _ => None,
        })
    }) else {
        return false;
    };
    text.content.0.iter().any(|part| matches!(part, Part::Field { source: CellSource::Sheet, .. }))
}

/// Whether `cell` typed on `source` can be shown by `target` and mean the same thing there:
/// compatible GOST title-block forms or a GOST frame field both borders lay out, never a
/// sheet-only cell such as its scale or sheet count.
fn can_show_override(source: &Sheet, target: &Sheet, cell: &str) -> bool {
    if cell == "sheet" {
        return false;
    }
    let frame = solidcraft_geom::drawing_sheet::is_gost_frame_field(cell);
    let same_forms = gost::is_gost_block(source.title_block.as_ref()) && gost::is_gost_block(target.title_block.as_ref());
    let shared_frame = frame && source.gost_frame() && target.gost_frame();
    (same_forms || shared_frame)
        && fields::overridable(source.title_block.as_ref(), source.gost_frame(), cell)
        && fields::overridable(target.title_block.as_ref(), target.gost_frame(), cell)
        && !sheet_only_cell(source, cell)
        && !sheet_only_cell(target, cell)
}

/// Whether `cell` typed on `source` can be shown by `target` and mean the same thing there:
/// [`can_show_override`], and not between sheets that name different documented components. A
/// sheet that documents nothing shares with the others.
fn shares_override(source: &Sheet, target: &Sheet, cell: &str) -> bool {
    can_show_override(source, target, cell) && !source.documents.zip(target.documents).is_some_and(|(source, target)| source != target)
}

/// Copies each entry of `edits` to the other GOST sheets that can share its meaning: compatible
/// forms or a laid-out frame field, never sheet-only cells. `sync_sheets` chooses the reach:
/// `Some(true)` every other sheet that can show the cell, `Some(false)` this sheet alone, and
/// `None` sheets documenting the same component where the target cell is empty or has the same
/// text the edited sheet had before.
fn sync_gost_overrides(d: &mut Drawing, from: usize, edits: &[(String, Option<PaperText>, Option<PaperText>)], sync_sheets: Option<bool>) {
    if edits.is_empty() || sync_sheets == Some(false) {
        return;
    }
    let Some(source) = d.sheets.get(from).cloned() else { return };
    let source_block = gost::is_gost_block(source.title_block.as_ref());
    let source_frame = source.gost_frame();
    if !source_block && !source_frame {
        return;
    }
    for at in 0..d.sheets.len() {
        if at == from {
            continue;
        }
        let target_block = gost::is_gost_block(d.sheets[at].title_block.as_ref());
        let target_frame = d.sheets[at].gost_frame();
        if !target_block && !target_frame {
            continue;
        }
        let same_forms = source_block && target_block;
        if !same_forms && !(source_frame && target_frame) {
            continue;
        }
        let sheet = Arc::make_mut(&mut d.sheets[at]);
        for (cell, now, before) in edits {
            let shares = match sync_sheets {
                Some(true) => can_show_override(&source, sheet, cell),
                _ => shares_override(&source, sheet, cell),
            };
            if !shares {
                continue;
            }
            if sync_sheets.is_none() {
                let target_now = sheet.title_block_overrides.get(cell);
                if target_now.is_some() && target_now != before.as_ref() {
                    continue;
                }
            }
            match now {
                Some(text) => {
                    sheet.title_block_overrides.insert(cell.clone(), text.clone());
                }
                None => {
                    sheet.title_block_overrides.remove(cell);
                }
            }
        }
    }
}

/// Copies typed entries the other GOST sheets have into the text cells of sheet `at` that has
/// none yet: a GOST sheet given a form that shows more shared fields shows what the drawing's
/// other sheets already carry.
fn fill_gost_overrides(d: &mut Drawing, at: usize) {
    let Some(target_sheet) = d.sheets.get(at).cloned() else { return };
    let target_frame = target_sheet.gost_frame();
    let target_block = gost::is_gost_block(target_sheet.title_block.as_ref());
    if !target_block && !target_frame {
        return;
    }
    let mut target: Vec<String> = if target_block {
        target_sheet
            .title_block
            .as_ref()
            .into_iter()
            .flat_map(|block| block.cells.iter())
            .filter(|cell| matches!(cell.kind, solidcraft_geom::title_block::CellKind::Text(_)))
            .map(|cell| cell.name.clone())
            .filter(|cell| cell != "sheet" && !target_sheet.title_block_overrides.contains_key(cell))
            .collect()
    } else {
        Vec::new()
    };
    if target_frame {
        target.extend(
            solidcraft_geom::drawing_sheet::gost_frame_field_names()
                .filter(|cell| !target_sheet.title_block_overrides.contains_key(*cell))
                .map(str::to_string),
        );
    }
    let mut from_others: BTreeMap<String, PaperText> = BTreeMap::new();
    for (other_at, other) in d.sheets.iter().enumerate() {
        if other_at == at {
            continue;
        }
        for cell in &target {
            if !from_others.contains_key(cell)
                && shares_override(other, &target_sheet, cell)
                && let Some(text) = other.title_block_overrides.get(cell)
            {
                from_others.insert(cell.clone(), text.clone());
            }
        }
    }
    if from_others.is_empty() {
        return;
    }
    let sheet = Arc::make_mut(&mut d.sheets[at]);
    for (cell, text) in from_others {
        sheet.title_block_overrides.entry(cell).or_insert(text);
    }
}

fn reorder(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "drawing.sheet.reorder";
    s.edit_drawing(cmd, |d| {
        let every = || bad(cmd, "`sheets` must list every sheet's id once");
        let order: Vec<u64> = p
            .get("sheets")
            .and_then(Value::as_array)
            .ok_or_else(every)?
            .iter()
            .map(|v| v.as_str().and_then(ids::decode))
            .collect::<Option<_>>()
            .ok_or_else(every)?;
        let mut sheets = Vec::with_capacity(order.len());
        for id in &order {
            let at = d.sheets.iter().position(|s| s.id == *id).ok_or_else(every)?;
            sheets.push(d.sheets.remove(at));
        }
        if !d.sheets.is_empty() {
            return Err(every());
        }
        d.sheets = sheets;
        Ok(())
    })?;
    answer(s, cmd, None, Vec::new(), Vec::new())
}

/// Whether `p` asks for what is in the way to go too: `contents: "delete"`, refused otherwise with
/// `what` goes.
pub(super) fn contents_delete(cmd: &str, p: &Value, what: &str) -> Result<bool> {
    match p.get("contents") {
        None => Ok(false),
        Some(v) if v.as_str() == Some("delete") => Ok(true),
        Some(_) => Err(bad(cmd, format!("`contents` is delete: {what}"))),
    }
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "drawing.sheet.delete";
    let with_contents = contents_delete(cmd, p, "the sheet goes with everything on it")?;
    let editing = s.active_sheet_sketch.clone();
    s.edit_drawing(cmd, |d| {
        let at = sheet_at(cmd, d, p, "sheet")?;
        if d.sheets.len() <= 1 {
            return Err(bad(cmd, "a drawing keeps at least one sheet"));
        }
        let Some(sheet) = d.sheets.get(at).cloned() else { return Ok(()) };
        let on = d.on_sheet(sheet.id);
        if editing.as_ref().is_some_and(|entry| entry.goes_with(d.id, &on)) {
            return Err(bad(cmd, "finish or cancel the sheet sketch before deleting its sheet"));
        }
        if !on.is_empty() && !with_contents {
            let what = listed(&on);
            return Err(bad(cmd, format!("sheet `{}` has {what} on it: give `\"contents\": \"delete\"` to delete them with it", sheet.name)));
        }
        // Nothing on another sheet goes with it: a view there projected or cut from one of its views would
        // be left without its parent.
        let elsewhere: Vec<u64> = d
            .views
            .iter()
            .filter(|v| v.sheet != sheet.id && v.kind.parent().is_some_and(|parent| on.views.binary_search(&parent).is_ok()))
            .map(|v| v.id)
            .collect();
        if !elsewhere.is_empty() {
            let views = named(&elsewhere);
            return Err(bad(
                cmd,
                format!("sheet `{}`'s views have views projected or cut from them on other sheets ({views}): move or delete those first", sheet.name),
            ));
        }
        d.remove_sheet(sheet.id);
        Ok(())
    })?;
    answer(s, cmd, None, Vec::new(), Vec::new())
}

#[cfg(test)]
#[path = "drawing_sheet_tests.rs"]
mod tests;
