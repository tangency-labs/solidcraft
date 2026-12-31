//! `drawing.template.import` (#3875): a drawing template from another program's sheet format, saved
//! as SVG (W3C SVG 1.1; FreeCAD's TechDraw templates are SVG, and most programs export one). Its page
//! becomes the sheet, matched to a standard size within 2 mm. Its line work becomes one sheet sketch,
//! every point and curve fixed, and each text a sheet note, all marked as the sheet's format: read-only,
//! and replaced when another template is applied. A text the file marks as a field (`data-field`, or
//! FreeCAD's documented `freecad:editable`) becomes a note that fills in where it stands: one named as
//! a built-in title block's cell ([`cell_named`]) reads what that cell reads, and one named as a
//! drawing's text property ([`property_named`]) reads that, which starts as the text the file shows.
//! A drawing has no text properties of other names, so any other field stays as the text it shows,
//! and the reply lists it. The template is an ordinary one: drawing.create and drawing.template.apply take the file it writes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_doc::drawing::note::{Anchor, CAP_MM, MAX_NOTES, Note};
use solidcraft_doc::drawing::{self, Owner, SheetSketch, template};
use solidcraft_doc::metadata;
use solidcraft_geom::cell::{Content, Format, HAlign, MAX_TEXT_BYTES, Part, Source};
use solidcraft_geom::drawing_sheet::{Orientation, PaperSize, Sheet, SheetSize};
use solidcraft_geom::title_block::{self, CellKind};
use solidcraft_io::Geom2;
use solidcraft_kernel::api::Vec2;
use solidcraft_sketch::Sketch;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::drawing_template_import::{ImportParams, ImportResult, ImportedField, ImportedSheet, SkippedCount};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const IMPORT: &str = "drawing.template.import";
const IMPORT_CONTRACT: TypedContract<ImportParams> = TypedContract::new();
/// The most bytes of a path the command takes.
const MAX_PATH_BYTES: usize = 4096;
/// How close two ends must be to become one point, in millimetres.
const JOIN_MM: f64 = 1e-6;
/// Where an imported template's ids come from, so one file always gives the same template.
const TEMPLATE_SEED: u64 = 15643;
/// How close a page must be to a standard size to take it, in millimetres.
const MATCH_MM: f64 = 2.0;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(IMPORT, "Import Drawing Template", crate::checked!("drawing.template.import", import))
    .any_part()
    .icon("open")
    .noundo()
    .doc_only()
    .contract(&IMPORT_CONTRACT)
    .output(output_schema_for::<ImportResult>)
    .params(
        "file: an .svg file, another program's sheet format; path?: the .scdwg template to write (needed unless dry_run; a .json name gets the .scdwg file beside it, with the same name); dry_run?: true to answer without writing → {path?, renamed_from?, sheet: {size_mm, standard?, orientation}, curves, texts, fields: [{name, text, cell? | property?}], skipped?: [{kind, count}], dry_run}. The file's page becomes the template's one sheet (a standard size when within 2 mm, else its own), with no SolidCraft border or title block: its line work is one sheet sketch with everything fixed, and each text a sheet note, both the sheet's format: read-only, and replaced by drawing.template.apply. A text marked as a field (data-field, or freecad:editable) fills in where it stands: named as a built-in title block cell (title, scale, drawing_number, …) it reads what the cell does, named project, description or license that drawing property (drawing.properties.set changes it), and any other keeps its text, listed with neither cell nor property. Turned text is skipped. drawing.create and drawing.template.apply take the file written. Changes nothing in the design.",
    )];

