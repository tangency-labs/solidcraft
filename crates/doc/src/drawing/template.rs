//! Drawing templates (#3875): what a new drawing starts from. A template is a drawing with no
//! model: its sheets with their borders, title blocks and the text typed over their cells, its
//! projection, units, language, properties and revision numbering, and nothing that draws or
//! documents a design ([`check`]). So it is saved and read as a drawing is, under the same caps
//! and damage rules, and a new drawing is a copy of it with ids of its own ([`instantiate`]).
//!
//! A drawing saved as a template ([`from_drawing`]) keeps its format and leaves its model behind; a
//! template file reads as a drawing does, then is held to the template rules ([`read`]).
//!
//! A template applied to a drawing ([`apply`]) gives each sheet its paper, drawing border and title
//! block, and moves nothing on it. A logo in a block travels with it, its file brought into the drawing.
//!
//! The built-ins ([`BUILT_INS`]) are made in code when asked for, never stored: ISO A4 to A0, each
//! for a part and for an assembly, one sheet with the ISO border and the built-in title block
//! ([`default_block`](title_block::default_block)), the kind's general tolerances over its cell
//! ([`PART_NOTE`], [`ASSEMBLY_NOTE`]) and its document type over its type cell ([`PART_TYPE`],
//! [`ASSEMBLY_TYPE`]), each a built-in message that prints in the drawing's language (#19884) until
//! someone types over it. GOST A4 to A0 come the same way, in Russian, with GOST 2.104's frame and
//! Form 1 ([`gost`]) and nothing typed over a cell, A4 upright as 2.104 puts its block. A part's
//! drawing starts from ISO A3 and an assembly's from ISO A2 ([`default_for`]). A drawing saved as a
//! template replaces or changes them: a copy of a
//! built-in with a company's changes, its own note among them, is a template like any other. A later
//! built-in never changes a drawing made from an earlier one: a drawing keeps copies, never names.
//! An older name (`iso-a3`, before the built-ins came in two kinds) reads as that size's part one.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use solidcraft_geom::cell::{PaperText, Part, Source};
use solidcraft_geom::date::DateFormat;
use solidcraft_geom::drawing_sheet::{self, DrawingBorderProfile, Orientation, PaperSize};
use solidcraft_geom::revision::RevisionRecord;
use solidcraft_geom::title_block::{self, CellKind, TitleBlock};

use super::image::ImageFile;
use super::note::{Anchor, Note};
use super::sketch::{Owner, SheetSketch};
use super::table::Kind;
use super::{Drawing, FillPaint, OnSheet, PatternSnapshot, SheetComponent, SketchFill, gost};
use crate::format::DRAWING;
use crate::ids::{self, IdSource};
use crate::{DocError, Document, Result};

/// The built-in templates, by name: each ISO and each GOST size for a part and for an assembly.
pub const BUILT_INS: &[&str] = &[
    "iso-a4-part",
    "iso-a4-assembly",
    "iso-a3-part",
    "iso-a3-assembly",
    "iso-a2-part",
    "iso-a2-assembly",
    "iso-a1-part",
    "iso-a1-assembly",
    "iso-a0-part",
    "iso-a0-assembly",
    "gost-a4-part",
    "gost-a4-assembly",
    "gost-a3-part",
    "gost-a3-assembly",
    "gost-a2-part",
    "gost-a2-assembly",
    "gost-a1-part",
    "gost-a1-assembly",
    "gost-a0-part",
    "gost-a0-assembly",
];
/// Where every built-in's ids come from, so one built-in is always the same bytes.
const BUILT_IN_SEED: u64 = 3875;
/// The ISO sizes the built-ins come in, as their names and titles write them.
const SIZES: [(PaperSize, &str); 5] =
    [(PaperSize::A4, "A4"), (PaperSize::A3, "A3"), (PaperSize::A2, "A2"), (PaperSize::A1, "A1"), (PaperSize::A0, "A0")];

