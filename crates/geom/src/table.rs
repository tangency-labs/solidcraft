//! Sheet tables: a parts list (and later the revision table) as data in sheet millimetres.
//!
//! A [`Table`] is a definition: its columns, the side its heading is on, its row height, its text
//! height, its two line widths, a filter and overrides. A [`Column`]'s cells are cell content
//! ([`crate::cell`]) read against the row each is on: row fields and text. The rows are input
//! ([`Row`]), in the order they are listed (a bill of materials' item order), with their values
//! worked out and formatted: nothing here works one out, so a filter hides rows and never changes
//! a count or a quantity. [`Table::validate`] checks a definition on its own, as when one is read,
//! and [`Table::layout`] places it with a text measurer: each shown row's rectangle and each cell's
//! lines of text by the cell text rule. Nothing here is saved yet; [`TableLayout::paper`] gives a
//! placed table's lines to the paper scene (its text follows once the scene has text, #4813).
//!
//! - The table grows away from its heading. With the heading at the top the rows run down below
//!   it; at the bottom (ISO 7573) the first row sits just above it and the rows run up.
//! - A column without a set width is as wide as its widest line. Every cell breaks between words
//!   to fit its column, and its row grows to hold its lines, [`LINE_PITCH`] cap heights apart; a
//!   word wider than its column is shown whole with [`Warning::Width`], never cut.
//! - A column that isn't printed is for an editor alone: its cells are worked out, and filters and
//!   overrides read them, but it has no place on paper. The [`BALLOONED`] field is one such.
//! - A row field the row doesn't have shows [`MISSING`]. An [`Override`] shows its text in one
//!   cell and keeps the value it replaces; an empty one is a blank cell.
//! - The outline is drawn `outline_line_mm` wide and the lines between cells `cell_line_mm`, each
//!   centred on its edge, and a cell's text is padded from the inner edge of its lines, as in a
//!   title block, by the table's own two paddings.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::Aabb2;
use crate::cell::{self, CellAlign, Content, HAlign, PADDING_MM, PaperText, Part, Source, Warning, check_text, is_snake_case};
use crate::paper::{Group, Item, MAX_COORDINATE_MM, MAX_LINE_MM, MAX_SIDE_MM, ObjectKind};
use cad_values::{Loop2, Seg2, Vec2};

/// The most rows a table may list, and the most overrides it may keep.
pub const MAX_ROWS: usize = 10_000;
/// The most columns a table may have.
pub const MAX_COLUMNS: usize = 64;
/// The most bytes of text a table and its rows may hold in all.
pub const MAX_TEXT_BYTES: usize = 1 << 20;
use crate::cell::MISSING;
/// The distance between baselines, in cap heights: ISO 3098-0's line spacing.
pub const LINE_PITCH: f64 = 10.0 / 7.0;
/// The longest row field key or field.
const MAX_KEY_BYTES: usize = 256;
/// The longest row key: room for a parts list's deepest row, which names 65 members.
const MAX_ROW_KEY_BYTES: usize = 2048;
const MAX_ROW_HEIGHT_MM: f64 = 1000.0;
const MAX_PADDING_MM: f64 = 100.0;
/// The row field that says how many balloons point at a parts list's row: for its editor alone, so
/// no printed column reads it.
pub const BALLOONED: &str = "ballooned";

/// A sheet table's definition.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    pub columns: Vec<Column>,
    #[serde(default)]
    pub heading: Heading,
    /// The least height of a row, the heading's too: a row with more lines grows.
    #[serde(default = "default_row_height")]
    pub row_height_mm: f64,
    /// Between a cell's text and the lines at its left and right. Saved only when it isn't
    /// [`PADDING_MM`].
    #[serde(default = "default_padding", skip_serializing_if = "is_default_padding")]
    pub padding_horizontal_mm: f64,
    /// Between a cell's text and the lines above and below it, saved as the horizontal one: a row its
    /// height leaves less for grows.
    #[serde(default = "default_padding", skip_serializing_if = "is_default_padding")]
    pub padding_vertical_mm: f64,
    /// The cap height of its text.
    pub cap_mm: f64,
    pub outline_line_mm: f64,
    pub cell_line_mm: f64,
    #[serde(default)]
    pub filter: Filter,
    #[serde(default)]
    pub overrides: Vec<Override>,
}

