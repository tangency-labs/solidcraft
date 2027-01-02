//! Drawing commands (#3890, K4): make, list, open, close and delete a design's drawings, and read
//! and change the open drawing's own settings. A drawing lives in its design's file
//! ([`solidcraft_doc::Document::drawings`]); while one is open, the drawing commands change it and
//! the model's wait ([`super::Part`]). Each change of a drawing is one undo step of that drawing,
//! and evaluates no model, but a view of another configuration it measures evaluates a copy of the
//! design; the design is unchanged. Making and deleting one are steps of the model, whose list of
//! drawings they change.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_doc::bom::{self, Tree};
use solidcraft_doc::drawing::balloon::balloons_by_row;
use solidcraft_doc::drawing::length_format::{DEFAULT_DENOMINATOR, LengthFormat};
use solidcraft_doc::drawing::table::Kind;
use solidcraft_doc::drawing::view::{Diagonal, MAX_VIEW_DEPTH, View, ViewKind};
use solidcraft_doc::drawing::{self, Drawing, OnSheet, SheetComponent, Source, gost, template};
use solidcraft_doc::drawing_view::ViewDirection;
use solidcraft_doc::ids;
use solidcraft_geom::cell::Warning;
use solidcraft_geom::drawing_sheet::DrawingBorderProfile;
use solidcraft_geom::drawing_view::ProjectedSide;
use solidcraft_geom::paper::annotate::EndStyle;
use solidcraft_geom::paper::line::{LineGroup, LineWeights, Pen, Weight};
use solidcraft_sketch::PaperFonts;

use super::CommandSpec;
use super::design_link::{absolute, link_presence, same_file, stored};
use crate::params::{bad, str_};
use crate::schema::drawing::{
    DrawingCreateParams, DrawingOpenParams, DrawingReplyKind, DrawingSetParams, DrawingSheetShortReply, DrawingShortReply, SheetTemplateChange,
    TemplateApplyParams, TemplateApplyResult, TemplateEntry, TemplateListParams, TemplateListResult, TemplateSaveParams, TemplateSaveResult,
};
use crate::schema::drawing_view::{EndStyleParam, LineGroupParam, TangentEdgesParam};
use crate::schema::{TypedContract, output_schema_for};
use crate::title_block_text::{self, CellText, Note};
use crate::{EngineError, Result, Session};