/// The built-in message of the general tolerances a part's built-ins carry ("Unless stated: linear
/// ±0.2 mm, …" in English).
pub const PART_NOTE: &str = "drawing.paper.template.part_note";
/// The built-in message of the general tolerances an assembly's built-ins carry.
pub const ASSEMBLY_NOTE: &str = "drawing.paper.template.assembly_note";
/// The title block cell the notes are given over.
const TOLERANCES_CELL: &str = "general_tolerances";
/// The built-in messages a part's built-ins and an assembly's call their document by ("Part drawing",
/// "Assembly" in English), over the block's type cell.
pub const PART_TYPE: &str = "drawing.paper.template.part_type";
pub const ASSEMBLY_TYPE: &str = "drawing.paper.template.assembly_type";
const TYPE_CELL: &str = "document_type";

/// The built-in a new drawing starts from when nothing else is chosen: ISO A3 for a part, ISO A2 for
/// an assembly.
pub fn default_for(assembly: bool) -> &'static str {
    if assembly { "iso-a2-assembly" } else { "iso-a3-part" }
}

/// Whether `doc`'s drawings are an assembly's: it places two or more components, or one beside a
/// body of its own. A STEP file of one part opens as one component (#19753).
pub fn is_assembly(doc: &Document) -> bool {
    match doc.occurrences.len() {
        0 => false,
        1 => doc.features.iter().any(|f| f.component == 0 && !matches!(f.kind, crate::FeatureKind::Sketch { .. }) && !f.kind.is_construction()),
        _ => true,
    }
}

/// The template rules: a drawing's ([`Drawing::validate`]), and nothing of a model. A template
/// with anything of one is refused, naming all it has.
pub fn check(template: &Drawing) -> Result<()> {
    template.validate()?;
    let has = [
        (!template.sources.is_empty(), "a source"),
        (!template.views.is_empty(), "views"),
        (!template.dimensions.is_empty(), "dimensions"),
        (!template.balloons.is_empty(), "balloons"),
        (!template.centre_marks.is_empty(), "centre marks"),
        (!template.centre_lines.is_empty(), "centre lines"),
        (!template.centre_circles.is_empty(), "centre circles"),
        (!template.feature_frames.is_empty(), "feature control frames"),
        (!template.datum_features.is_empty(), "datum features"),
        (!template.weld_annotations.is_empty(), "weld annotations"),
        (template.revisions.ids().next().is_some(), "revision rows"),
        (template.sheets.iter().any(|sheet| sheet.documents.is_some()), "a sheet that documents a component"),
        (!template.sheet_images.is_empty(), "images placed on its sheets"),
    ];
    let has: Vec<&str> = has.into_iter().filter(|(has, _)| *has).map(|(_, what)| what).collect();
    if has.is_empty() {
        return Ok(());
    }
    Err(DocError::Invalid(format!("a template draws no design, and this one has {}", has.join(", "))))
}

