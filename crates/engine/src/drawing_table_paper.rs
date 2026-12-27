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
use std::collections::HashMap;

use solidcraft_doc::bom::{self, Static, Tree};
use solidcraft_doc::drawing::balloon::balloons_by_row;
use solidcraft_doc::drawing::table::{Corner, Kind, PartsList, Place, SheetTable};
use solidcraft_doc::drawing::{Drawing, Sheet};
use solidcraft_geom::Aabb2;
use solidcraft_geom::cell::{HAlign, Part};
use solidcraft_geom::paper::text::Font;
use solidcraft_geom::paper::{Group, Item, ObjectKind};
use solidcraft_geom::table::{BALLOONED, Heading, Row, Table, TableLayout};
use solidcraft_sketch::{Outcome, PaperFonts, PaperLines, TextStyle};
use solidcraft_values::Vec2;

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

/// `record` of `d` placed in drawing space `space`, its words measured in `lettering`, its built-in
/// headings in the drawing's language ([`crate::paper_words`]).
pub(crate) fn place(s: &Session, d: &Drawing, record: &SheetTable, space: Aabb2, lettering: &PaperFonts) -> std::result::Result<Placed, Unplaced> {
    let rows = rows_of(s, d, record).map_err(Unplaced::Failed)?;
    let table = &record.table;
    let words = Words::default();
    let measure = |text: &str, cap_mm: f64| words.width(lettering, text, cap_mm);
    let right_to_left = solidcraft_geom::cell::right_to_left(&d.language);
    let made = record.kind.default_table();
    let roomy = table.with_room_for_headings(&made, &measure, &|heading| crate::paper_words::resolve(&d.language, heading));
    let laid = |corner| roomy.layout_in(&rows, corner, &measure, &|heading| crate::paper_words::resolve(&d.language, heading), right_to_left);
    let sized = laid(Vec2::ZERO).map_err(|e| Unplaced::Failed(e.to_string()))?;
    let corner = corner_of(record.place, table.heading, sized.outline.size(), space);
    let layout = laid(corner).map_err(|e| Unplaced::Failed(e.to_string()))?;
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
        let mut unset: Vec<String> = Vec::new();
        for cell in std::iter::once(&self.layout.heading).chain(&self.layout.rows).flat_map(|row| &row.cells) {
            // The anchor is the line's left, middle or right as its column aligns; a word is measured
            // from its left, with the width the layout used, so it is shaped once for both.
            let along = match cell.align {
                HAlign::Left => 0.0,
                HAlign::Centre => 0.5,
                HAlign::Right => 1.0,
            };
            for line in &cell.lines {
                let set = self.words.read(lettering, &line.text, cap_mm, |measured| match measured {
                    Outcome::Set(lines) => match lines.set(line.at - Vec2::new(widest(lines) * along, 0.0), 0.0) {
                        Ok(set) => Outcome::Set(set),
                        Err(e) => Outcome::Refused(e.to_string()),
                    },
                    Outcome::Pending => Outcome::Pending,
                    Outcome::Refused(why) => Outcome::Refused(why.clone()),
                });
                match set {
                    Outcome::Set(Some((runs, fonts))) => {
                        out.group.items.extend(runs.into_iter().map(Item::Text));
                        out.fonts.extend(fonts);
                    }
                    // Never pending here ([`place`]): nothing to set.
                    Outcome::Set(None) | Outcome::Pending => {}
                    Outcome::Refused(why) => unset.push(format!("`{}`: {why}", line.text)),
                }
            }
        }
        if let Some(first) = unset.first() {
            let more = if unset.len() > 1 { format!(" (and {} more)", unset.len() - 1) } else { String::new() };
            out.why = Some(format!("the drawing's fonts can't set {first}{more}"));
        }
        out
    }
}

/// A table's words, each measured once in the drawing's lettering, left-aligned: a table repeats its
/// words, and a word costs a font lookup. One whose font is still being looked for makes the table
/// pending.
#[derive(Default)]
struct Words {
    measured: RefCell<HashMap<(String, u64), Outcome<PaperLines>>>,
    pending: std::cell::Cell<bool>,
}