/// The longest template or source file path taken, in bytes, as the sheet export's.
const MAX_PATH_BYTES: usize = 4096;
const CREATE_CONTRACT: TypedContract<DrawingCreateParams> = TypedContract::new();
const OPEN_CONTRACT: TypedContract<DrawingOpenParams> = TypedContract::new();
const SET_CONTRACT: TypedContract<DrawingSetParams> = TypedContract::new();
const TEMPLATE_APPLY_CONTRACT: TypedContract<TemplateApplyParams> = TypedContract::new();
const TEMPLATE_LIST_CONTRACT: TypedContract<TemplateListParams> = TypedContract::new();
const TEMPLATE_SAVE_CONTRACT: TypedContract<TemplateSaveParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("drawing.create", "Create Drawing", crate::checked!("drawing.create", create)).any_part().icon("new").doc_only().contract(&CREATE_CONTRACT).params(
        "name?: the drawing's name (default: the design's); template?: a built-in's name (drawing.template.list; default iso-a3-part for a part, iso-a2-assembly for an assembly, a design that places components) or a .scdwgt template file (drawing.template.save; a .scdwg drawing file or a .json template file is read too); first_sheet_name?: override the first sheet's name; first_sheet_paper?: override its {size, orientation, dpi}; first_sheet_border?: \"iso\" for ISO 5457 or \"gost\" for GOST 2.104's border, instead of the template's; first_sheet_title_block?: a definition, a named block (built-in, iso-7200, compact, gost-form-1, gost-form-1-assembly, gost-form-2, gost-form-2a) or null for none, instead of the template's; omit_first_sheet_title_block?: true to start the first sheet without its template title block; standard_views?: true to place the front, top, right and isometric views at a fitted scale on the first sheet; language?: the drawing's content language, a BCP 47 tag (default: the template's, en for the ISO built-ins and ru for the GOST ones); units?: \"follow_model\" or one length unit such as \"mm\" (default: the template's); projection?: first or third (angle) (default: the template's, third for the built-ins); font?: the font family its text is set in, by name (default: the template's, the built-in font for the built-ins); text_height?: the height its dimension texts are set at, in millimetres, 1 to 50 (default: the template's, 3.5 for the built-ins); line_group?: the ISO 128 line group its lines are drawn in, by its wide line, one of 0.25, 0.35, 0.5, 0.7, 1, 1.4 or 2 (default: the template's, 0.5 for the built-ins); line_weights?: {layer: width}, a width for any of its layers of lines (visible, hidden, tangent, centre, dimension, section_line, hatching, section_outline: the outline of the material a section cuts, drawn only with a weight of its own, sketch) drawn instead of the line group's: a number of millimetres from 0.05 to 2.11, or text such as \"0.014 in\" (default: the template's); tangent_edges?: hide or show, whether its views draw edges where faces meet smoothly unless a view chooses (default: the template's, hide for the built-ins); source?: another design file to draw instead of this design, which may then be empty: a design file's path of at most 4096 bytes, kept relative to this design's folder when saved. A template with a parts list requires the current design. Adds a drawing of this design (or of the file) made from the template, with ids of its own, and opens it (one undo step of the model). reply?: full (default, as drawing.inspect) or short ({id, name, sheets: [{id, name, views (count)}]})",
    ),
    CommandSpec::new("drawing.template.apply", "Apply Drawing Template", crate::checked!("drawing.template.apply", template_apply))
        .in_drawing()
        .icon("settings")
        .doc_only()
        .contract(&TEMPLATE_APPLY_CONTRACT)
        .output(output_schema_for::<TemplateApplyResult>)
        .params(
            "template: a built-in's name (drawing.template.list) or a .scdwgt template file (drawing.template.save; a .scdwg drawing file or a .json template file is read too); dry_run?: true to answer without changing anything. Each sheet takes the paper, drawing border and title block of the template's sheet in its place (its last for sheets past its own); text typed over a cell stays while the new block has a text cell of that name. The sketches and notes of its sheet format (drawing.template.import) give way to the template's; others stay. Nothing moves → changed: [{sheet, paper, border, title_block, format?, lost: [cells whose typed text is dropped]}] for each sheet that changes, outside: the views on a restyled sheet that fall outside its drawing space or over its title block (as drawing.sheet.set lists them), dry_run. One undo step, none when nothing changes.",
        ),
    CommandSpec::new("drawing.template.save", "Save as Drawing Template", crate::checked!("drawing.template.save", template_save))
        .in_drawing()
        .icon("save")
        .noundo()
        .doc_only()
        .contract(&TEMPLATE_SAVE_CONTRACT)
        .output(output_schema_for::<TemplateSaveResult>)
        .params(
            "path: a .scdwgt file (a .json or .scdwg path gets a .scdwgt file beside it with the same stem) → {path: the file written, bytes, renamed_from?: the requested .json or .scdwg path}. Saves the open drawing as a template with its sheets, borders, title blocks with their logos and plain-text overrides, sheet notes and sketches with fills, table layouts and symbol definitions, projection, units, language, tangent edges, revision numbering, and drawing properties. It clears the drawing number, sources, views with everything in them (notes, dimensions, balloons, placed symbols, GD&T frames and datum features), placed images, revision rows, table row overrides, and the component each sheet documents. A parts list reads the current design's root when a drawing is created from the template. drawing.create and drawing.template.apply accept the template file. A drawing made from the template gets its own copy.",
        ),
    CommandSpec::new("drawing.template.list", "List Drawing Templates", crate::checked!("drawing.template.list", template_list))
        .any_part()
        .icon("list")
        .noundo()
        .doc_only()
        .contract(&TEMPLATE_LIST_CONTRACT)
        .output(output_schema_for::<TemplateListResult>)
        .params(
            "→ templates: [{name, title, assembly: whether it is an assembly's, default: whether drawing.create starts from it for this design}], the built-ins: ISO A4 to A0 for a part and for an assembly, each with the ISO border, the built-in title block and its kind's general tolerances, and GOST A4 to A0 the same way, in Russian, with GOST 2.104's frame and Form 1 (A4 upright)",
        ),
    CommandSpec::new("drawing.list", "List Drawings", list)
        .any_part()
        .icon("list")
        .noundo()
        .doc_only()
        .params("→ drawings: [{id, name, sheets (how many), open}], by name, then id"),
    CommandSpec::new("drawing.open", "Open Drawing", crate::checked!("drawing.open", open))
        .any_part()
        .icon("open")
        .noundo()
        .doc_only()
        .contract(&OPEN_CONTRACT)
        .params("drawing: id (from drawing.list) or name (one only one drawing has); reply?: full (default, as drawing.inspect) or short ({id, name, sheets: [{id, name, views (count)}]}). The drawing commands then change it; the model's wait until drawing.close"),
    CommandSpec::new("drawing.close", "Close Drawing", close)
        .any_part()
        .icon("close")
        .noundo()
        .doc_only()
        .params("→ closed: the drawing's id, or null when none was open"),
    CommandSpec::new("drawing.delete", "Delete Drawing", delete).any_part().icon("delete").doc_only().params(
        "drawing: id or name (one only one drawing has) → deleted: its id; closed when it was open (one undo step of the model)",
    ),
    CommandSpec::new("drawing.inspect", "Inspect Drawing", inspect).in_drawing().icon("inspect").noundo().doc_only().params(
        "→ {id, name, profile (the effective drafting profile, or null if unreadable), profile_differs_from_library: {saved_version, library_version} or null, profile_note: why the saved profile is unreadable, or null, units, projection, updates: automatic or deferred, language, font, line_group, line_weights: {layer: mm} (the layers it sets; the rest are the line group's), tangent_edges: hide or show (what its views follow unless one chooses), length_format: \"decimal\" or {fractional_inch: {denominator}}, show_units: whether its dimensions write the unit after a length, alternate_unit: {unit, decimals, place} or null, dates: how its revision dates show, as drawing.set takes it, view_letters: {reuse, given} (whether a deleted view's letter is given again, and how many letters have been given), font_note: why its text is set in the built-in font instead (the font isn't on this computer, or can't be set on paper), or null, font_fallbacks: which font set each script of its title blocks' text that the drawing's font lacks, as lines such as \"Kana set in BIZ UDPGothic\", properties, sources: [{id, path?: another design's file, as this design's file keeps it; none for the design itself}], sheets: [{id, name, size_mm, orientation, margins: {left_mm, right_mm, top_mm, bottom_mm} and filing_margin (both null without a border), title_block (its definition, or null), title_block_cells: [{name, text, value?, notes?}] (each text cell as the sheet shows it, a cell that shows a logo, its `image` in `title_block`, left out: its fields' values, nothing for one with none, or the text typed over it with the value it hides as `value`; `notes` are what doesn't fit on paper, each {fit: chars (with count and max), height or width}, shown whole, or {refused: why} for a label or value the drawing's font can't set, left off the sheet), frame_cells: [{name, text, value?, notes?}] (on a GOST sheet, the duplicate designation at the upper left and the seven value fields in the additional columns; `value` when typed text hides it; `notes` as for a title-block cell when the text doesn't fit its field), title_block_overrides ({cell: the text typed over it, or {message: id} for a built-in template's words, as the title block's labels}), dpi, line_group (its own, or null for the drawing's), line_weights (its own, over the drawing's), terminator (how its dimension lines and leaders end, or null for a filled arrow), documents, excluded, views: [{id, kind: base|projected|section, parent?, side?, label, dimensions: [ids], balloons: [ids], notes: [ids]}], base views by id, each followed by those projected or cut from it, notes: [ids] (on the sheet itself), tables, images, revision_tags: [ids], each list by id, gdt: {frames: [{id, view, text?: as ⌖ | ⌀0.1Ⓜ | A | B, none while its standard or pick refuses it}], datums: [{id, view, letters}]}, the feature control frames and datum features in its views, by id (drawing.gdt.frame.inspect and drawing.gdt.datum.inspect say what each controls and where it sits): what the sheet shows, as the Browser lists it}], symbols: [{id, name, prompts: [keys]}], placed_symbols: [each as saved: {id, symbol, anchor, at, scale, angle in radians, answers?}], revisions: {rows: [{row, revision, description, designer, checker, date, hidden}], the oldest first (the newest is the drawing's revision), next: the revision a new row gets}}. Read-only.",
    ),
    CommandSpec::new("drawing.set", "Drawing Settings", crate::checked!("drawing.set", set))
        .in_drawing()
        .icon("settings")
        .doc_only()
        .contract(&SET_CONTRACT)
        .params("name?, profile?: a built-in drafting profile id or complete profile record, copied to this drawing and used to format its dimensions. language?: a BCP 47 tag; a drawing saved before the words SolidCraft gives a sheet followed it prints them as it did until its language or profile is set, units?: \"follow_model\" or one length unit such as \"mm\", projection?: first or third (angle), which every projected view follows, updates?: automatic, or deferred: its views follow a changed model only on drawing.update, font?: the font family its text is set in, by name, never a file (\"\": the built-in font). text_height?: the height its dimension texts are set at, in millimetres, 1 to 50 (default: 3.5); a dimension may still set a height of its own. line_group?: the ISO 128 line group its lines are drawn in, by its wide line: 0.25, 0.35, 0.5, 0.7, 1, 1.4 or 2; a sheet or a view may choose another. line_weights?: {layer: width or null}, merged into the ones it has, a width for any of its layers of lines (visible, hidden, tangent, centre, dimension, section_line, hatching, section_outline: the outline of the material a section cuts, drawn only with a weight of its own, sketch) drawn instead of the line group's: a number of millimetres from 0.05 to 2.11, or text such as \"0.014 in\"; null for a layer follows the line group again, null for the whole object clears them all; a sheet may set its own. tangent_edges?: hide or show, whether its views draw edges where faces meet smoothly (a view's own choice wins). revision_numbering?: {start: 0 or 1}, the number new revisions count from: rows already there stay as typed. view_letters_reuse?: whether a deleted view's letter is given again (true, the default) or never (false). length_format?: how a dimension writes a length: decimal (the default), or fractional_inch, as 1 3/8 where the drawing's unit is the inch; fraction_denominator?: 2, 4, 8, 16 (the default), 32 or 64, what fractional_inch rounds to. show_units?: whether a dimension writes the unit after its length, as 80 mm or 3 1/8 in (default: false); after a tolerance, before a fit, and with the number where its own text says {value}; angles keep their degree sign. alternate_unit?: the second unit its dimensions' lengths show (#22084): {unit: a length unit such as in or mm, decimals: 0 to 8, place: brackets (after the first value, as 25 [0.984 in]) or below (on a line under it)}, or null for none (the default). dates?: how its revision dates show: iso (2026-12-21, what a new drawing has), day_month_year_slash (21/12/2026), month_day_year_slash (12/21/2026) or day_month_year_dot (21.12.2026), a day typed in that format stored as ISO and other text as typed; or computer, what a drawing saved before formats has: every date as typed, those the app fills in written as the computer's region writes them. One undo step."),
    CommandSpec::new("drawing.properties", "Drawing Properties", properties).in_drawing().icon("settings").noundo().doc_only().params(
        "→ metadata: the drawing's properties as saved (other tools' keys too); properties: project, part_number, revision, author, organization, description, material, finish and license, each its text or null. The design properties' rules (document.metadata).",
    ),
    CommandSpec::new("drawing.properties.set", "Change Drawing Properties", properties_set).in_drawing().icon("settings").doc_only().params(
        "key and value, or values: {key: value, …} (all or nothing, one undo step), as document.metadata.set takes them → metadata, changed: [keys]",
    ),
    CommandSpec::new("drawing.properties.remove", "Remove Drawing Property", properties_remove)
        .in_drawing()
        .icon("delete")
        .doc_only()
        .params("key, or keys: [keys] → metadata, removed: [keys that were there]"),
];