/// A new drawing named `name` from `template`: a copy with an id none of `taken` has
/// (its design's drawings') and each sheet an id of its own, all from `id_source`.
/// A template with retained newer data keeps the format markers needed to read that data.
pub fn instantiate(template: &Drawing, name: &str, taken: &BTreeSet<u64>, id_source: &mut IdSource) -> Result<Drawing> {
    check(template)?;
    let mut in_use: BTreeSet<_> = template.object_ids().collect();
    in_use.extend(taken);
    // Allocate in record order, starting with the drawing and its sheets as for a built-in.
    let ids: BTreeMap<_, _> = template.object_ids().map(|old| Ok((old, id_source.next(&in_use)?))).collect::<Result<_>>()?;
    let fresh = |id: u64| ids.get(&id).copied().ok_or_else(|| DocError::Invalid(format!("the template has no object {}", ids::encode(id))));
    let mut drawing = Drawing { id: fresh(template.id)?, name: name.into(), ..template.clone() };
    if drawing.newer_file.is_none() {
        drawing.format = DRAWING.format_string(DRAWING.current());
        drawing.format_pending = DRAWING.pending_names();
    }
    // A new drawing has no dates yet, so it takes the format new drawings have rather than what a
    // template from before there was a choice has for its own. The computer's order someone chose stays.
    if drawing.prints_as_saved && drawing.dates == DateFormat::Computer {
        drawing.dates = DateFormat::default();
    }
    drawing.prints_as_saved = false;
    for sheet in &mut drawing.sheets {
        let sheet = Arc::make_mut(sheet);
        sheet.id = fresh(sheet.id)?;
        // A new drawing has nothing placed against the border an older template was saved with.
        sheet.saved_zones = false;
        if let Some(block) = &mut sheet.title_block {
            for cell in &mut block.cells {
                if let CellKind::Text(text) = &mut cell.kind {
                    text.image = text.image.map(fresh).transpose()?;
                }
            }
        }
    }
    for image in drawing.images.iter_mut() {
        let image = Arc::make_mut(image);
        image.id = fresh(image.id)?;
    }
    for table in drawing.tables.iter_mut() {
        let table = Arc::make_mut(table);
        table.id = fresh(table.id)?;
        table.sheet = fresh(table.sheet)?;
    }
    for note in drawing.notes.iter_mut() {
        let note = Arc::make_mut(note);
        note.id = fresh(note.id)?;
        if let Anchor::Sheet(sheet) = &mut note.anchor {
            *sheet = fresh(*sheet)?;
        }
    }
    for sketch in &mut drawing.sketches {
        let sketch = Arc::make_mut(sketch);
        sketch.id = fresh(sketch.id)?;
        if let Owner::Sheet(sheet) = &mut sketch.owner {
            *sheet = fresh(*sheet)?;
        }
    }
    for fill in &mut drawing.fills {
        let fill = Arc::make_mut(fill);
        fill.id = fresh(fill.id)?;
        fill.sketch = fresh(fill.sketch)?;
        if let FillPaint::Hatch { pattern, .. } = &mut fill.paint {
            *pattern = fresh(*pattern)?;
        }
    }
    for pattern in &mut drawing.patterns {
        let pattern = Arc::make_mut(pattern);
        pattern.id = fresh(pattern.id)?;
    }
    for symbol in drawing.symbols.iter_mut() {
        let symbol = Arc::make_mut(symbol);
        symbol.id = fresh(symbol.id)?;
    }
    // A template keeps only the symbols placed on its sheets ([`from_drawing`]).
    for placed in drawing.placed_symbols.iter_mut() {
        let placed = Arc::make_mut(placed);
        placed.id = fresh(placed.id)?;
        placed.symbol = fresh(placed.symbol)?;
        if let Anchor::Sheet(sheet) = &mut placed.anchor {
            *sheet = fresh(*sheet)?;
        }
    }
    drawing.images.put_in_order();
    drawing.tables.put_in_order();
    drawing.notes.put_in_order();
    drawing.symbols.put_in_order();
    drawing.placed_symbols.put_in_order();
    drawing.validate()?;
    Ok(drawing)
}

/// `drawing` as a template: its format, and nothing it draws or documents (its sources, its views with
/// everything in them as a view's delete takes it ([`Drawing::with_contents`]), placed images,
/// revision rows, and the component each sheet documents), nor its number, which drawings made from it
/// get their own of. Its other properties, its revision numbering, its logos, the symbols placed on its
/// sheets and the text typed over its cells of plain text stay;
/// text typed over a cell that shows a field (a parameter, a value or a reference) goes with the
/// design that field reads.
pub fn from_drawing(drawing: &Drawing) -> Result<Drawing> {
    let mut template = drawing.clone();
    template.sources.clear();
    // The views go with everything in them (dimensions, notes, symbols, GD&T, sketches and their
    // fills...): the one list a view's delete uses, so a new kind of annotation goes too.
    let mut views: Vec<u64> = template.views.iter().map(|view| view.id).collect();
    views.sort_unstable();
    let in_views = template.with_contents(views);
    template.remove_objects(&in_views);
    for table in template.tables.iter_mut() {
        let table = Arc::make_mut(table);
        // Overrides name rows from this specific bill of materials or revision record.
        table.table.overrides.clear();
        if let Kind::PartsList(list) = &mut table.kind {
            list.of = SheetComponent::UNBOUND;
        }
    }
    template.sheet_images.clear();
    template.drop_unused_images();
    Arc::make_mut(&mut template.properties).remove(crate::metadata::PART_NUMBER);
    let mut revisions = RevisionRecord::default();
    (revisions.numbering, revisions.per_sheet) = (template.revisions.numbering, template.revisions.per_sheet);
    template.revisions = Arc::new(revisions);
    for sheet in &mut template.sheets {
        let sheet = Arc::make_mut(sheet);
        sheet.documents = None;
        let shows_a_field = |name: &String| {
            let cell = sheet.title_block.as_ref().and_then(|block| block.cells.iter().find(|cell| cell.name == *name));
            cell.is_some_and(
                |cell| matches!(&cell.kind, CellKind::Text(text) if text.content.0.iter().any(|part| matches!(part, Part::Field { .. }))),
            )
        };
        sheet.title_block_overrides.retain(|name, _| !shows_a_field(name));
    }
    check(&template)?;
    Ok(template)
}