fn import(_s: &mut Session, p: &Value) -> Result<Value> {
    let request: ImportParams = crate::schema::read(IMPORT, p)?;
    let svg = |path: &str| path.len() <= MAX_PATH_BYTES && Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"));
    if !svg(&request.file) {
        return Err(bad(IMPORT, "`file` is an .svg file: save the other program's sheet format as SVG (a DXF can be turned into one)"));
    }
    let json = |path: &str| Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("json"));
    let template_path = |path: &str| path.len() <= MAX_PATH_BYTES && (json(path) || solidcraft_io::is_drawing_path(path));
    let asked = match (&request.path, request.dry_run) {
        (Some(path), _) if !template_path(path) => return Err(bad(IMPORT, "`path` must be a .scdwg file")),
        (None, false) => return Err(bad(IMPORT, "`path` names the .scdwg template to write (or give dry_run)")),
        (path, _) => path.clone(),
    };
    // A template is one container file (#19918): a .json name, as templates had, gets the container
    // beside it with the same stem, as drawing.template.save does; the reply names both.
    let path = asked.as_deref().map(|asked| {
        if json(asked) { Path::new(asked).with_extension(solidcraft_io::DRAWING_EXT).to_string_lossy().into_owned() } else { asked.to_string() }
    });
    let bytes =
        solidcraft_io::vfs::read(&request.file, solidcraft_io::MAX_DRAWING_BYTES).map_err(|e| bad(IMPORT, format!("{}: {e}", request.file)))?;
    let text = solidcraft_io::decode_svg(&bytes).map_err(|e| bad(IMPORT, format!("{}: {e}", request.file)))?;
    let (low, high) = solidcraft_io::svg_sheet(&text).ok_or_else(|| {
        bad(IMPORT, format!("{}: the SVG gives its page no width and height or viewBox, so there is no sheet size to take", request.file))
    })?;
    let page = high - low;
    let (geometry, fields, unread) = solidcraft_io::read_svg_with_fields(&text).map_err(|e| bad(IMPORT, format!("{}: {e}", request.file)))?;
    let mut imported = convert(&geometry, &fields, low)?;
    // The reader keeps a text's first run only: the characters after it are listed, not lost unsaid.
    imported.skipped.extend(std::iter::repeat_n("text after its first run", unread));
    let (paper, standard) = paper(page);
    let size_mm = paper.size_mm().map_err(|e| bad(IMPORT, e.to_string()))?;
    let (curves, texts) = (imported.sketch.curves.len(), imported.notes.len());
    let (made, fields) = made(&request.file, paper, imported.sketch, imported.notes)?;
    if let (Some(path), false) = (&path, request.dry_run) {
        let written = solidcraft_io::write_drawing_container(&made).map_err(|e| bad(IMPORT, e.to_string()))?;
        if written.len() > solidcraft_io::MAX_DESIGN_BYTES {
            return Err(bad(IMPORT, format!("the template is over {} MiB, more than a template file may be", solidcraft_io::MAX_DESIGN_BYTES >> 20)));
        }
        solidcraft_io::vfs::check(path).map_err(|e| EngineError::Other(e.to_string()))?;
        solidcraft_io::write_atomic(Path::new(path), &written, false).map_err(|e| EngineError::Other(e.to_string()))?;
    }
    let reply = ImportResult {
        renamed_from: asked.filter(|asked| !request.dry_run && path.as_deref() != Some(asked.as_str())),
        path: path.filter(|_| !request.dry_run),
        sheet: ImportedSheet {
            size_mm: [size_mm.x, size_mm.y],
            standard,
            orientation: if paper.orientation == Orientation::Portrait { "portrait" } else { "landscape" }.into(),
        },
        curves,
        texts,
        fields,
        skipped: counts(imported.skipped),
        dry_run: request.dry_run,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// A text of the file: a note's place, height and words, and its field's name when it is one.
struct Words {
    at: Vec2,
    cap_mm: f64,
    text: String,
    field: Option<String>,
}

/// The template: the built-in part template's settings, its one sheet `paper` with no border or
/// title block of its own, `sketch` and `texts` its format, named after `file`; and its fields.
fn made(file: &str, paper: Sheet, sketch: Sketch, texts: Vec<Words>) -> Result<(drawing::Drawing, Vec<ImportedField>)> {
    let fail = |e: solidcraft_doc::DocError| bad(IMPORT, format!("{file}: {e}"));
    let mut made = template::built_in("iso-a3-part")
        .ok_or_else(|| bad(IMPORT, "no built-in template to start from"))?
        .map_err(|e| bad(IMPORT, e.to_string()))?;
    made.name = Path::new(file).file_stem().map(|stem| stem.to_string_lossy().chars().take(100).collect()).unwrap_or_default();
    let sheet = {
        let first = made.sheets.first_mut().map(Arc::make_mut).ok_or_else(|| bad(IMPORT, "the built-in template has no sheet"))?;
        first.sheet = paper;
        first.border = None;
        first.set_title_block(None);
        first.id
    };
    // A template's ids are its own: every drawing made from it gets new ones.
    let mut id_source = solidcraft_doc::ids::IdSource::seeded(TEMPLATE_SEED);
    let mut taken: BTreeSet<u64> = made.object_ids().collect();
    let mut fresh = || -> Result<u64> {
        let id = id_source.next(&taken).map_err(fail)?;
        taken.insert(id);
        Ok(id)
    };
    if !sketch.curves.is_empty() {
        made.sketches.push(Arc::new(SheetSketch {
            id: fresh()?,
            owner: Owner::Sheet(sheet),
            name: "Sheet format".into(),
            sketch,
            format: true,
            weights: Default::default(),
        }));
    }
    let (mut notes, mut fields) = (Vec::with_capacity(texts.len()), Vec::new());
    for Words { at, cap_mm, text, field } in texts {
        let content = match field {
            None => Content(vec![Part::Text(text)]),
            Some(name) => {
                let (content, cell, property) = match (cell_named(&name), property_named(&name)) {
                    (Some((cell, content)), _) => (content, Some(cell), None),
                    (None, Some(key)) => {
                        // Two texts of one name read one property: the first says what it starts as.
                        if made.properties.get(key).is_none() {
                            Arc::make_mut(&mut made.properties)
                                .set(metadata::Owner::Design, key, Value::String(text.clone()))
                                .map_err(|e| bad(IMPORT, format!("{file}: the field `{name}`: {e}")))?;
                        }
                        let field = Part::Field { source: Source::Drawing, key: format!("properties.{key}"), format: Format::default() };
                        (Content(vec![field]), None, Some(key.to_string()))
                    }
                    // A drawing has no text property of any other name (`metadata::KEYS`): its text stays.
                    (None, None) => (Content(vec![Part::Text(text.clone())]), None, None),
                };
                fields.push(ImportedField { name, text, cell, property });
                content
            }
        };
        notes.push(Arc::new(Note {
            id: fresh()?,
            anchor: Anchor::Sheet(sheet),
            at: [at.x, at.y],
            content,
            cap_mm: Some(cap_mm),
            wrap_mm: None,
            align: Some(HAlign::Left),
            rotation: 0.0,
            branches: Vec::new(),
            leaders: Vec::new(),
            hardware: None,
            format: true,
        }));
    }
    made.notes.add(notes);
    template::check(&made).map_err(fail)?;
    Ok((made, fields))
}

/// A field's name as a key: lower case, each run of anything but letters and digits one underscore.
fn field_key(name: &str) -> String {
    let words: Vec<String> = name.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_lowercase).collect();
    if words.is_empty() { "field".into() } else { words.join("_") }
}