fn default_row_height() -> f64 {
    7.0
}

fn default_padding() -> f64 {
    PADDING_MM
}

fn is_default_padding(mm: &f64) -> bool {
    *mm == PADDING_MM
}

/// One column: its heading and what each of its cells shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Column {
    /// Snake case, and no other column of the table has it: overrides and filters name it.
    pub name: String,
    /// Typed, or a built-in message: `drawing.paper.heading.<the column's name>` in a new table.
    pub heading: PaperText,
    /// Read against each row: its fields (`{"field": {"source": "row", "key": "part_number"}}`) and
    /// text.
    pub content: Content,
    /// None: as wide as its widest line.
    #[serde(default)]
    pub width_mm: Option<f64>,
    /// Where its heading and its cells sit across their boxes: words at the start side in the
    /// built-in tables (#22084), numbers at a side of the paper; left when not given.
    #[serde(default)]
    pub align: CellAlign,
    /// On paper. Saved only when it isn't.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub printed: bool,
}

fn yes() -> bool {
    true
}

fn is_yes(b: &bool) -> bool {
    *b
}

/// The side of the table its heading is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Heading {
    #[default]
    Top,
    /// The first row just above it, the table growing up (ISO 7573).
    Bottom,
}

/// Which rows are shown: those of the kind `only` names, ballooned where `ballooned` says, whose cells
/// contain every text filter.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    #[serde(default)]
    pub only: Option<Only>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ballooned: Option<Ballooned>,
    #[serde(default)]
    pub text: Vec<TextFilter>,
}

/// Where a row's balloons are counted ([`BALLOONED`]): a list of one sheet of a set shows what that sheet numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ballooned {
    /// On the table's sheet.
    Sheet,
    /// Anywhere in the drawing.
    Drawing,
}

/// One kind of row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Only {
    Parts,
    Assemblies,
    /// Purchased parts and assemblies.
    Purchased,
}

/// The rows whose cell in `column` contains `contains`, ignoring case.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextFilter {
    pub column: String,
    pub contains: String,
}

/// The text one cell shows in place of its value: the row by its key, the column by its name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Override {
    pub row: String,
    pub column: String,
    pub text: String,
}

/// One row as a table reads it: its key (opaque here, unique among the rows), its kind and its
/// values by field key, formatted.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub key: String,
    pub kind: RowKind,
    pub purchased: bool,
    pub fields: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Part,
    Assembly,
}

/// A table placed on a sheet: what a writer draws.
#[derive(Clone, Debug, PartialEq)]
pub struct TableLayout {
    pub outline: Aabb2,
    pub outline_line_mm: f64,
    pub cell_line_mm: f64,
    pub heading: RowLayout,
    /// The rows shown, in their order.
    pub rows: Vec<RowLayout>,
}

/// One row placed: its key (none for the heading), its rectangle and its cells, one per column.
#[derive(Clone, Debug, PartialEq)]
pub struct RowLayout {
    pub key: Option<String>,
    pub rect: Aabb2,
    pub cells: Vec<CellLayout>,
}

/// One cell placed: its rectangle and its lines of text.
#[derive(Clone, Debug, PartialEq)]
pub struct CellLayout {
    pub rect: Aabb2,
    pub lines: Vec<Line>,
    pub align: HAlign,
    /// The value an override replaces.
    pub replaced: Option<String>,
    pub warning: Option<Warning>,
}