/// A sheet's `terminator` as given, refused as `cmd` in the words every end style is.
pub(super) fn end_style(cmd: &str, v: &Value) -> Result<EndStyle> {
    serde_json::from_value::<EndStyleParam>(v.clone()).map(|style| style.0).map_err(|e| bad(cmd, format!("`terminator` {e}")))
}

/// `given` (a command's `line_weights`) laid over `weights` (#25625): an object of layers, each a
/// width (a number of millimetres, or text with `mm`, `in` or `"`) or `null` to follow the line group
/// again; `null` for the whole object clears every layer. Layers it doesn't name are kept.
pub(super) fn line_weights(cmd: &str, weights: &mut LineWeights, given: &Value) -> Result<()> {
    let layers = || Pen::NAMES.join(", ");
    match given {
        Value::Null => {
            *weights = LineWeights::default();
            Ok(())
        }
        Value::Object(map) => {
            let mut next = *weights;
            for (name, value) in map {
                let pen =
                    Pen::named(name).ok_or_else(|| bad(cmd, format!("`line_weights`: `{name}` is not a layer; the layers are {}", layers())))?;
                let weight = match value {
                    Value::Null => None,
                    Value::Number(n) => Some(
                        n.as_f64()
                            .ok_or_else(|| bad(cmd, format!("`line_weights.{name}` must be a number")))
                            .and_then(|mm| Weight::mm(mm).map_err(|why| bad(cmd, format!("`line_weights.{name}`: {why}"))))?,
                    ),
                    Value::String(text) => Some(Weight::parse(text).map_err(|why| bad(cmd, format!("`line_weights.{name}`: {why}")))?),
                    _ => return Err(bad(cmd, format!("`line_weights.{name}` must be a width in millimetres, text such as \"0.014 in\", or null"))),
                };
                next.set(pen, weight);
            }
            *weights = next;
            Ok(())
        }
        _ => Err(bad(cmd, format!("`line_weights` must be an object of layers ({}), or null", layers()))),
    }
}

/// A sheet's `line_group` as given, refused as `cmd` in the words every line group is.
pub(super) fn line_group(cmd: &str, v: &Value) -> Result<LineGroup> {
    serde_json::from_value::<LineGroupParam>(v.clone()).map(|group| group.0).map_err(|e| bad(cmd, format!("`line_group` {e}")))
}

/// `font` as given: a font family's name, never a file (drawings name fonts by family, so they
/// travel). Checked as given, before the trim, so a control character or an overlong name is
/// refused even where trimming would hide it; `Drawing::validate` checks the trimmed name the
/// drawing keeps, and a drawing read from a file.
fn font<'a>(cmd: &str, font: Option<&'a str>) -> Result<Option<&'a str>> {
    if let Some(family) = font {
        solidcraft_sketch::check_family(family).map_err(|e| bad(cmd, e.to_string()))?;
    }
    Ok(font.map(str::trim))
}

/// An optional text parameter: absent, or a string.
fn text<'a>(cmd: &str, p: &'a Value, key: &str) -> Result<Option<&'a str>> {
    match p.get(key) {
        None => Ok(None),
        Some(_) => str_(p, key).map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be text"))),
    }
}

/// The design's drawing `p.drawing` names, refused as `cmd`: by its id (drawing.list) first, else
/// by a name only one drawing has, as a sheet is named. A name two drawings share is refused,
/// naming their ids.
pub(super) fn named(cmd: &str, s: &Session, p: &Value) -> Result<u64> {
    let given = str_(p, "drawing").ok_or_else(|| bad(cmd, "`drawing` must be a drawing's id or name (drawing.list)"))?;
    if let Some(d) = ids::decode(given).and_then(|id| s.doc.drawing(id)) {
        return Ok(d.id);
    }
    let called: Vec<u64> = s.doc.drawings.iter().filter(|d| d.name == given).map(|d| d.id).collect();
    match called.as_slice() {
        [id] => Ok(*id),
        [] => Err(bad(cmd, format!("the design has no drawing `{given}`, by id or by name (drawing.list)"))),
        many => {
            let listed: Vec<String> = many.iter().map(|id| ids::encode(*id)).collect();
            Err(bad(cmd, format!("{} drawings are called `{given}`: give one's id ({})", many.len(), listed.join(", "))))
        }
    }
}

fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "drawing.create";
    drawing::check_count(s.doc.drawings.len() + 1).map_err(|e| bad(cmd, e.to_string()))?;
    let request: DrawingCreateParams = crate::schema::read(cmd, p)?;
    let linked = match request.source.as_deref() {
        Some(given) => Some(linked_source(cmd, s, given)?),
        None => None,
    };
    if linked.is_none() && !s.doc.has_something_to_draw() {
        return Err(bad(cmd, "the design is empty: there is nothing to draw yet"));
    }
    let name = request.name.unwrap_or_else(|| s.doc.name.clone());
    let fail = |e: solidcraft_doc::DocError| bad(cmd, e.to_string());
    let from = request.template.as_deref().unwrap_or_else(|| template::default_for(template::is_assembly(&s.doc)));
    let chosen = template_named(cmd, from)?;
    // Not the id of a drawing undo or redo could bring back either.
    let steps = s.undo.iter().chain(&s.redo).filter_map(|step| step.part);
    let taken: BTreeSet<u64> = s.doc.drawings.iter().map(|d| d.id).chain(steps).collect();
    let mut d = template::instantiate(&chosen, &name, &taken, &mut s.ids).map_err(fail)?;
    if (request.omit_first_sheet_title_block
        || request.first_sheet_name.is_some()
        || request.first_sheet_paper.is_some()
        || request.first_sheet_border.is_some()
        || request.first_sheet_title_block.is_some())
        && let Some(sheet) = d.sheets.first_mut()
    {
        let sheet = Arc::make_mut(sheet);
        if let Some(name) = request.first_sheet_name {
            sheet.name = name;
        }
        if let Some(paper) = request.first_sheet_paper {
            sheet.sheet.size = paper.size;
            sheet.sheet.orientation = paper.orientation;
            sheet.dpi = paper.dpi;
        }
        if let Some(border) = request.first_sheet_border.as_deref() {
            sheet.border = Some(if border == "gost" { gost::border() } else { DrawingBorderProfile::iso() });
        }
        if let Some(block) = request.first_sheet_title_block {
            let block = if block.is_null() {
                None
            } else {
                Some(match block.as_str().and_then(template::named_block) {
                    Some(made) => made,
                    None => serde_json::from_value::<solidcraft_geom::title_block::TitleBlock>(block)
                        .map_err(|e| bad(cmd, format!("`first_sheet_title_block`: {e}")))?,
                })
            };
            sheet.set_title_block(block);
        }
        if request.omit_first_sheet_title_block {
            sheet.set_title_block(None);
        }
        // Re-filter after every first-sheet setting (especially a border-only change) against
        // the block and frame that remain, dropping overrides neither can show.
        let block = sheet.title_block.clone();
        sheet.set_title_block(block);
    }
    if let Some(language) = request.language {
        d.language = language;
    }
    if let Some(projection) = request.projection {
        d.projection = projection;
    }
    if let Some(LineGroupParam(group)) = request.line_group {
        d.line_group = group;
    }
    if let Some(given) = &request.line_weights {
        line_weights(cmd, &mut d.line_weights, given)?;
    }
    if let Some(TangentEdgesParam(edges)) = request.tangent_edges {
        d.tangent_edges = Some(edges);
    }
    // The design it is in, unless it draws another design's file.
    let source = d.allocate_id(&mut s.ids).map_err(fail)?;
    // The first sheet documents the design it draws, so its title block shows the design's title,
    // material and mass (#19009). A linked design's file can't be read yet, so it documents nothing.
    if linked.is_none()
        && let Some(sheet) = d.sheets.first_mut()
    {
        Arc::make_mut(sheet).documents = Some(SheetComponent { source, component: 0 });
    }
    d.sources.push(Source { id: source, path: linked });
    if d.tables.iter().any(|table| matches!(table.kind, Kind::PartsList(_))) {
        s.drawn(&d, source).map_err(|why| bad(cmd, why.to_string()))?;
    }
    for table in d.tables.iter_mut() {
        if let Kind::PartsList(list) = &mut Arc::make_mut(table).kind {
            list.of = drawing::SheetComponent { source, component: 0 };
        }
    }
    if let Some(units) = request.units {
        d.units = units;
    }
    if let Some(text_height) = request.text_height {
        d.text_height = text_height;
    }
    if let Some(font) = font(cmd, request.font.as_deref())? {
        d.font = font.to_string();
    }
    d.validate().map_err(fail)?;
    if request.standard_views {
        d = super::drawing_view::first_standard_views(s, &d)?;
    }
    let lists: Vec<_> = d
        .tables
        .iter()
        .filter_map(|table| match &table.kind {
            Kind::PartsList(list) => Some(list.request()),
            _ => None,
        })
        .collect();
    s.open_drawing = Some(d.id);
    s.doc_mut().put_drawing(Arc::new(d));
    for request in &lists {
        // As drawing.table.add does: what is printed doesn't move when the design changes.
        let _ = super::bom::keep_shown_numbers(s, request);
    }
    drawing_reply(s, request.reply)
}

/// The whole path of the design file `given` names as a new drawing's source, or why it can't be one,
/// each refused before the next is asked: the record's rule for a path and the parameter's length,
/// a network location not allowed or a device (judged from the text, before anything asks the disk
/// or the network), a design file's name, not this design's own file, and a file there.
fn linked_source(cmd: &str, s: &Session, given: &str) -> Result<String> {
    drawing::check_source_path(given).map_err(|e| bad(cmd, e.to_string()))?;
    if given.len() > MAX_PATH_BYTES {
        return Err(bad(cmd, format!("`source` is at most {MAX_PATH_BYTES} bytes")));
    }
    let own = s.path.as_deref();
    solidcraft_io::vfs::check_design_path(given, own).map_err(|e| bad(cmd, e.to_string()))?;
    if !solidcraft_io::is_design_path(given) {
        return Err(bad(cmd, format!("{given}: not a .{} design", solidcraft_io::DESIGN_EXT)));
    }
    let file = absolute(Path::new(given));
    if own.is_some_and(|own| same_file(Path::new(own), &file)) {
        return Err(bad(cmd, "`source` is this design's own file: leave it out to draw the design it is in"));
    }
    if let Some(problem) = link_presence(&file, own) {
        return Err(bad(cmd, problem.reason));
    }
    Ok(file.to_string_lossy().into_owned())
}