/// A template file's text, read as a drawing is ([`Drawing::from_json`]: its size cap, the format
/// check and the damage rules), then held to the template rules.
pub fn read(text: &str) -> Result<Drawing> {
    let template = Drawing::from_json(text)?;
    check(&template)?;
    Ok(template)
}

/// What applying a template changed on one sheet ([`apply`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Restyled {
    pub sheet: u64,
    pub paper: bool,
    pub border: bool,
    pub title_block: bool,
    /// Its format's sketches and notes were replaced.
    pub format: bool,
    /// The cells whose typed text is dropped: the new block has no text cell of that name.
    pub lost: Vec<String>,
}

/// `drawing` in `template`'s sheet formats: each sheet takes the paper, drawing border and title
/// block of the template's sheet in its place (its last for the sheets past its own), and keeps the
/// text typed over a cell while the new block has a text cell of that name. The sketches and notes of
/// its format give way to the template's, with the fills of those sketches; people's own stay. A
/// property the template's format notes read comes along when the drawing has none of that name.
/// Nothing on a sheet moves. Answers the drawing, and what changed on each sheet that did.
pub fn apply(drawing: &Drawing, template: &Drawing, id_source: &mut IdSource) -> Result<(Drawing, Vec<Restyled>)> {
    check(template)?;
    let mut d = drawing.clone();
    let logos = logos_in(&mut d, template, id_source)?;
    let mut changed = Vec::new();
    for at in 0..d.sheets.len() {
        let Some(from) = template.sheets.get(at).or(template.sheets.last()) else { continue };
        let block = from.title_block.as_ref().map(|block| with_logos(block, &logos));
        let Some(sheet) = d.sheets.get(at) else { continue };
        let sheet_id = sheet.id;
        let paper = sheet.sheet != from.sheet;
        let (border, title_block) = (sheet.border != from.border, sheet.title_block != block);
        // A sheet's typed text is always its own block's ([`Drawing::validate`]), so the same block loses none.
        // A property the template's format notes read comes along whether or not the format changes.
        restore_properties(&mut d, template, from.id);
        let format = !same_format(&d, sheet_id, template, from.id)?;
        if !(paper || border || title_block || format) {
            continue;
        }
        if format {
            replace_format(&mut d, sheet_id, template, from.id, id_source)?;
        }
        let Some(sheet) = d.sheets.get_mut(at) else { continue };
        let sheet = Arc::make_mut(sheet);
        sheet.sheet = from.sheet;
        sheet.border = from.border;
        let lost = sheet.set_title_block(block);
        changed.push(Restyled { sheet: sheet.id, paper, border, title_block, format, lost });
    }
    // A logo goes with the block that showed it.
    d.drop_unused_images();
    d.validate()?;
    Ok((d, changed))
}

/// The sketches and notes of sheet `sheet`'s format in `d`.
fn format_of(d: &Drawing, sheet: u64) -> (Vec<&SheetSketch>, Vec<&Note>) {
    let sketches = d.sketches.iter().map(AsRef::as_ref).filter(|s| s.format && s.owner == Owner::Sheet(sheet));
    let notes = d.notes.iter().map(AsRef::as_ref).filter(|n| n.format && n.anchor == Anchor::Sheet(sheet));
    (sketches.collect(), notes.collect())
}