/// A line of text: its anchor on its baseline, at its box's left, middle or right by the cell's
/// alignment.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub at: Vec2,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("table: {0}")]
pub struct Invalid(pub &'static str);

type Result<T> = std::result::Result<T, Invalid>;

fn require(condition: bool, message: &'static str) -> Result<()> {
    if condition { Ok(()) } else { Err(Invalid(message)) }
}

fn cell_rule(e: cell::Invalid) -> Invalid {
    Invalid(e.0)
}

/// Counts bytes of text against [`MAX_TEXT_BYTES`].
struct Budget(usize);
impl Budget {
    fn add(&mut self, text: &str) -> Result<()> {
        self.count(text.len())
    }
    fn count(&mut self, bytes: usize) -> Result<()> {
        self.0 = self.0.saturating_add(bytes);
        require(self.0 <= MAX_TEXT_BYTES, "a table holds at most 1 MiB of text")
    }
}

/// One cell's text before it is placed.
struct Shown {
    text: String,
    replaced: Option<String>,
}

impl Table {
    /// Checks a definition on its own, counting its columns and overrides first: call it when one
    /// is read. [`Self::layout`] calls it too.
    pub fn validate(&self) -> Result<()> {
        self.check().map(drop)
    }

    /// [`Self::validate`], giving the bytes of text the definition holds.
    fn check(&self) -> Result<Budget> {
        require(!self.columns.is_empty() && self.columns.len() <= MAX_COLUMNS, "a table has 1 to 64 columns")?;
        require(self.columns.iter().any(|c| c.printed), "a table prints at least one column")?;
        require(self.overrides.len() <= MAX_ROWS, "a table keeps at most 10,000 overrides")?;
        require(self.filter.text.len() <= MAX_COLUMNS, "a table has at most 64 text filters")?;
        let height = self.row_height_mm;
        require(height > 0.0 && height <= MAX_ROW_HEIGHT_MM, "a row's height is above 0 and at most 1000 mm")?;
        require(self.cap_mm > 0.0 && self.cap_mm <= height, "the text's cap height is above 0 and at most a row's height")?;
        let paddings = [self.padding_horizontal_mm, self.padding_vertical_mm];
        require(paddings.into_iter().all(|mm| (0.0..=MAX_PADDING_MM).contains(&mm)), "a cell's padding is at least 0 and at most 100 mm")?;
        let lines = [self.outline_line_mm, self.cell_line_mm];
        require(lines.into_iter().all(|line| line > 0.0 && line <= MAX_LINE_MM), "a table's lines are above 0 and at most 10 mm wide")?;
        let mut budget = Budget(0);
        for (i, column) in self.columns.iter().enumerate() {
            require(is_snake_case(&column.name), "a column's name is snake case and at most 64 characters")?;
            require(self.columns.iter().take(i).all(|other| other.name != column.name), "no two columns have the same name")?;
            column.heading.check().map_err(cell_rule)?;
            column.content.validate().map_err(cell_rule)?;
            for part in &column.content.0 {
                match part {
                    Part::Text(text) => budget.add(text)?,
                    Part::Field { source, key, format } => {
                        require(*source == Source::Row, "a table's cells read their row")?;
                        require(!(column.printed && key == BALLOONED), "the ballooned column is for the editor only: it isn't printed")?;
                        require(format.unit.is_none() && format.decimals.is_none(), "a row field is shown as the row gives it")?;
                        budget.add(key)?;
                    }
                }
            }
            budget.count(column.heading.saved_bytes())?;
            if let Some(width) = column.width_mm {
                // Wider than its padding and the widest line on its sides, so its text has room.
                let room = width > 2.0 * self.padding_horizontal_mm + self.outline_line_mm.max(self.cell_line_mm);
                require(room && width <= MAX_SIDE_MM, "a column's width leaves room for its text and is at most 5000 mm")?;
            }
        }
        let column = |name: &str| self.columns.iter().any(|c| c.name == name);
        for filter in &self.filter.text {
            require(column(&filter.column), "a text filter names a column")?;
            cell::check_label(&filter.contains).map_err(cell_rule)?;
            budget.add(&filter.contains)?;
        }
        let mut cells = HashSet::new();
        for o in &self.overrides {
            require(o.row.len() <= MAX_ROW_KEY_BYTES, "a row's key is at most 2048 bytes")?;
            require(column(&o.column), "an override names a column")?;
            require(cells.insert((&o.row, &o.column)), "no two overrides are for one cell")?;
            check_text([o.text.as_str()]).map_err(cell_rule)?;
            budget.add(&o.row)?;
            budget.add(&o.text)?;
        }
        Ok(budget)
    }

    /// The table with the right end of its heading's outer edge at `corner` (its top right with the
    /// heading at the top, its bottom right with the heading at the bottom), showing the rows the
    /// filter lets through. `measure(text, cap_mm)` is the width of one line of text, and
    /// `words(heading)` what a heading prints: a built-in one in the drawing's language. A column
    /// at its start or end sits at the left, as in a left-to-right drawing: a drawing's own table is
    /// laid out by [`Table::layout_in`], which knows its direction.
    pub fn layout(
        &self,
        rows: &[Row],
        corner: Vec2,
        measure: &dyn Fn(&str, f64) -> f64,
        words: &dyn Fn(&PaperText) -> Cow<'_, str>,
    ) -> Result<TableLayout> {
        self.layout_in(rows, corner, measure, words, false)
    }

    /// [`Table::layout`] in a drawing whose words run right to left or not (#22084): a column at its
    /// start or end sits by `right_to_left` ([`CellAlign::on_paper`]).
    pub fn layout_in(
        &self,
        rows: &[Row],
        corner: Vec2,
        measure: &dyn Fn(&str, f64) -> f64,
        words: &dyn Fn(&PaperText) -> Cow<'_, str>,
        right_to_left: bool,
    ) -> Result<TableLayout> {
        let mut budget = self.check()?;
        require(rows.len() <= MAX_ROWS, "a table lists at most 10,000 rows")?;
        let on_paper = |p: Vec2| p.x.abs() <= MAX_COORDINATE_MM && p.y.abs() <= MAX_COORDINATE_MM;
        require(on_paper(corner), "a table lies within the paper's coordinates")?;
        let mut keys = HashSet::new();
        for row in rows {
            require(row.key.len() <= MAX_ROW_KEY_BYTES, "a row's key is at most 2048 bytes")?;
            require(keys.insert(row.key.as_str()), "no two rows have the same key")?;
            budget.add(&row.key)?;
            for (key, value) in &row.fields {
                require(key.len() <= MAX_KEY_BYTES, "a row field's key is at most 256 bytes")?;
                check_text([value.as_str()]).map_err(cell_rule)?;
            }
        }
        let shown = self.shown(rows, &mut budget)?;
        let columns: Vec<&Column> = self.columns.iter().filter(|c| c.printed).collect();
        // What each printed heading prints, worked out once for its width and its lines.
        let headings: Vec<Cow<'_, str>> = columns.iter().map(|c| words(&c.heading)).collect();
        let width = |text: &str| {
            let w = measure(text, self.cap_mm);
            require(w.is_finite() && w >= 0.0, "a measured text is finite and at least 0 mm wide").map(|()| w)
        };
        // Each column's left and right edge, from the left.
        let insets = self.insets(columns.len());
        let mut edges = Vec::with_capacity(columns.len());
        let mut x = 0.0;
        for (i, column) in columns.iter().enumerate() {
            let (left, right) = insets.get(i).copied().unwrap_or_default();
            let w = match column.width_mm {
                Some(w) => w,
                None => {
                    let heading = headings.get(i).map(|h| &**h);
                    let texts = heading.into_iter().chain(shown.iter().filter_map(|(_, cells)| cells.get(i).map(|c| c.text.as_str())));
                    let mut widest = 0.0f64;
                    for line in texts.flat_map(|t| t.split('\n')) {
                        widest = widest.max(width(line)?);
                    }
                    widest + 2.0 * self.padding_horizontal_mm + left + right
                }
            };
            edges.push((x, x + w));
            x += w;
        }
        let table_width = x;
        // Each row's lines, from the heading, wrapped to its column.
        let pitch = self.cap_mm * LINE_PITCH;
        let mut wrapped: Vec<Vec<(Vec<String>, bool)>> = Vec::with_capacity(shown.len() + 1);
        let heading: Vec<&str> = headings.iter().map(|h| &**h).collect();
        for texts in std::iter::once(heading).chain(shown.iter().map(|(_, cells)| cells.iter().map(|c| c.text.as_str()).collect())) {
            let mut cells = Vec::with_capacity(texts.len());
            for (i, text) in texts.into_iter().enumerate() {
                let ((x0, x1), (left, right)) = (edges.get(i).copied().unwrap_or_default(), insets.get(i).copied().unwrap_or_default());
                let fitted = columns.get(i).is_some_and(|c| c.width_mm.is_none());
                let room = x1 - x0 - left - right - 2.0 * self.padding_horizontal_mm;
                cells.push(if fitted { (lines_of(text), false) } else { wrap(text, room, &width)? });
            }
            wrapped.push(cells);
        }
        // Heights top to bottom: the heading first or last.
        let mut order: Vec<usize> = (0..wrapped.len()).collect();
        if self.heading == Heading::Bottom {
            order.reverse();
        }
        let last = order.len().saturating_sub(1);
        let half = |outline: bool| if outline { self.outline_line_mm } else { self.cell_line_mm } / 2.0;
        let mut heights = vec![0.0; wrapped.len()];
        for (place, &r) in order.iter().enumerate() {
            let lines = wrapped.get(r).map_or(1, |cells| cells.iter().map(|(l, _)| l.len()).max().unwrap_or(1).max(1));
            let needed = self.cap_mm + (lines - 1) as f64 * pitch + 2.0 * self.padding_vertical_mm + half(place == 0) + half(place == last);
            if let Some(h) = heights.get_mut(r) {
                *h = self.row_height_mm.max(needed);
            }
        }
        let total: f64 = heights.iter().sum();
        let top = if self.heading == Heading::Top { corner.y } else { corner.y + total };
        let outline = Aabb2 { min: Vec2::new(corner.x - table_width, top - total), max: Vec2::new(corner.x, top) };
        require(on_paper(outline.min) && on_paper(outline.max), "a table lies within the paper's coordinates")?;
        let mut placed: Vec<Option<RowLayout>> = vec![None; wrapped.len()];
        let mut y = top;
        for (place, &r) in order.iter().enumerate() {
            let h = heights.get(r).copied().unwrap_or_default();
            let rect = Aabb2 { min: Vec2::new(outline.min.x, y - h), max: Vec2::new(outline.max.x, y) };
            let (above, below) = (half(place == 0), half(place == last));
            let mut cells = Vec::with_capacity(columns.len());
            for (i, column) in columns.iter().enumerate() {
                let align = column.align.on_paper(right_to_left);
                let ((x0, x1), (left, right)) = (edges.get(i).copied().unwrap_or_default(), insets.get(i).copied().unwrap_or_default());
                let cell_rect = Aabb2 { min: Vec2::new(outline.min.x + x0, rect.min.y), max: Vec2::new(outline.min.x + x1, rect.max.y) };
                // Inside its lines, then inside its padding. A fitted column with nothing in it is only as wide as
                // those, and rounding may not turn either box inside out.
                let inside = cell_rect.inset(Vec2::new(left, below), Vec2::new(right, above));
                let (texts, too_wide) = wrapped.get_mut(r).and_then(|cells| cells.get_mut(i)).map(std::mem::take).unwrap_or_default();
                let padding = Vec2::new(self.padding_horizontal_mm, self.padding_vertical_mm);
                let value_box = inside.inset(padding, padding);
                let (at, height) =
                    cell::place_lines_over(value_box, texts.len(), self.cap_mm, pitch, align, false, self.padding_vertical_mm).map_err(cell_rule)?;
                let lines = texts.into_iter().enumerate().map(|(k, text)| Line { at: at - Vec2::new(0.0, k as f64 * pitch), text }).collect();
                let replaced = r.checked_sub(1).and_then(|s| shown.get(s)).and_then(|(_, cells)| cells.get(i)).and_then(|c| c.replaced.clone());
                cells.push(CellLayout { rect: cell_rect, lines, align, replaced, warning: if too_wide { Some(Warning::Width) } else { height } });
            }
            let key = r.checked_sub(1).and_then(|s| shown.get(s)).map(|(row, _)| row.key.clone());
            if let Some(slot) = placed.get_mut(r) {
                *slot = Some(RowLayout { key, rect, cells });
            }
            y -= h;
        }
        let mut placed = placed.into_iter().flatten();
        let heading = placed.next().ok_or(Invalid("a table has a heading"))?;
        Ok(TableLayout { outline, outline_line_mm: self.outline_line_mm, cell_line_mm: self.cell_line_mm, heading, rows: placed.collect() })
    }

    /// This table with room for its built-in headings, whose words the drawing's language decides (#22084): what a
    /// heading's longest word needs more than its column has, the widest column gives, down to half its width and no less
    /// than its own heading needs, so the table keeps its size as long as it can. Words that fit wrap in the width there
    /// is. Only a column that still has the width it has in `made`, the table as it was made, grows or gives: one set to
    /// another width, or with a typed heading, stays as it is.
    pub fn with_room_for_headings(
        &self,
        made: &Table,
        measure: &dyn Fn(&str, f64) -> f64,
        words: &dyn Fn(&PaperText) -> Cow<'_, str>,
    ) -> Cow<'_, Table> {
        let printed: Vec<usize> = self.columns.iter().enumerate().filter(|(_, c)| c.printed).map(|(i, _)| i).collect();
        let as_made = |column: &Column| made.columns.iter().any(|own| own.name == column.name && own.width_mm == column.width_mm);
        // Each printed column that may change: which it is, its width, and what its heading needs. A hair more than
        // that, so that rounding doesn't make a word too wide for the room it gets.
        let own: Vec<(usize, f64, f64)> = printed
            .iter()
            .zip(self.insets(printed.len()))
            .filter_map(|(&i, (left, right))| {
                let column = self.columns.get(i).filter(|column| as_made(column) && column.heading.typed_text().is_none())?;
                let heading = words(&column.heading);
                let widest = words_of(&heading).map(|word| measure(word, self.cap_mm)).filter(|w| w.is_finite()).fold(0.0, f64::max);
                Some((i, column.width_mm?, widest + 2.0 * self.padding_horizontal_mm + left + right + 1e-9))
            })
            .collect();
        let more: f64 = own.iter().map(|(_, width, need)| (need - width).max(0.0)).sum();
        if more <= 0.0 {
            return Cow::Borrowed(self);
        }
        let mut table = self.clone();
        let widest = own.iter().max_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, ..)| *i);
        for (i, width, need) in own {
            let gives = if widest == Some(i) { more.min((width - need.max(width / 2.0)).max(0.0)) } else { 0.0 };
            if let Some(column) = table.columns.get_mut(i) {
                column.width_mm = Some(width.max(need) - gives);
            }
        }
        Cow::Owned(table)
    }

    /// The ones of `rows` the table shows, in order: those its filter lets through.
    pub fn rows_shown<'r>(&self, rows: &'r [Row]) -> Result<Vec<&'r Row>> {
        Ok(self.shown(rows, &mut Budget(0))?.into_iter().map(|(row, _)| row).collect())
    }

    /// The rows the filter lets through, in order, each with its printed cells' text (the filters
    /// read every column), counted against the budget before it is built.
    fn shown<'r>(&self, rows: &'r [Row], budget: &mut Budget) -> Result<Vec<(&'r Row, Vec<Shown>)>> {
        let overrides: HashMap<(&str, &str), &str> = self.overrides.iter().map(|o| ((o.row.as_str(), o.column.as_str()), o.text.as_str())).collect();
        let filters: Vec<(Option<usize>, String)> =
            self.filter.text.iter().map(|f| (self.columns.iter().position(|c| c.name == f.column), f.contains.to_lowercase())).collect();
        let kind = |row: &Row| match self.filter.only {
            None => true,
            Some(Only::Parts) => row.kind == RowKind::Part,
            Some(Only::Assemblies) => row.kind == RowKind::Assembly,
            Some(Only::Purchased) => row.purchased,
        };
        let mut shown = Vec::new();
        // A row's ballooned count is worked out in the filter's scope, so over 0 is ballooned there.
        let ballooned = |row: &Row| row.fields.get(BALLOONED).and_then(|n| n.parse::<usize>().ok()).is_some_and(|n| n > 0);
        for row in rows.iter().filter(|row| kind(row) && (self.filter.ballooned.is_none() || ballooned(row))) {
            let mut cells = Vec::with_capacity(self.columns.len());
            for column in &self.columns {
                let parts = || {
                    column.content.0.iter().map(|part| match part {
                        Part::Text(text) => text.as_str(),
                        Part::Field { key, .. } => row.fields.get(key).map_or(MISSING, String::as_str),
                    })
                };
                budget.count(parts().map(str::len).sum())?;
                let value: String = parts().collect();
                cells.push(match overrides.get(&(row.key.as_str(), column.name.as_str())) {
                    Some(text) => Shown { text: text.to_string(), replaced: Some(value) },
                    None => Shown { text: value, replaced: None },
                });
            }
            let passes =
                |(i, needle): &(Option<usize>, String)| i.and_then(|i| cells.get(i)).is_some_and(|c| c.text.to_lowercase().contains(needle.as_str()));
            if filters.iter().all(passes) {
                let printed = cells.into_iter().zip(&self.columns).filter(|(_, c)| c.printed).map(|(cell, _)| cell).collect();
                shown.push((row, printed));
            }
        }
        Ok(shown)
    }

    /// Each column's left and right line inset: half the outline on the table's sides, half a cell
    /// line between columns.
    fn insets(&self, columns: usize) -> Vec<(f64, f64)> {
        let half = |outline: bool| if outline { self.outline_line_mm } else { self.cell_line_mm } / 2.0;
        (0..columns).map(|i| (half(i == 0), half(i + 1 == columns))).collect()
    }
}