impl Words {
    /// What `read` makes of `text` measured at `cap_mm` in `lettering`, measured on its first read.
    fn read<T>(&self, lettering: &PaperFonts, text: &str, cap_mm: f64, read: impl FnOnce(&Outcome<PaperLines>) -> T) -> T {
        let mut measured = self.measured.borrow_mut();
        let outcome = measured
            .entry((text.to_string(), cap_mm.to_bits()))
            .or_insert_with(|| Outcome::from(lettering.lines(text, cap_mm, None, &TextStyle::default())));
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
pub(crate) fn rows_of(s: &Session, d: &Drawing, record: &SheetTable) -> std::result::Result<Vec<Row>, String> {
    let list = match &record.kind {
        Kind::Revision => return Ok(d.revisions.table_rows(d.revisions.per_sheet.then_some(record.sheet), d.dates)),
        Kind::PartsList(list) => list,
    };
    // The design it lists, asked as every reader of a source asks: a linked design is refused, never read as this one.
    let s = s.drawn(d, list.of.source).map_err(|why| why.to_string())?;
    let state = s.model.state();
    parts_of(s, d, (record, list), &mut Tree::new(&s.doc, &state)).map(|(rows, _)| rows)
}

/// The rows of parts list `list`, `record` of `d`, as [`rows_of`] gives them, of `s`, the design it lists, read in
/// `tree`; and the list they are from, whose own rows ([`bom::Bom::rows_deep`]) are the first of them, in order.
pub(crate) fn parts_of(
    s: &Session,
    d: &Drawing,
    (record, list): (&SheetTable, &PartsList),
    tree: &mut Tree<'_>,
) -> std::result::Result<(Vec<Row>, bom::Bom), String> {
    let request = bom::Request { mass: shows_mass(&record.table), ..list.request() };
    // With its members, so each balloon finds its row.
    let mut listed = bom::list_with(tree, &request, true).map_err(|e| e.to_string())?;
    let reading = d.balloons_by_list();
    let counts: HashMap<String, usize> = balloons_by_row(reading.get(&record.id).map_or(&[], Vec::as_slice), &listed, tree).into_iter().collect();
    names_in(d.words_language(), &mut listed.rows);
    if !d.prints_as_saved {
        made_of_nothing(tree, d, &mut listed.rows);
    }
    materials_in(d, &mut listed.rows, &mut HashMap::new());
    let hardware = if list.hardware { tree.press_in_hardware(&listed) } else { Vec::new() };
    let mut rows = list.rows_with(&listed, s.doc.drawing_units(d), d.decimal_marker(), &hardware, &|kind| {
        crate::paper_words::hardware_name(d.words_language(), kind).to_string()
    });
    for row in &mut rows {
        let count = row.fields.get("item").and_then(|item| counts.get(item)).copied().unwrap_or(0);
        row.fields.insert(BALLOONED.to_string(), count.to_string());
    }
    Ok((rows, listed))
}

/// `rows` and the rows under them, each name as a drawing written in `language` prints it
/// ([`crate::paper_words::given_name`]): a design never named reads "Sans titre" in French, as its tab
/// does. Each name before a row joins them, so one of several is still read whole. As deep as the list
/// is, which `bom` weighs the same way.
fn names_in(language: &str, rows: &mut [bom::Row]) {
    for row in rows {
        for name in &mut row.names {
            // Only a default name changes.
            let printed = match crate::paper_words::given_name(language, name.as_str()) {
                std::borrow::Cow::Owned(printed) => printed,
                std::borrow::Cow::Borrowed(_) => continue,
            };
            *name = printed;
        }
        names_in(language, &mut row.children);
    }
}

/// `rows` and the rows under them without the masses no material was chosen for (#22084), and without
/// "Default" for a material, as [`crate::paper_words::materials`] says. A material typed for the part is what
/// someone wrote: it stays, whatever it says.
fn made_of_nothing(tree: &mut Tree<'_>, d: &Drawing, rows: &mut [bom::Row]) {
    for row in rows {
        let unmade = tree.unmade_in_row(row);
        if !row.statics.contains(&Static::Material) {
            row.materials = crate::paper_words::materials(d, std::mem::take(&mut row.materials), &unmade);
        }
        if !unmade.is_empty() {
            row.mass = bom::Mass::NotAsked;
        }
        made_of_nothing(tree, d, &mut row.children);
    }
}

/// `rows` and the rows under them, each material and finish as drawing `d` prints it
/// ([`crate::paper_words::material_name`], [`crate::paper_words::finish`]), as its title block does.
/// `finishes` holds the ones met so far, as many rows share a few.
fn materials_in(d: &Drawing, rows: &mut [bom::Row], finishes: &mut HashMap<String, String>) {
    for row in rows {
        for material in &mut row.materials {
            *material = crate::paper_words::material_name(d, material).into_owned();
        }
        if !finishes.contains_key(&row.finish) {
            finishes.insert(row.finish.clone(), crate::paper_words::finish(d, &row.finish).into_owned());
        }
        if let Some(printed) = finishes.get(&row.finish) {
            row.finish.clone_from(printed);
        }
        materials_in(d, &mut row.children, finishes);
    }
}

/// Whether a column shows a row's mass, which is what makes a list weigh its parts.
fn shows_mass(table: &Table) -> bool {
    table.columns.iter().flat_map(|column| &column.content.0).any(|part| matches!(part, Part::Field { key, .. } if key == "mass"))
}

#[cfg(test)]
#[path = "drawing_table_paper_tests.rs"]
mod tests;