/// The drawing property a field named `name` reads: one a drawing's properties may have as text.
fn property_named(name: &str) -> Option<&'static str> {
    let key = field_key(name);
    [metadata::PROJECT, metadata::DESCRIPTION, metadata::LICENSE].into_iter().find(|known| *known == key)
}

/// The built-in title blocks' cell a field named `name` stands for, by the cell's own name or a common
/// other one, and what that cell reads; none for another name, or a cell that reads no field.
fn cell_named(name: &str) -> Option<(String, Content)> {
    let key = field_key(name);
    let cell = match key.as_str() {
        "drawing_title" | "part_name" => "title",
        "drawing_number" | "drawing_no" | "dwg_no" | "dwg_number" | "part_number" => "identification_number",
        "author" | "designed_by" | "drawn_by" => "created_by",
        "checked_by" => "approved_by",
        "date" => "date_of_issue",
        "sheet_no" | "sheet_number" => "sheet",
        "weight" => "mass",
        "company" | "organization" => "legal_owner",
        "rev" => "revision",
        "file_name" | "filename" => "reference",
        other => other,
    };
    let cells = title_block::iso_7200_block().cells.into_iter().chain(title_block::default_block().cells);
    cells.into_iter().find(|c| c.name == cell).and_then(|c| match c.kind {
        CellKind::Text(text) if text.content.0.iter().any(|part| matches!(part, Part::Field { .. })) => Some((c.name, text.content)),
        CellKind::Text(_) | CellKind::ProjectionSymbol => None,
    })
}