impl TableLayout {
    /// The table's lines as one paper group, the `kind` of object `object` is: the outline as a
    /// closed stroke `outline_line_mm` wide, and a stroke `cell_line_mm` wide across the whole table
    /// at each row boundary inside it and down the whole table at each column boundary. Each line is
    /// drawn once, centred on its edge, on the layout's own corners. The cells' text isn't here yet.
    pub fn paper(&self, object: u64, kind: ObjectKind) -> Group {
        let Aabb2 { min, max } = self.outline;
        let stroke = |path, closed, width_mm| Item::Stroke { path, closed, width_mm, pattern: None, layer: None };
        let line = |a, b| stroke(vec![Seg2::Line { a, b }], false, self.cell_line_mm);
        let corners = [min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)];
        let mut items = vec![stroke(Loop2::polygon(&corners).segs, true, self.outline_line_mm)];
        // Rows from the top: each one's lower edge is a boundary but the lowest's, the outline's.
        let mut rows: Vec<&RowLayout> = std::iter::once(&self.heading).chain(&self.rows).collect();
        rows.sort_by(|a, b| b.rect.max.y.total_cmp(&a.rect.max.y));
        for row in rows.iter().take(rows.len().saturating_sub(1)) {
            items.push(line(Vec2::new(min.x, row.rect.min.y), Vec2::new(max.x, row.rect.min.y)));
        }
        // Each column's right edge but the last's, the same in every row.
        for cell in self.heading.cells.iter().take(self.heading.cells.len().saturating_sub(1)) {
            items.push(line(Vec2::new(cell.rect.max.x, min.y), Vec2::new(cell.rect.max.x, max.y)));
        }
        Group { object, kind, items }
    }
}