fn template_apply(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "drawing.template.apply";
    let fail = |e: solidcraft_doc::DocError| bad(cmd, e.to_string());
    let from = text(cmd, p, "template")?.ok_or_else(|| bad(cmd, "`template` must be a template's name (drawing.template.list)"))?;
    let chosen = template_named(cmd, from)?;
    let dry_run = match p.get("dry_run") {
        None => false,
        Some(Value::Bool(dry_run)) => *dry_run,
        Some(_) => return Err(bad(cmd, "`dry_run` is true or false")),
    };
    let record = s.drawing(cmd)?.clone();
    let (applied, changed) = template::apply(&record, &chosen, &mut s.ids).map_err(fail)?;
    // The views on a sheet whose room changed: listed when they fall outside or over the block, never moved.
    let views: Vec<u64> = changed.iter().filter(|c| c.paper || c.border || c.title_block).flat_map(|c| applied.on_sheet(c.sheet).views).collect();
    let outside = super::drawing_view::outside_results(crate::drawing_view::outside(s, &applied, &views, cmd)?);
    let listed = changed
        .iter()
        .map(|c| SheetTemplateChange {
            sheet: ids::encode(c.sheet),
            paper: c.paper,
            border: c.border,
            title_block: c.title_block,
            format: c.format,
            lost: c.lost.clone(),
        })
        .collect();
    // A property the template's notes read and the drawing lacked is a change too, with no sheet's.
    if !dry_run && (!changed.is_empty() || applied.properties != record.properties) {
        s.edit_drawing(cmd, |d| {
            *d = applied;
            Ok(())
        })?;
    }
    let reply = TemplateApplyResult { changed: listed, outside, dry_run, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// The template `from` names: a built-in (drawing.template.list), or a template file read through
/// the file check as every file is.
fn template_named(cmd: &str, from: &str) -> Result<Drawing> {
    if let Some(made) = template::built_in(from) {
        return made.map_err(|e| bad(cmd, e.to_string()));
    }
    if !template_path(from) {
        return Err(bad(cmd, format!("no template `{from}`: a built-in's name (drawing.template.list) or a .scdwgt, .scdwg or .json template file")));
    }
    // A container holds its images beside the record, up to a design file's size.
    let bytes = solidcraft_io::vfs::read(from, solidcraft_io::MAX_DESIGN_BYTES).map_err(|e| bad(cmd, format!("template `{from}`: {e}")))?;
    // A container (a template with a logo keeps its image as a part), or JSON text.
    let read = if solidcraft_io::is_design_container(&bytes) {
        solidcraft_io::read_drawing(&bytes)
            .map_err(|e| e.to_string())
            .and_then(|made| template::check(&made).map(|()| made).map_err(|e| e.to_string()))
    } else {
        std::str::from_utf8(&bytes).map_err(|e| e.to_string()).and_then(|text| template::read(text).map_err(|e| e.to_string()))
    };
    read.map_err(|e| bad(cmd, format!("template `{from}`: {e}")))
}

/// Whether `path` can be a template file's: a .scdwgt template, a .scdwg drawing (a template is a
/// drawing container without views) or a .json template file, at most [`MAX_PATH_BYTES`] long.
fn template_path(path: &str) -> bool {
    path.len() <= MAX_PATH_BYTES && (json_path(path) || solidcraft_io::is_template_path(path))
}

fn json_path(path: &str) -> bool {
    Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("json"))
}

fn template_save(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "drawing.template.save";
    let asked = text(cmd, p, "path")?
        .filter(|path| template_path(path))
        .ok_or_else(|| bad(cmd, "`path` must be a .scdwgt file (or a .json or .scdwg name, saved as .scdwgt beside it)"))?;
    // A template is one .scdwgt container file, its images (a logo) parts of it, never text. A .json
    // name, as templates had, or a .scdwg (drawing) name gets the .scdwgt file beside it with the
    // same stem; the reply names it.
    let current = Path::new(asked).extension().is_some_and(|e| e.eq_ignore_ascii_case(solidcraft_io::TEMPLATE_EXT));
    let path = if current { asked.to_string() } else { Path::new(asked).with_extension(solidcraft_io::TEMPLATE_EXT).to_string_lossy().into_owned() };
    solidcraft_io::vfs::check(&path).map_err(|e| EngineError::Other(e.to_string()))?;
    let made = template::from_drawing(s.drawing(cmd)?).map_err(|e| bad(cmd, e.to_string()))?;
    let bytes = solidcraft_io::write_drawing_container(&made).map_err(|e| bad(cmd, e.to_string()))?;
    if bytes.len() > solidcraft_io::MAX_DESIGN_BYTES {
        return Err(bad(cmd, format!("the template is over {} MiB, more than a template file may be", solidcraft_io::MAX_DESIGN_BYTES >> 20)));
    }
    // Checked again just before writing, as the sheet export does.
    solidcraft_io::vfs::check(&path).map_err(|e| EngineError::Other(e.to_string()))?;
    solidcraft_io::write_atomic(Path::new(&path), &bytes, false).map_err(|e| EngineError::Other(e.to_string()))?;
    let renamed_from = (path != asked).then(|| asked.to_string());
    let reply = TemplateSaveResult { path, bytes: bytes.len(), renamed_from, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

fn template_list(s: &mut Session, _p: &Value) -> Result<Value> {
    let default = template::default_for(template::is_assembly(&s.doc));
    let entry = |name: &str| TemplateEntry {
        name: name.into(),
        title: template::title(name).unwrap_or_default(),
        assembly: template::assembly(name).unwrap_or_default(),
        default: name == default,
    };
    let templates = template::BUILT_INS.iter().map(|name| entry(name)).collect();
    serde_json::to_value(TemplateListResult { templates, param_warnings: Vec::new() }).map_err(|e| EngineError::Other(e.to_string()))
}

fn list(s: &mut Session, _p: &Value) -> Result<Value> {
    let listed: Vec<Value> = s
        .doc
        .drawings
        .iter()
        .map(|d| json!({"id": ids::encode(d.id), "name": d.name, "sheets": d.sheets.len(), "open": s.open_drawing == Some(d.id)}))
        .collect();
    Ok(json!({"drawings": listed}))
}

fn open(s: &mut Session, p: &Value) -> Result<Value> {
    let request: DrawingOpenParams = crate::schema::read("drawing.open", p)?;
    s.open_drawing = Some(named("drawing.open", s, p)?);
    drawing_reply(s, request.reply)
}

/// Avoid inspecting title blocks and their text when only the drawing's identity is needed.
fn drawing_reply(s: &mut Session, reply: DrawingReplyKind) -> Result<Value> {
    if reply == DrawingReplyKind::Full {
        return inspect(s, &Value::Null);
    }
    let d = s.drawing("drawing.inspect")?;
    let mut views = BTreeMap::<u64, usize>::new();
    for view in &d.views {
        *views.entry(view.sheet).or_default() += 1;
    }
    let reply = DrawingShortReply {
        id: ids::encode(d.id),
        name: d.name.clone(),
        sheets: d
            .sheets
            .iter()
            .map(|sheet| DrawingSheetShortReply {
                id: ids::encode(sheet.id),
                name: sheet.name.clone(),
                views: views.get(&sheet.id).copied().unwrap_or_default(),
            })
            .collect(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

fn close(s: &mut Session, _p: &Value) -> Result<Value> {
    Ok(json!({"closed": s.open_drawing.take().map(ids::encode)}))
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let id = named("drawing.delete", s, p)?;
    if s.open_drawing == Some(id) {
        s.open_drawing = None;
    }
    s.doc_mut().drawings.retain(|d| d.id != id);
    Ok(json!({"deleted": ids::encode(id)}))
}

/// Resolve a view reference once, with ids taking priority over display labels.
pub(crate) fn resolve_view_label(s: &Session, cmd: &str, given: &str) -> Result<u64> {
    let given = given.trim();
    let d = s.drawing(cmd)?;
    if let Some(view) = ids::decode(given).and_then(|id| d.view(id)) {
        return Ok(view.id);
    }
    // Its label's words as the sheet prints them.
    let words: &dyn Fn(&solidcraft_geom::cell::PaperText) -> std::borrow::Cow<'_, str> = &|text| crate::paper_words::resolve(&d.language, text);
    // Check every text form together: a name must not hide another view's label.
    let matches: Vec<_> = d
        .views
        .iter()
        .filter(|view| {
            view.saved_name().is_some_and(|name| name.trim() == given)
                || view.called(words).is_some_and(|label| label.trim() == given)
                || view_label(d, view).trim() == given
        })
        .collect();
    if let [view] = matches.as_slice() {
        return Ok(view.id);
    }
    // An unknown view keeps the refusal it always had; the labels follow it.
    let reason = if matches.is_empty() { format!("the drawing has no view {given}") } else { format!("ambiguous view label `{given}`") };
    let candidates: Vec<_> = if matches.is_empty() { d.views.iter().collect() } else { matches };
    let labels: Vec<_> = candidates
        .iter()
        .take(8)
        .map(|view| {
            let label = view.saved_name().map(str::to_string).or_else(|| view.called(words)).unwrap_or_else(|| view_label(d, view));
            format!("{label} ({})", ids::encode(view.id))
        })
        .collect();
    Err(bad(cmd, format!("{reason}; candidate labels (up to 8): {}", labels.join(", "))))
}

/// What view `view` is called until views have saved names: which way it looks, where it sits of
/// the view it is made from, or what it is a section of (`Front`, `Right of Front`, `Section of
/// Front`, `Pictorial above right of Front`, `Auxiliary of Right of Front`).
pub(super) fn view_label(d: &Drawing, view: &View) -> String {
    let mut label = String::new();
    let mut at = view;
    for _ in 0..MAX_VIEW_DEPTH {
        match &at.kind {
            ViewKind::Flat { body, .. } => {
                label.push_str("Flat pattern of ");
                label.push_str(body);
                break;
            }
            ViewKind::Base { view: ViewDirection::Named(named), .. } => {
                let name = super::drawing_view::snake_name(*named).replace('_', " ");
                let mut letters = name.chars();
                label.extend(letters.next().map(|first| first.to_ascii_uppercase()));
                label.push_str(letters.as_str());
                break;
            }
            ViewKind::Base { .. } => {
                label.push_str("Custom");
                break;
            }
            ViewKind::Projected { parent, side } => {
                label.push_str(match side {
                    ProjectedSide::Left => "Left of ",
                    ProjectedSide::Right => "Right of ",
                    ProjectedSide::Above => "Above ",
                    ProjectedSide::Below => "Below ",
                });
                let Some(next) = d.view(*parent) else { break };
                at = next;
            }
            ViewKind::Section { parent, .. } => {
                label.push_str("Section of ");
                let Some(next) = d.view(*parent) else { break };
                at = next;
            }
            ViewKind::Pictorial { parent, diagonal, .. } => {
                label.push_str(match diagonal {
                    Diagonal::AboveRight => "Pictorial above right of ",
                    Diagonal::AboveLeft => "Pictorial above left of ",
                    Diagonal::BelowRight => "Pictorial below right of ",
                    Diagonal::BelowLeft => "Pictorial below left of ",
                });
                let Some(next) = d.view(*parent) else { break };
                at = next;
            }
            ViewKind::Auxiliary { parent, .. } | ViewKind::Looking { parent, .. } => {
                label.push_str("Auxiliary of ");
                let Some(next) = d.view(*parent) else { break };
                at = next;
            }
            ViewKind::Detail { parent, .. } => {
                label.push_str("Detail of ");
                let Some(next) = d.view(*parent) else { break };
                at = next;
            }
        }
    }
    label
}

/// `objects`, each under the view `view_of` gives it, by view id; one with no view is left out.
fn by_view(objects: &[u64], view_of: impl Fn(u64) -> Option<u64>) -> BTreeMap<u64, Vec<String>> {
    let mut by_view: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    for &object in objects {
        if let Some(view) = view_of(object) {
            by_view.entry(view).or_default().push(ids::encode(object));
        }
    }
    by_view
}

/// What sheet `id` shows as `drawing.inspect` lists it, from the one rule the Browser and a sheet's delete
/// read ([`Drawing::on_sheet`]): its views ([`sheet_views`]), each with the dimensions, balloons and notes in
/// it, and the notes on the sheet itself, its tables, images and revision tags, each list by id, and the
/// GD&T in its views ([`sheet_gdt`]).
fn sheet_contents(d: &Drawing, id: u64) -> [(&'static str, Value); 6] {
    let on = d.on_sheet(id);
    let in_views = [
        by_view(&on.dimensions, |object| d.dimension(object).map(|dimension| dimension.view)),
        by_view(&on.balloons, |object| d.balloons.by_id(object).map(|balloon| balloon.view)),
        by_view(&on.notes, |object| d.notes.by_id(object).and_then(|note| note.anchor.view())),
    ];
    let encoded = |objects: &[u64]| objects.iter().map(|object| ids::encode(*object)).collect::<Vec<_>>();
    let on_sheet: Vec<u64> = on.notes.iter().copied().filter(|note| d.notes.by_id(*note).is_some_and(|note| note.anchor.view().is_none())).collect();
    [
        ("views", json!(sheet_views(d, &on.views, &in_views))),
        ("notes", json!(encoded(&on_sheet))),
        ("tables", json!(encoded(&on.tables))),
        ("images", json!(encoded(&on.images))),
        ("revision_tags", json!(encoded(&on.tags))),
        ("gdt", sheet_gdt(d, &on)),
    ]
}

/// The feature control frames and datum features `on` a sheet as `drawing.inspect` lists them, each
/// with its view and what it says. Where one sits is its own inspect's to answer: that lays its view
/// out, and this reply is also what making and opening a drawing give.
fn sheet_gdt(d: &Drawing, on: &OnSheet) -> Value {
    let standard = d.gdt_standard_in_use();
    let frames = on.feature_frames.iter().filter_map(|id| d.feature_frame(*id)).map(|frame| {
        let mut entry = json!({"id": ids::encode(frame.id), "view": ids::encode(frame.view)});
        if let Ok(text) = frame.check(standard).and_then(|()| frame.frame(standard).text().map_err(|e| e.0.to_string())) {
            entry["text"] = json!(text);
        }
        entry
    });
    let datums = on.datum_features.iter().filter_map(|id| d.datum_feature(*id));
    let datums = datums.map(|datum| json!({"id": ids::encode(datum.id), "view": ids::encode(datum.view), "letters": datum.letters}));
    json!({"frames": frames.collect::<Vec<_>>(), "datums": datums.collect::<Vec<_>>()})
}

/// A sheet's views `on` (by id, as [`Drawing::on_sheet`] lists them) as `drawing.inspect` lists them:
/// those with no parent on it by id, each followed by the views projected from it. `[dimensions,
/// balloons, notes]` hold each view's, by its id.
fn sheet_views(d: &Drawing, on: &[u64], [dimensions, balloons, notes]: &[BTreeMap<u64, Vec<String>>; 3]) -> Vec<Value> {
    let mut first = Vec::new();
    let mut projected: BTreeMap<u64, Vec<&View>> = BTreeMap::new();
    for view in on.iter().filter_map(|id| d.view(*id)) {
        match view.kind.parent() {
            Some(parent) if on.binary_search(&parent).is_ok() => projected.entry(parent).or_default().push(view),
            _ => first.push(view),
        }
    }
    let mut stack: Vec<&View> = first.into_iter().rev().collect();
    let mut listed = Vec::with_capacity(on.len());
    while let Some(view) = stack.pop() {
        let mut entry = json!({
            "id": ids::encode(view.id),
            "kind": view.kind.name(),
            "label": view_label(d, view),
            "dimensions": dimensions.get(&view.id).map_or(&[][..], Vec::as_slice),
            "balloons": balloons.get(&view.id).map_or(&[][..], Vec::as_slice),
            "notes": notes.get(&view.id).map_or(&[][..], Vec::as_slice),
        });
        if let Some(parent) = view.kind.parent() {
            entry["parent"] = json!(ids::encode(parent));
        }
        // A side (a projected view) or a diagonal (a pictorial view), by the name the command takes.
        if let Some(side) = view.kind.beside() {
            entry["side"] = json!(side);
        }
        listed.push(entry);
        if let Some(children) = projected.get(&view.id) {
            stack.extend(children.iter().rev());
        }
    }
    listed
}

/// The drawing open, as `drawing.inspect` answers, which making and opening one answer too.
fn inspect(s: &mut Session, _p: &Value) -> Result<Value> {
    let cmd = "drawing.inspect";
    let d = s.drawing(cmd)?;
    let state = s.model.state();
    // One tree for the drawing: each component it documents is weighed once.
    let mut tree = Tree::new(&s.doc, &state);
    let mut sheets = Vec::with_capacity(d.sheets.len());
    // The title blocks' text, labels too, for which font set each script the drawing's font lacks.
    let mut texts: Vec<String> = Vec::new();
    for (at, sheet) in d.sheets.iter().enumerate() {
        let size = sheet.sheet.size_mm().map_err(|e| bad(cmd, e.to_string()))?;
        let cells = title_block_cells(s, &mut tree, d, at)?;
        texts.extend(cells.iter().filter_map(|cell| cell["text"].as_str()).map(str::to_string));
        let frame_cells = frame_cells(s, &mut tree, d, at);
        texts.extend(frame_cells.iter().filter_map(|cell| cell["text"].as_str()).map(str::to_string));
        let labels = sheet.title_block.iter().flat_map(|block| &block.cells).filter_map(|cell| cell.label.as_ref());
        texts.extend(labels.map(|label| crate::paper_words::resolve(&d.language, &label.text).into_owned()));
        let mut listed = json!({
            "id": ids::encode(sheet.id),
            "name": sheet.name,
            "size_mm": [size.x, size.y],
            "orientation": sheet.sheet.orientation,
            "margins": sheet.border.map(|b| b.margins),
            "filing_margin": sheet.border.map(|b| b.filing_margin),
            "title_block": sheet.title_block,
            "title_block_cells": cells,
            "frame_cells": frame_cells,
            "title_block_overrides": sheet.title_block_overrides,
            "dpi": sheet.dpi,
            "scale": sheet.scale,
            "line_group": sheet.line_group,
            "terminator": sheet.terminator,
            "line_weights": sheet.line_weights,
            "documents": sheet.documents.map(|c| json!({"source": ids::encode(c.source), "component": c.component})),
            "excluded": sheet.excluded,
        });
        for (key, list) in sheet_contents(d, sheet.id) {
            listed[key] = list;
        }
        sheets.push(listed);
    }
    let parts_lists = parts_lists(s, d, &mut tree);
    let profile = d.readable_drafting_profile();
    Ok(json!({
        "id": ids::encode(d.id),
        "name": d.name,
        "units": d.units,
        "projection": d.projection,
        "updates": d.updates,
        "language": d.language,
        "font": d.font,
        "profile": profile.as_ref().ok(),
        "profile_differs_from_library": profile.as_ref().ok().and_then(|p| p.differs_from_library()).map(|(saved, library)| json!({"saved_version": saved, "library_version": library})),
        "profile_note": profile.err().map(|error| error.to_string()),
        "line_group": d.line_group,
        "line_weights": d.line_weights,
        "text_height": d.text_height,
        "tangent_edges": d.tangent_edges.unwrap_or_default(),
        "view_letters": d.view_letters,
        "length_format": d.length_format,
        "show_units": d.show_units,
        "alternate_unit": d.alternate_unit,
        "dates": d.dates,
        "font_note": solidcraft_sketch::paper_font_note(&solidcraft_sketch::font_dirs(), &d.font),
        "font_fallbacks": solidcraft_sketch::paper_fallback_notes(&solidcraft_sketch::font_dirs(), &d.font, &d.language, texts.iter().map(String::as_str)),
        "properties": d.properties,
        "sources": d.sources.iter().map(|source| listed_source(s.path.as_deref(), source)).collect::<Vec<_>>(),
        "sheets": sheets,
        "parts_lists": parts_lists,
        "symbols": d.symbols.iter().map(|symbol| json!({"id": ids::encode(symbol.id), "name": symbol.name, "prompts": symbol.prompts()})).collect::<Vec<_>>(),
        "placed_symbols": d.placed_symbols.iter().map(|placed| &**placed).collect::<Vec<_>>(),
        "revisions": {
            "numbering": d.revisions.numbering,
            "rows": super::drawing_revision::rows(&d.revisions),
            "next": d.revisions.next_revision(None),
            "issued": super::drawing_revision::issued(&d.revisions),
            "tags": super::drawing_revision::tags(&d.revisions),
        },
    }))
}

/// A source as `drawing.inspect` lists it: another design's file as the file of the design saved at
/// `design` keeps it (relative to its folder), the design itself by its id alone.
fn listed_source(design: Option<&str>, source: &Source) -> Value {
    match &source.path {
        None => json!({"id": ids::encode(source.id)}),
        Some(path) => json!({"id": ids::encode(source.id), "path": stored(design, Path::new(path))}),
    }
}

/// Each parts list with how many balloons point at each of its rows, its editor's ballooned column
/// (`drawing.inspect`): null for a list that can't be made, its component deleted or too large, or its design unread.
fn parts_lists(s: &Session, d: &Drawing, tree: &mut Tree<'_>) -> Vec<Value> {
    let lists = ballooned(s, d, tree).into_iter().map(|(id, rows)| {
        let rows = rows.map(|rows| rows.into_iter().map(|(item, balloons)| json!({"item": item, "balloons": balloons})).collect::<Vec<_>>());
        json!({"table": ids::encode(id), "ballooned": rows})
    });
    lists.collect()
}

/// Each parts list of `d` by id, with how many balloons point at each of its rows by item, in its
/// order: none for a list that can't be made. One count for `drawing.inspect` and `drawing.check`.
/// `tree` is this design's (`s`), so a list counts only when its source means this design
/// ([`Session::drawn`]): a list of a design that can't be read, or of another, counts none.
pub(super) fn ballooned(s: &Session, d: &Drawing, tree: &mut Tree<'_>) -> Vec<(u64, Option<Vec<(String, usize)>>)> {
    let reading = d.balloons_by_list();
    let lists = d.tables.iter().filter_map(|t| if let Kind::PartsList(list) = &t.kind { Some((t.id, list)) } else { None });
    lists
        .map(|(id, list)| {
            let this_design = s.drawn(d, list.of.source).is_ok_and(|on| std::ptr::eq(on, s));
            let rows = this_design
                .then(|| bom::list_with(tree, &list.request(), true).ok())
                .flatten()
                .map(|listed| balloons_by_row(reading.get(&id).map_or(&[], Vec::as_slice), &listed, tree));
            (id, rows)
        })
        .collect()
}

/// The text cells of sheet `at`'s title block as the sheet shows them (`drawing.inspect`), each
/// with what doesn't fit on paper or why its text is off the sheet.
fn title_block_cells(s: &Session, tree: &mut Tree<'_>, d: &Drawing, at: usize) -> Result<Vec<Value>> {
    let shown = title_block_text::shown(s, tree, d, at);
    // Laid out for its notes only: nothing is placed on a sheet here.
    // `Drawing::validate` checks the layout, so an error here is a drawing that skipped it.
    let block = match d.sheets.get(at) {
        Some(sheet) => sheet.title_block.as_ref().zip(d.sheet_title_block_layout(sheet)?),
        None => None,
    };
    let notes = block
        .map(|(block, placed)| {
            title_block_text::lay(block, &placed, &PaperFonts::new(&d.font, &d.language, true), &shown, &d.language, d.dates, d.prints_as_saved).notes
        })
        .unwrap_or_default();
    let cell = |shown: &CellText| {
        let mut cell = json!({"name": shown.name, "text": shown.text});
        if let Some(value) = &shown.replaced {
            cell["value"] = json!(value);
        }
        let notes = notes_json(&notes, &shown.name);
        if !notes.is_empty() {
            cell["notes"] = json!(notes);
        }
        cell
    };
    Ok(shown.iter().map(cell).collect())
}

/// The notes of cell `name`, as `drawing.inspect` lists what doesn't fit on paper or why its text
/// is off the sheet.
fn notes_json(notes: &[(String, Note)], name: &str) -> Vec<Value> {
    notes
        .iter()
        .filter(|(cell, _)| cell == name)
        .map(|(_, note)| match note {
            Note::Fit(Warning::Chars { count, max }) => json!({"fit": "chars", "count": count, "max": max}),
            Note::Fit(Warning::Height) => json!({"fit": "height"}),
            Note::Fit(Warning::Width) => json!({"fit": "width"}),
            Note::Fit(Warning::Clipped) => json!({"fit": "clipped"}),
            Note::Fit(Warning::TooLong) => json!({"fit": "too_long"}),
            Note::Refused(why) => json!({"refused": why}),
        })
        .collect()
}

/// The value fields of a GOST sheet's frame as it shows them (`drawing.inspect`): the duplicate
/// designation upside down at the upper left and the additional columns' value cells, each with
/// the text shown, when typed text hides it the value it hides, and what doesn't fit in its field.
fn frame_cells(s: &Session, tree: &mut Tree<'_>, d: &Drawing, at: usize) -> Vec<Value> {
    let shown = title_block_text::shown_frame(s, tree, d, at);
    let notes = d
        .sheets
        .get(at)
        .and_then(|sheet| d.sheet_border_layout(sheet).ok().flatten())
        .map(|layout| title_block_text::lay_frame(&layout, &PaperFonts::new(&d.font, &d.language, true), &shown, &d.language).notes)
        .unwrap_or_default();
    shown
        .into_iter()
        .map(|shown| {
            let mut cell = json!({"name": shown.name, "text": shown.text});
            if let Some(value) = shown.replaced {
                cell["value"] = json!(value);
            }
            let notes = notes_json(&notes, &shown.name);
            if !notes.is_empty() {
                cell["notes"] = json!(notes);
            }
            cell
        })
        .collect()
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "drawing.set";
    let request: DrawingSetParams = crate::schema::read(cmd, p)?;
    s.edit_drawing(cmd, |d| {
        if let Some(profile) = request.profile {
            d.drafting_profile = Some(profile.0);
            d.use_profile_zones();
            d.prints_as_saved = false;
        }
        if let Some(name) = request.name {
            d.name = name;
        }
        if let Some(language) = request.language {
            d.language = language;
            d.prints_as_saved = false;
        }
        if let Some(units) = request.units {
            d.units = units;
        }
        if let Some(projection) = request.projection {
            d.projection = projection;
        }
        if let Some(updates) = request.updates {
            d.updates = updates;
        }
        if let Some(LineGroupParam(group)) = request.line_group {
            d.line_group = group;
        }
        if let Some(given) = &request.line_weights {
            line_weights(cmd, &mut d.line_weights, given)?;
        }
        if let Some(TangentEdgesParam(edges)) = request.tangent_edges {
            d.tangent_edges = Some(edges);
        }
        if let Some(font) = font(cmd, request.font.as_deref())? {
            d.font = font.to_string();
        }
        if let Some(text_height) = request.text_height {
            d.text_height = text_height;
        }
        if let Some(numbering) = request.revision_numbering {
            Arc::make_mut(&mut d.revisions).numbering = numbering;
        }
        if let Some(reuse) = request.view_letters_reuse {
            d.view_letters.reuse = reuse;
        }
        if request.length_format.is_some() || request.fraction_denominator.is_some() {
            d.length_format = length_format(cmd, d.length_format, request.length_format.as_deref(), request.fraction_denominator)?;
        }
        if let Some(show) = request.show_units {
            d.show_units = show;
        }
        if let Some(unit) = &request.alternate_unit {
            d.alternate_unit = unit.as_ref().map(|unit| unit.0.clone());
        }
        if let Some(dates) = request.dates {
            d.dates = dates;
        }
        Ok(())
    })?;
    inspect(s, &Value::Null)
}

/// The drawing's length format after `drawing.set` names a `format` and a `denominator`, either or
/// both. Naming only a denominator changes the fraction of a drawing that is already fractional.
pub(super) fn length_format(cmd: &str, now: LengthFormat, format: Option<&str>, denominator: Option<u8>) -> Result<LengthFormat> {
    let fractional = |denominator: u8| {
        let next = LengthFormat::FractionalInch { denominator };
        next.validate().map(|()| next).map_err(|why| crate::params::bad(cmd, why))
    };
    match (format, denominator) {
        (Some("decimal"), None) => Ok(LengthFormat::Decimal),
        (Some("decimal"), Some(_)) => Err(crate::params::bad(cmd, "fraction_denominator goes with length_format fractional_inch")),
        (Some("fractional_inch"), given) => {
            let kept = if let LengthFormat::FractionalInch { denominator } = now { denominator } else { DEFAULT_DENOMINATOR };
            fractional(given.unwrap_or(kept))
        }
        (None, Some(denominator)) if matches!(now, LengthFormat::FractionalInch { .. }) => fractional(denominator),
        (None, Some(_)) => Err(crate::params::bad(cmd, "fraction_denominator needs length_format fractional_inch")),
        (Some(_), _) => Err(crate::params::bad(cmd, "length_format is decimal or fractional_inch")),
        (None, None) => Ok(now),
    }
}

fn properties(s: &mut Session, _p: &Value) -> Result<Value> {
    Ok(super::metadata::reading(&s.drawing("drawing.properties")?.properties))
}

/// The open drawing with the properties `next`, kept when they changed: one undo step.
fn keep_properties(s: &mut Session, cmd: &str, next: solidcraft_doc::Metadata) -> Result<Value> {
    s.edit_drawing(cmd, |d| {
        d.properties = Arc::new(next);
        Ok(())
    })?;
    Ok(json!(s.drawing(cmd)?.properties))
}

fn properties_set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "drawing.properties.set";
    let (next, changed) = super::metadata::setting(cmd, &s.drawing(cmd)?.properties, p)?;
    if changed.iter().any(|k| k == solidcraft_doc::metadata::PART_NUMBER_EXPRESSION) {
        return Err(crate::params::bad(cmd, "a drawing's number is text: part_number_expression is a design's or a component's"));
    }
    let metadata = keep_properties(s, cmd, next)?;
    Ok(json!({"metadata": metadata, "changed": changed}))
}

fn properties_remove(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "drawing.properties.remove";
    let (next, removed) = super::metadata::removing(cmd, &s.drawing(cmd)?.properties, p)?;
    let metadata = keep_properties(s, cmd, next)?;
    Ok(json!({"metadata": metadata, "removed": removed}))
}

#[cfg(test)]
#[path = "drawing_tests.rs"]
mod tests;