/// Whether sheet `on` of `d` has the format of sheet `from` of `template`, whatever its records'
/// ids and order: the same sketches, each with the same fills (a hatch by its pattern's content,
/// not its id), and the same notes.
fn same_format(d: &Drawing, on: u64, template: &Drawing, from: u64) -> Result<bool> {
    let ((sketches, notes), (new_sketches, new_notes)) = (format_of(d, on), format_of(template, from));
    if sketches.len() != new_sketches.len() || notes.len() != new_notes.len() {
        return Ok(false);
    }
    let json = |value: serde_json::Value| value.to_string();
    // A sketch by its name, its geometry and its fills' boundaries and paint.
    let sketch_key = |drawing: &Drawing, s: &SheetSketch| -> Result<String> {
        let mut fills = drawing
            .fills
            .iter()
            .filter(|fill| fill.sketch == s.id)
            .map(|fill| {
                let paint = match &fill.paint {
                    FillPaint::Hatch { pattern, pen_width_mm } => {
                        let pattern = drawing.patterns.iter().find(|p| p.id == *pattern).map(|p| &p.pattern);
                        serde_json::json!({"hatch": serde_json::to_value(pattern).ok(), "pen_width_mm": pen_width_mm})
                    }
                    paint => serde_json::to_value(paint).unwrap_or_default(),
                };
                json(serde_json::json!({"boundary": serde_json::to_value(&fill.boundary).ok(), "paint": paint}))
            })
            .collect::<Vec<_>>();
        fills.sort_unstable();
        let sketch = serde_json::to_value(&s.sketch).map_err(|e| DocError::Invalid(e.to_string()))?;
        Ok(json(serde_json::json!({"name": s.name, "sketch": sketch, "fills": fills})))
    };
    let sorted_sketches = |drawing: &Drawing, sketches: &[&SheetSketch]| -> Result<Vec<String>> {
        let mut all = sketches.iter().map(|s| sketch_key(drawing, s)).collect::<Result<Vec<_>>>()?;
        all.sort_unstable();
        Ok(all)
    };
    if sorted_sketches(d, &sketches)? != sorted_sketches(template, &new_sketches)? {
        return Ok(false);
    }
    // Notes are listed by id, so the same ones may come in another order: compared sorted.
    let sorted = |notes: &[&Note]| -> Result<Vec<String>> {
        let text = |n: &&Note| serde_json::to_string(&Note { id: 0, anchor: Anchor::Sheet(0), ..(*n).clone() });
        let mut all = notes.iter().map(text).collect::<std::result::Result<Vec<_>, _>>().map_err(|e| DocError::Invalid(e.to_string()))?;
        all.sort_unstable();
        Ok(all)
    };
    Ok(sorted(&notes)? == sorted(&new_notes)?)
}

/// Gives `d` each property the notes of sheet `from`'s format in `template` read and `d` lacks,
/// as the template has it. One the drawing can't take is left out: its note shows none.
fn restore_properties(d: &mut Drawing, template: &Drawing, from: u64) {
    let (_, notes) = format_of(template, from);
    for note in notes {
        for part in &note.content.0 {
            if let Part::Field { source: Source::Drawing, key, .. } = part
                && let Some(name) = key.strip_prefix("properties.")
                && let Some(value) = template.properties.get(name)
                && d.properties.get(name).is_none()
            {
                let _ = Arc::make_mut(&mut d.properties).set(crate::metadata::Owner::Design, name, value.clone());
            }
        }
    }
}

