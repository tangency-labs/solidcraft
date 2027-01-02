//! A sheet's tables placed and on paper (#3874): each parts list's or revision table's rows
//! read, its columns fitted to what the drawing's fonts really set, the whole where its record says,
//! and its words in its cells. A table's corner can only be named once its size is known, so it is
//! laid out at the origin first and placed second; one measure of each word serves both, and its
//! words go on paper as they were measured, never shaped again.
//!
//! - A word is measured through the drawing's lettering ([`PaperFonts`]), the one rule a sheet's
//!   text is set by. In the window, a word whose font is still being looked for makes its table
//!   pending: it is read again until the search answers, as the title block is.
//! - A word no font can set is left off and its table says why; the table still draws.
//! - A parts list reads the design open, as `drawing.inspect` does, weighed only when a column shows
//!   a mass. Each row's ballooned field ([`BALLOONED`]) holds how many balloons point at it
//!   ([`balloons_by_row`]), so the editor's column and `drawing.inspect` read one count.
//! - A table that can't be read or laid out says why, and the rest of the sheet still draws.
//!
//! **Cost:** a weighed list costs about 135 ms on a bolted bracket, unweighed 0.2 ms. The sheet scene
//! reads its tables only when what its text reads changes ([`crate::drawing_scene`]'s
//! `Assembled::reads`), never per frame.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};

use solidcore_record::Vec2;
use solidcraft_doc::bom::{self, Tree};
use solidcraft_doc::drawing::balloon::balloons_by_row;
use solidcraft_doc::drawing::table::{Corner, Kind, Place, SheetTable};
use solidcraft_doc::drawing::{Drawing, Sheet};
use solidcraft_geom::Aabb2;
use solidcraft_geom::cell::{HAlign, Part};
use solidcraft_geom::paper::text::Font;
use solidcraft_geom::paper::{Group, Item, ObjectKind};
use solidcraft_geom::table::{BALLOONED, Heading, Row, Table, TableLayout};
use solidcraft_sketch::{Outcome, PaperFonts, PaperLines, TextStyle};

use crate::Session;

/// A table laid out and placed, with the rows it read before its filter.
pub(crate) struct Placed {
    pub rows: Vec<Row>,
    pub layout: TableLayout,
    /// Its words as the layout measured them.
    words: Words,
}

/// A table on paper: its lines and words, the fonts its words use, and why a word is left off.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OnPaper {
    pub group: Group,
    /// One entry per face, carrying the glyphs from all the cells that used it.
    pub fonts: Vec<Font>,
    pub why: Option<String>,
}

/// Why a table isn't placed: its words wait for a font (the window only), or it can't be.
pub(crate) enum Unplaced {
    Pending,
    Failed(String),
}

/// A sheet's tables as its scene draws them, in id order: each one on paper, or why it isn't drawn.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SheetTables {
    pub tables: Vec<(u64, std::result::Result<OnPaper, String>)>,
    /// Whether a table waits for a font to fall back to: it is left off until the search answers.
    pub pending: bool,
}

/// Each table on `sheet` of `d`, read from `s`'s design and measured in `lettering`.
pub(crate) fn sheet_tables(s: &Session, d: &Drawing, sheet: &Sheet, lettering: &PaperFonts) -> SheetTables {
    let space = drawing_space(sheet);
    let mut out = SheetTables::default();
    for record in d.tables.iter().filter(|t| t.sheet == sheet.id) {
        match place(s, d, record, space, lettering).map(|placed| placed.paper(record.id, kind_of(record), record.table.cap_mm, lettering)) {
            Ok(on_paper) => out.tables.push((record.id, Ok(on_paper))),
            Err(Unplaced::Pending) => out.pending = true,
            Err(Unplaced::Failed(why)) => out.tables.push((record.id, Err(why))),
        }
    }
    out
}

/// The kind of sheet object `record` is.
pub(crate) fn kind_of(record: &SheetTable) -> ObjectKind {
    match record.kind {
        Kind::PartsList(_) => ObjectKind::PartsList,
        Kind::Revision => ObjectKind::RevisionTable,
    }
}

/// Where a sheet's tables are anchored: inside its drawing border, or its paper without one.
pub(crate) fn drawing_space(sheet: &Sheet) -> Aabb2 {
    let border = sheet.border.as_ref().and_then(|border| border.layout(&sheet.sheet).ok()).map(|layout| layout.drawing_border);
    border.unwrap_or_else(|| Aabb2 { min: Vec2::ZERO, max: sheet.sheet.size_mm().unwrap_or(Vec2::ZERO) })
}

