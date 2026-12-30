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

use cad_values::Vec2;
use solidcraft_doc::bom::{self, Tree};
use solidcraft_doc::drawing::balloon::balloons_by_row;
use solidcraft_doc::drawing::table::{AnchorPoint, BlockPoint, Corner, Kind, Place, SheetTable};
use solidcraft_doc::drawing::{Drawing, Sheet};
use solidcraft_doc::ids;
use solidcraft_geom::Aabb2;
use solidcraft_geom::cell::{HAlign, Part};
use solidcraft_geom::paper::text::Font;
use solidcraft_geom::paper::{Group, Item, ObjectKind};
use solidcraft_geom::table::{BALLOONED, Heading, Row, Table, TableLayout};
use solidcraft_sketch::{Outcome, PaperFonts, PaperLines, TextStyle};

use crate::Session;
use crate::drawing_view::Room;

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
    let room = room(sheet);
    let mut out = SheetTables::default();
    let mut placing = Placing::default();
    for record in d.tables.iter().filter(|t| t.sheet == sheet.id) {
        // One another table stands on was placed first, with it.
        let placed = placing.ahead.remove(&record.id).map_or_else(|| place_among(s, d, record, room, lettering, &mut placing), Ok);
        match placed.map(|placed| placed.paper(record.id, kind_of(record), record.table.cap_mm, lettering)) {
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

/// The room a sheet's tables are placed in: its [`drawing_space`], and its title block (none
/// without one, or with one that doesn't lay out).
pub(crate) fn room(sheet: &Sheet) -> Room {
    Room { space: drawing_space(sheet), block: sheet.title_block_outline().ok().flatten() }
}

/// `record` of `d` placed in `room`, its words measured in `lettering`.
pub(crate) fn place(s: &Session, d: &Drawing, record: &SheetTable, room: Room, lettering: &PaperFonts) -> std::result::Result<Placed, Unplaced> {
    place_among(s, d, record, room, lettering, &mut Placing::default())
}

/// The tables of a sheet placed so far: a table anchored to another's corner reads that table's
/// outline here, placing it first when it isn't.
#[derive(Default)]
struct Placing {
    /// Each table placed, by id.
    outlines: HashMap<u64, Aabb2>,
    /// The tables placed ahead of their turn because another stands on them, by id.
    ahead: HashMap<u64, Placed>,
}

/// [`place`], among the tables `placing` has placed so far; it adds `record`.
fn place_among(
    s: &Session,
    d: &Drawing,
    record: &SheetTable,
    room: Room,
    lettering: &PaperFonts,
    placing: &mut Placing,
) -> std::result::Result<Placed, Unplaced> {
    let rows = rows_of(s, d, record).map_err(Unplaced::Failed)?;
    let table = &record.table;
    let words = Words::default();
    let measure = |text: &str, cap_mm: f64| words.width(lettering, text, cap_mm);
    let sized = table.layout(&rows, Vec2::ZERO, &measure).map_err(|e| Unplaced::Failed(e.to_string()))?;
    let on = anchor_point(s, d, &record.place, room, lettering, placing)?;
    let corner = corner_of(&record.place, on, table.heading, sized.outline.size(), room);
    let layout = table.layout(&rows, corner, &measure).map_err(|e| Unplaced::Failed(e.to_string()))?;
    if words.pending.get() {
        return Err(Unplaced::Pending);
    }
    placing.outlines.insert(record.id, layout.outline);
    Ok(Placed { rows, layout, words })
}

/// Where the point a table placed at `place` stands on is on paper, when it is a point of its sheet
/// ([`Place::OnPoint`]): a corner of another table, placed ahead if `placing` hasn't placed it, or a
/// point of one of the sheet's sketches as the sketch solves. None for any other place.
fn anchor_point(
    s: &Session,
    d: &Drawing,
    place: &Place,
    room: Room,
    lettering: &PaperFonts,
    placing: &mut Placing,
) -> std::result::Result<Option<Vec2>, Unplaced> {
    let Place::OnPoint { on, .. } = place else { return Ok(None) };
    match on {
        AnchorPoint::Table { table, corner } => {
            let outline = match placing.outlines.get(table) {
                Some(outline) => *outline,
                None => {
                    let other = d
                        .tables
                        .by_id(*table)
                        .ok_or_else(|| Unplaced::Failed(format!("table {}, which it is anchored to, is gone", ids::encode(*table))))?;
                    // A drawing refuses tables anchored to each other round a loop, so this ends.
                    match place_among(s, d, other, room, lettering, placing) {
                        Ok(placed) => {
                            let outline = placed.layout.outline;
                            placing.ahead.insert(other.id, placed);
                            outline
                        }
                        Err(Unplaced::Failed(why)) => {
                            return Err(Unplaced::Failed(format!("table {}, which it is anchored to, can't be placed: {why}", ids::encode(*table))));
                        }
                        Err(Unplaced::Pending) => return Err(Unplaced::Pending),
                    }
                }
            };
            Ok(Some(corner_of_box(outline, *corner)))
        }
        AnchorPoint::SketchPoint { sketch, point } => {
            let solved = d.solve_sheet_sketch(&s.doc, *sketch).map_err(|e| Unplaced::Failed(e.to_string()))?;
            let at = solved
                .sketch
                .point_by_ref(point)
                .ok_or_else(|| Unplaced::Failed(format!("point `{point}` of sketch {}, which it is anchored to, is gone", ids::encode(*sketch))))?;
            Ok(Some(at.pos))
        }
    }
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

/// Set free where it stood each table of `now` anchored to a point of its sheet `now` no longer has
/// ([`Drawing::anchor_is_lost`]) but `was` had: placed as `was` placed it, so it doesn't jump, or on
/// its own corner of the drawing space when `was` can't place it. A place the edit itself names is
/// left for the drawing's rules to judge.
pub(crate) fn free_lost_anchors(s: &Session, was: &Drawing, now: &mut Drawing) {
    let held = |t: &SheetTable| was.tables.by_id(t.id).is_some_and(|before| before.place == t.place && !was.anchor_is_lost(before));
    let lost: Vec<u64> = now.tables.iter().filter(|t| now.anchor_is_lost(t) && held(t)).map(|t| t.id).collect();
    for id in lost {
        let stood = was.tables.by_id(id).and_then(|t| {
            let sheet = was.resolved_sheet(was.sheets.iter().find(|one| one.id == t.sheet)?).ok()?;
            place(s, was, t, room(&sheet), &PaperFonts::new(&was.font, &was.language, true)).ok()
        });
        let Some(table) = now.tables.index_of(id).and_then(|at| now.tables.get_mut(at)) else { continue };
        let table = std::sync::Arc::make_mut(table);
        table.place = match (stood, &table.place) {
            (Some(placed), _) => Place::At(corner_of_box(placed.layout.outline, Corner::TopLeft).into()),
            (None, Place::OnPoint { corner, .. }) => Place::Anchor { corner: *corner, offset_mm: [0.0, 0.0] },
            (None, other) => other.clone(),
        };
    }
}

/// What a command tells of the tables [`free_lost_anchors`] set free between `was` and `now`.
pub(crate) fn freed_tables(was: &Drawing, now: &Drawing) -> Vec<String> {
    was.tables
        .iter()
        .filter(|t| matches!(t.place, Place::OnPoint { .. }))
        .filter(|t| now.tables.by_id(t.id).is_some_and(|after| !matches!(after.place, Place::OnPoint { .. })))
        .map(|t| format!("{} stays where it was, because what it was anchored to is gone.", table_name(was, t)))
        .collect()
}

/// `t` as a person finds it on its sheet: "Parts list 2" by its place among `d`'s parts lists, or
/// "The revision table".
fn table_name(d: &Drawing, t: &SheetTable) -> String {
    match t.kind {
        Kind::PartsList(_) => {
            let lists = d.tables.iter().filter(|one| matches!(one.kind, Kind::PartsList(_)));
            format!("Parts list {}", lists.map(|one| one.id).position(|one| one == t.id).map_or(1, |at| at + 1))
        }
        Kind::Revision => "The revision table".to_string(),
    }
}

/// The point [`Table::layout`] takes for a table of `size` placed at `place`, `on` the point of its
/// sheet it stands on when it is anchored to one ([`anchor_point`]): the right end of its heading's
/// outer edge.
fn corner_of(place: &Place, on: Option<Vec2>, heading: Heading, size: Vec2, room: Room) -> Vec2 {
    let space = room.space;
    // Where each corner of the table is from its outline's top left.
    let from_top_left = |corner| match corner {
        Corner::TopLeft => Vec2::ZERO,
        Corner::TopRight => Vec2::new(size.x, 0.0),
        Corner::BottomLeft => Vec2::new(0.0, -size.y),
        Corner::BottomRight => Vec2::new(size.x, -size.y),
    };
    // The outline's top left, whichever way it is named: the table's corner on the space's same
    // corner, on a corner of the title block (on the space's, without one), or on a point of the
    // sheet (the space's same corner until that point is known).
    let top_left = match *place {
        Place::At([x, y]) => Vec2::new(x, y),
        Place::Anchor { corner, offset_mm: [dx, dy] } => corner_of_box(space, corner) - from_top_left(corner) + Vec2::new(dx, dy),
        Place::OnTitleBlock { point, corner, offset_mm: [dx, dy] } => {
            let at = match (room.block, point) {
                (Some(block), BlockPoint::TopRight) => block.max,
                (Some(block), BlockPoint::BottomLeft) => block.min,
                (None, _) => corner_of_box(space, corner),
            };
            at - from_top_left(corner) + Vec2::new(dx, dy)
        }
        Place::OnPoint { corner, offset_mm: [dx, dy], .. } => {
            on.unwrap_or_else(|| corner_of_box(space, corner)) - from_top_left(corner) + Vec2::new(dx, dy)
        }
    };
    let edge = if heading == Heading::Top { top_left.y } else { top_left.y - size.y };
    Vec2::new(top_left.x + size.x, edge)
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
    let hardware = if list.hardware { tree.press_in_hardware(&listed) } else { Vec::new() };
    let mut rows = list.rows_with(&listed, s.doc.drawing_units(d), &hardware);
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