/// The sheet a page `page` mm wide and high takes: the standard size within [`MATCH_MM`] of it,
/// lying as it does, else a size of its own; and that standard size's name.
fn paper(page: Vec2) -> (Sheet, Option<String>) {
    let orientation = if page.y > page.x { Orientation::Portrait } else { Orientation::Landscape };
    let (short, long) = (page.x.min(page.y), page.x.max(page.y));
    let matched = PaperSize::ALL.into_iter().find(|size| {
        let (a, b) = size.sides_mm();
        (a - short).abs() <= MATCH_MM && (b - long).abs() <= MATCH_MM
    });
    match matched {
        Some(size) => {
            let name = serde_json::to_value(size).ok().and_then(|v| v.as_str().map(str::to_string));
            (Sheet::standard(size, orientation), name)
        }
        None => (Sheet { size: SheetSize::Custom { sides_mm: [page.x, page.y] }, orientation }, None),
    }
}

/// What a file's geometry becomes.
struct Imported {
    sketch: Sketch,
    notes: Vec<Words>,
    skipped: Vec<&'static str>,
}

/// `geometry` (millimetres, y up) moved onto the sheet: the page's lower-left corner, `low` in the
/// geometry's coordinates, to the origin. `fields` names the texts marked as fields by their place in it.
fn convert(geometry: &[Geom2], fields: &[(usize, String)], low: Vec2) -> Result<Imported> {
    let names: BTreeMap<usize, &String> = fields.iter().map(|(at, name)| (*at, name)).collect();
    let (mut lines, mut notes, mut skipped) = (Vec::new(), Vec::new(), Vec::new());
    for (i, g) in geometry.iter().enumerate() {
        match g {
            Geom2::Point(_) => skipped.push("point"),
            Geom2::Text { text, at, height, angle } => {
                let text: String = text.chars().filter(|c| !c.is_control()).collect();
                let field = names.get(&i).map(|name| (*name).clone());
                // A blank field is kept when it fills in from the drawing: a title block cell's or a property's.
                let fills_in = field.as_deref().is_some_and(|name| cell_named(name).is_some() || property_named(name).is_some());
                if text.trim().is_empty() && !fills_in {
                    skipped.push("empty text");
                } else if text.len() > MAX_TEXT_BYTES {
                    // Longer than a note may hold: skipped whole, never cut short.
                    skipped.push("text over 4096 bytes");
                } else if !CAP_MM.contains(height) {
                    skipped.push("text too small or large to print");
                } else if angle.det_sin().abs() > 1e-6 || angle.det_cos() < 0.0 {
                    // A note has no angle: level is the only way it can stand.
                    skipped.push("turned text");
                } else if notes.len() >= MAX_NOTES {
                    skipped.push("text over the most notes a drawing may have");
                } else {
                    // A note's place is level with the middle of its capitals, the file's is on the baseline.
                    let at = *at - low + Vec2::new(0.0, height / 2.0);
                    notes.push(Words { at, cap_mm: *height, text, field });
                }
            }
            line => lines.push(line.clone()),
        }
    }
    let mut sketch = Sketch::new();
    let (curves, _) = super::sketch_import::add_geometry(&mut sketch, &lines, &|p| p - low, 1.0, JOIN_MM)?;
    skipped.extend(std::iter::repeat_n("curve", lines.len().saturating_sub(curves.len())));
    // Every point and curve stays where the file put it.
    sketch.points.iter_mut().for_each(|point| point.fixed = true);
    sketch.curves.iter_mut().for_each(|curve| curve.fixed = true);
    Ok(Imported { sketch, notes, skipped })
}

/// Each kind once, with how many times it came, in the order they first came.
fn counts(kinds: Vec<&'static str>) -> Vec<SkippedCount> {
    let mut out: Vec<SkippedCount> = Vec::new();
    for kind in kinds {
        match out.iter_mut().find(|c| c.kind == kind) {
            Some(c) => c.count += 1,
            None => out.push(SkippedCount { kind: kind.into(), count: 1 }),
        }
    }
    out
}

#[cfg(test)]
#[path = "drawing_template_import_tests.rs"]
mod tests;