/// Gives sheet `on` of `d` the format of sheet `from` of `template`, with ids of its own, in place of
/// the one it has.
fn replace_format(d: &mut Drawing, on: u64, template: &Drawing, from: u64, id_source: &mut IdSource) -> Result<()> {
    let (old_sketches, old_notes) = format_of(d, on);
    let mut gone =
        OnSheet { sketches: old_sketches.iter().map(|s| s.id).collect(), notes: old_notes.iter().map(|n| n.id).collect(), ..OnSheet::default() };
    gone.sketches.sort_unstable();
    gone.notes.sort_unstable();
    gone.fills = d.fills.iter().filter(|fill| gone.sketches.binary_search(&fill.sketch).is_ok()).map(|fill| fill.id).collect();
    gone.fills.sort_unstable();
    // Ids are taken from before the old ones go, so none of those is given again.
    let mut taken: BTreeSet<u64> = d.object_ids().collect();
    // Taken out one list at a time, not with `remove_objects`: that drops the images nothing shows,
    // and a logo the template brought shows only once its sheet's new block is set (`apply`).
    d.sketches.retain(|s| gone.sketches.binary_search(&s.id).is_err());
    d.notes.retain(|n| gone.notes.binary_search(&n.id).is_err());
    d.fills.retain(|fill| gone.fills.binary_search(&fill.id).is_err());
    let mut fresh = || -> Result<u64> {
        let id = id_source.next(&taken)?;
        taken.insert(id);
        Ok(id)
    };
    let (sketches, notes) = format_of(template, from);
    // Each hatch pattern comes once, however many fills use it, and not at all when the drawing has
    // one just like it: patterns are the drawing's, so applying again adds none.
    let mut patterns: BTreeMap<u64, u64> = BTreeMap::new();
    for sketch in sketches {
        let id = fresh()?;
        d.sketches.push(Arc::new(SheetSketch { id, owner: Owner::Sheet(on), ..sketch.clone() }));
        // The fills on it come along, on the copy, each with an id of its own.
        for fill in template.fills.iter().filter(|fill| fill.sketch == sketch.id) {
            let mut paint = fill.paint.clone();
            if let FillPaint::Hatch { pattern, .. } = &mut paint {
                let copied = match patterns.get(pattern) {
                    Some(copied) => *copied,
                    None => {
                        let snapshot = template
                            .patterns
                            .iter()
                            .find(|p| p.id == *pattern)
                            .ok_or_else(|| DocError::Invalid(format!("the template has no pattern {}", ids::encode(*pattern))))?;
                        let copied = match d.patterns.iter().find(|p| p.pattern == snapshot.pattern) {
                            Some(same) => same.id,
                            None => {
                                let id = fresh()?;
                                d.patterns.push(Arc::new(PatternSnapshot { id, ..(**snapshot).clone() }));
                                id
                            }
                        };
                        patterns.insert(*pattern, copied);
                        copied
                    }
                };
                *pattern = copied;
            }
            d.fills.push(Arc::new(SketchFill { id: fresh()?, sketch: id, paint, ..(**fill).clone() }));
        }
    }
    let mut added = Vec::with_capacity(notes.len());
    for note in notes {
        added.push(Arc::new(Note { id: fresh()?, anchor: Anchor::Sheet(on), ..note.clone() }));
    }
    d.notes.add(added);
    Ok(())
}

/// Each logo file `template` shows, brought into `d` once however many of its sheets show it: the
/// template's id for it, to `d`'s. One only a sheet past `d`'s last shows goes with what's unused.
fn logos_in(d: &mut Drawing, template: &Drawing, id_source: &mut IdSource) -> Result<BTreeMap<u64, u64>> {
    let mut brought = BTreeMap::new();
    for logo in template.logos() {
        if let Entry::Vacant(entry) = brought.entry(logo) {
            let file = template.images.by_id(logo).ok_or_else(|| DocError::Invalid(format!("the template has no image {}", ids::encode(logo))))?;
            let id = d.allocate_id(id_source)?;
            entry.insert(d.keep_file(ImageFile { id, ..file.clone() }));
        }
    }
    Ok(brought)
}

/// `block` with each logo cell naming its file's id in the drawing (`logos`, from [`logos_in`]).
fn with_logos(block: &TitleBlock, logos: &BTreeMap<u64, u64>) -> TitleBlock {
    let mut block = block.clone();
    for cell in &mut block.cells {
        if let CellKind::Text(text) = &mut cell.kind {
            text.image = text.image.and_then(|logo| logos.get(&logo).copied());
        }
    }
    block
}

/// The standard a built-in follows, as its name and title begin.
#[derive(Clone, Copy, PartialEq)]
enum Standard {
    Iso,
    Gost,
}

/// The built-in `name`'s standard, paper size, title ("ISO A3") and whether it is an assembly's;
/// none for another name. An older ISO name without its kind is the part's.
fn parse(name: &str) -> Option<(Standard, PaperSize, String, bool)> {
    let (standard, rest) = match name.strip_prefix("iso-") {
        Some(rest) => (Standard::Iso, rest),
        None => (Standard::Gost, name.strip_prefix("gost-")?),
    };
    let (size, assembly) = match rest.split_once('-') {
        None if standard == Standard::Iso => (rest, false),
        Some((size, "part")) => (size, false),
        Some((size, "assembly")) => (size, true),
        _ => return None,
    };
    let (paper, label) = SIZES.into_iter().find(|(_, label)| label.to_ascii_lowercase() == size)?;
    let prefix = if standard == Standard::Iso { "ISO" } else { "GOST" };
    Some((standard, paper, format!("{prefix} {label}"), assembly))
}