/// `record` of `d` placed in drawing space `space`, its words measured in `lettering`.
pub(crate) fn place(s: &Session, d: &Drawing, record: &SheetTable, space: Aabb2, lettering: &PaperFonts) -> std::result::Result<Placed, Unplaced> {
    let rows = rows_of(s, d, record).map_err(Unplaced::Failed)?;
    let table = &record.table;
    let words = Words::default();
    let measure = |text: &str, cap_mm: f64| words.width(lettering, text, cap_mm);
    let sized = table.layout(&rows, Vec2::ZERO, &measure).map_err(|e| Unplaced::Failed(e.to_string()))?;
    let corner = corner_of(record.place, table.heading, sized.outline.size(), space);
    let layout = table.layout(&rows, corner, &measure).map_err(|e| Unplaced::Failed(e.to_string()))?;
    if words.pending.get() {
        return Err(Unplaced::Pending);
    }
    Ok(Placed { rows, layout, words })
}

impl Placed {
    /// The table on paper as the `kind` of object `object` is: its lines, then each cell's lines of
    /// text, each standing on the anchor its layout gives, set as `lettering` measured it for the
    /// layout. A word no font can set is left off and noted. None is pending: [`place`] measured every
    /// word (a line is a word or words it measured) and refuses a table while any is.
    pub(crate) fn paper(&self, object: u64, kind: ObjectKind, cap_mm: f64, lettering: &PaperFonts) -> OnPaper {
        let mut out = OnPaper { group: self.layout.paper(object, kind), fonts: Vec::new(), why: None };
        let mut first = None;
        let mut more = 0usize;
        let cells = std::iter::once(&self.layout.heading).chain(&self.layout.rows).flat_map(|row| &row.cells);
        // Complete the cache before borrowing the face records. This also supports a caller
        // setting the layout at another cap height. Do not reserve for blank or refused lines.
        let mut count = 0;
        for line in cells.clone().flat_map(|cell| &cell.lines) {
            self.words.read(lettering, &line.text, cap_mm, |word| {
                count += usize::from(matches!(word, Outcome::Set(_)));
            });
        }
        out.group.items.reserve_exact(count);
        let measured = self.words.measured.borrow();
        let at_size = measured.get(&cap_mm.to_bits());
        let mut faces = BTreeMap::new();
        for cell in cells {
            // The anchor is the line's left, middle or right as its column aligns; a word is measured
            // from its left, with the width the layout used, so it is shaped once for both.
            let along = match cell.align {
                HAlign::Left => 0.0,
                HAlign::Centre => 0.5,
                HAlign::Right => 1.0,
            };
            for line in &cell.lines {
                let mut refused = |why: &str| {
                    if first.is_none() {
                        first = Some(format!("`{}`: {why}", line.text));
                    } else {
                        more += 1;
                    }
                };
                let Some(measured) = at_size.and_then(|words| words.get(&line.text)) else { continue };
                match measured {
                    Outcome::Set(lines) => {
                        let origin = line.at - Vec2::new(widest(lines) * along, 0.0);
                        match lines.set_borrowing_fonts(origin, 0.0) {
                            Ok(Some((runs, fonts))) => {
                                out.group.items.extend(runs.into_iter().map(Item::Text));
                                for font in fonts {
                                    // Match Scene::add_fonts exactly: first face, last value per glyph.
                                    let (_, glyphs) = faces.entry(font.id).or_insert_with(|| (font, BTreeMap::new()));
                                    glyphs.extend(font.glyphs.iter());
                                }
                            }
                            Ok(None) => {}
                            Err(e) => refused(&e.to_string()),
                        }
                    }
                    Outcome::Pending => {}
                    Outcome::Refused(why) => refused(why),
                }
            }
        }
        out.fonts = faces
            .into_values()
            .map(|(first, glyphs)| Font { glyphs: glyphs.into_iter().map(|(&id, glyph)| (id, glyph.clone())).collect(), ..first.clone() })
            .collect();
        if let Some(first) = first {
            let more = if more > 0 { format!(" (and {more} more)") } else { String::new() };
            out.why = Some(format!("the drawing's fonts can't set {first}{more}"));
        }
        out
    }
}

type Measurements = HashMap<String, Outcome<PaperLines>>;