/// A text's lines as written: none for an empty text.
fn lines_of(text: &str) -> Vec<String> {
    if text.is_empty() { Vec::new() } else { text.split('\n').map(str::to_string).collect() }
}

/// The pieces of `text` that stay on one line: a line ends only between two of them.
fn words_of(text: &str) -> impl Iterator<Item = &str> {
    text.split_whitespace()
}

/// `text`'s lines in a box `room` wide, and whether a word is wider than the box (shown whole). A
/// line that fits is kept as written; one that doesn't is broken between words where the next
/// word would pass the box's right side, runs of spaces between them kept as one.
fn wrap(text: &str, room: f64, width: &dyn Fn(&str) -> Result<f64>) -> Result<(Vec<String>, bool)> {
    let (mut lines, mut too_wide) = (Vec::new(), false);
    for paragraph in lines_of(text) {
        if width(&paragraph)? <= room {
            lines.push(paragraph);
            continue;
        }
        let mut line = String::new();
        for word in words_of(&paragraph) {
            let tried = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if line.is_empty() || width(&tried)? <= room {
                line = tried;
            } else {
                lines.push(std::mem::replace(&mut line, word.to_string()));
            }
            // A word that starts a line is measured on its own once.
            if line == word {
                too_wide |= width(word)? > room;
            }
        }
        lines.push(line);
    }
    Ok((lines, too_wide))
}

#[cfg(test)]
#[path = "table_tests.rs"]
mod tests;