/// The title of the built-in template `name` ("ISO A3"), without making it; none for another name.
pub fn title(name: &str) -> Option<String> {
    parse(name).map(|(_, _, title, _)| title)
}

/// Whether the built-in template `name` is an assembly's; none for another name.
pub fn assembly(name: &str) -> Option<bool> {
    parse(name).map(|(_, _, _, assembly)| assembly)
}

/// The built-in template `name` ([`BUILT_INS`]), made now; none for another name.
pub fn built_in(name: &str) -> Option<Result<Drawing>> {
    let (standard, size, title, assembly) = parse(name)?;
    Some(match standard {
        Standard::Iso => {
            let (note, kind) = if assembly { (ASSEMBLY_NOTE, ASSEMBLY_TYPE) } else { (PART_NOTE, PART_TYPE) };
            // Every size lies flat, A4 too: a sheet stands upright only when Portrait is chosen (#21676).
            let paper = drawing_sheet::Sheet::standard(size, Orientation::Landscape);
            let typed = [(TOLERANCES_CELL, PaperText::built_in(note)), (TYPE_CELL, PaperText::built_in(kind))];
            made(&title, "en", paper, DrawingBorderProfile::iso(), title_block::default_block(), &typed)
        }
        Standard::Gost => {
            // GOST 2.104 5.3: on A4 the block runs along the short side, so A4 stands upright.
            let orientation = if size == PaperSize::A4 { Orientation::Portrait } else { Orientation::Landscape };
            made(&title, "ru", drawing_sheet::Sheet::standard(size, orientation), gost::border(), gost::form_1(assembly), &[]).and_then(
                |mut drawing| {
                    drawing.font = gost::FONT_FAMILY.into();
                    drawing.validate()?;
                    Ok(drawing)
                },
            )
        }
    })
}

/// One sheet of `paper`, in `language`, with `border` and `block`, each (cell, text) of `typed` typed
/// over its cell.
fn made(
    title: &str,
    language: &str,
    paper: drawing_sheet::Sheet,
    border: DrawingBorderProfile,
    block: TitleBlock,
    typed: &[(&str, PaperText)],
) -> Result<Drawing> {
    let mut id_source = IdSource::seeded(BUILT_IN_SEED);
    let mut d = Drawing::new(title, language, "Sheet 1", paper, Some(border), &BTreeSet::new(), &mut id_source)?;
    if let Some(first) = d.sheets.first_mut() {
        let first = Arc::make_mut(first);
        first.title_block = Some(block);
        for (cell, text) in typed {
            first.title_block_overrides.insert((*cell).into(), text.clone());
        }
    }
    check(&d)?;
    Ok(d)
}

/// The names [`named_block`] knows, in the order the title block menus list them.
pub const BLOCK_NAMES: [&str; 7] = ["built-in", "iso-7200", "compact", "gost-form-1", "gost-form-1-assembly", "gost-form-2", "gost-form-2a"];

/// The title block a sheet takes by name (`drawing.sheet.add` and `drawing.sheet.set`): `built-in`,
/// `iso-7200` (every ISO 7200 cell), `compact` (its 49 mm form), `gost-form-1` (GOST 2.104's Form 1,
/// a part's), `gost-form-1-assembly` (an assembly's, without the material), `gost-form-2` (Form 2,
/// for a text document's first sheet) or `gost-form-2a`; none for another name.
pub fn named_block(name: &str) -> Option<TitleBlock> {
    match name {
        "built-in" => Some(title_block::default_block()),
        "iso-7200" => Some(title_block::iso_7200_block()),
        "compact" => Some(title_block::compact_block()),
        "gost-form-1" => Some(gost::form_1(false)),
        "gost-form-1-assembly" => Some(gost::form_1(true)),
        "gost-form-2" => Some(gost::form_2()),
        "gost-form-2a" => Some(gost::form_2a()),
        _ => None,
    }
}

#[cfg(test)]
#[path = "template_tests.rs"]
mod tests;