/// A table's words, each measured once in the drawing's lettering, left-aligned: a table repeats its
/// words, and a word costs a font lookup. One whose font is still being looked for makes the table
/// pending.
#[derive(Default)]
struct Words {
    measured: RefCell<HashMap<u64, Measurements>>,
    pending: std::cell::Cell<bool>,
}

impl Words {
    /// What `read` makes of `text` measured at `cap_mm` in `lettering`, measured on its first read.
    fn read<T>(&self, lettering: &PaperFonts, text: &str, cap_mm: f64, read: impl FnOnce(&Outcome<PaperLines>) -> T) -> T {
        let mut measured = self.measured.borrow_mut();
        let at_size = measured.entry(cap_mm.to_bits()).or_default();
        // A hit, including a line being placed, needs only the borrowed text.
        if let Some(outcome) = at_size.get(text) {
            return read(outcome);
        }
        let outcome = at_size.entry(text.to_owned()).or_insert_with(|| Outcome::from(lettering.lines(text, cap_mm, None, &TextStyle::default())));
        if matches!(outcome, Outcome::Pending) {
            self.pending.set(true);
        }
        read(outcome)
    }

    /// The width of `text`'s widest line at `cap_mm`: nothing for one that can't be set.
    fn width(&self, lettering: &PaperFonts, text: &str, cap_mm: f64) -> f64 {
        self.read(lettering, text, cap_mm, |outcome| if let Outcome::Set(lines) = outcome { widest(lines) } else { 0.0 })
    }
}

fn widest(lines: &PaperLines) -> f64 {
    lines.lines.iter().map(|(_, width)| *width).fold(0.0, f64::max)
}

/// The point [`Table::layout`] takes for a table of `size` placed at `place`: the right end of its
/// heading's outer edge.
fn corner_of(place: Place, heading: Heading, size: Vec2, space: Aabb2) -> Vec2 {
    // The outline's top left, whichever way it is named.
    let top_left = match place {
        Place::At([x, y]) => Vec2::new(x, y),
        Place::Anchor { corner, offset_mm: [dx, dy] } => {
            let (x, y) = match corner {
                Corner::TopLeft => (space.min.x, space.max.y),
                Corner::TopRight => (space.max.x - size.x, space.max.y),
                Corner::BottomLeft => (space.min.x, space.min.y + size.y),
                Corner::BottomRight => (space.max.x - size.x, space.min.y + size.y),
            };
            Vec2::new(x + dx, y + dy)
        }
    };
    let edge = if heading == Heading::Top { top_left.y } else { top_left.y - size.y };
    Vec2::new(top_left.x + size.x, edge)
}

/// `record`'s rows: a revision table's from the drawing's revisions; a parts list's from the design
/// it lists, each with how many balloons point at it, or why it can't be listed.
fn rows_of(s: &Session, d: &Drawing, record: &SheetTable) -> std::result::Result<Vec<Row>, String> {
    let list = match &record.kind {
        Kind::Revision => return Ok(d.revisions.table_rows(d.revisions.per_sheet.then_some(record.sheet))),
        Kind::PartsList(list) => list,
    };
    // The design it lists, asked as every reader of a source asks: a linked design is refused, never read as this one.
    let s = s.drawn(d, list.of.source).map_err(|why| why.to_string())?;
    let state = s.model.state();
    let mut tree = Tree::new(&s.doc, &state);
    let request = bom::Request { mass: shows_mass(&record.table), ..list.request() };
    // With its members, so each balloon finds its row.
    let listed = bom::list_with(&mut tree, &request, true).map_err(|e| e.to_string())?;
    let reading = d.balloons_by_list();
    let counts: HashMap<String, usize> = balloons_by_row(reading.get(&record.id).map_or(&[], Vec::as_slice), &listed, &tree).into_iter().collect();
    let mut rows = list.rows(&listed, s.doc.drawing_units(d));
    for row in &mut rows {
        let count = row.fields.get("item").and_then(|item| counts.get(item)).copied().unwrap_or(0);
        row.fields.insert(BALLOONED.to_string(), count.to_string());
    }
    Ok(rows)
}

/// Whether a column shows a row's mass, which is what makes a list weigh its parts.
fn shows_mass(table: &Table) -> bool {
    table.columns.iter().flat_map(|column| &column.content.0).any(|part| matches!(part, Part::Field { key, .. } if key == "mass"))
}

#[cfg(test)]
#[path = "drawing_table_paper_tests.rs"]
mod tests;
