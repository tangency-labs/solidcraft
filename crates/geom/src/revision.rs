//! A drawing's revisions: the revision record, its numbering, its issued history and its tags, as
//! data. The revision table shows the record through the sheet table ([`crate::table`]), and a
//! title block's revision fields ([`crate::cell::Source::Revision`]) read its newest row through the
//! same [`RevisionRow::field`].
//!
//! - One record covers the whole drawing, or each sheet on its own (`per_sheet`), numbered apart.
//! - A row holds what people type: revision, description, designer, checker and date. Adding a row
//!   fills in only the next revision; nothing here fills in a date, a checker or an approval.
//! - Revisions are numbered, never lettered: from 1, or 0. The next revision follows the highest
//!   number in its scope among the rows and the issued history, so an issued revision is never given
//!   out again. A revision typed by hand is kept as typed.
//! - Hiding and deleting rows changes what the table shows. [`RevisionRecord::issue`] appends a
//!   copy of a row to the issued history, once for each row and under the row's id, which nothing
//!   here removes or changes. Release, approval and frozen snapshots build on it later.
//! - Row and tag ids come from the caller (the design's random ids), never from a counter here, so
//!   two people adding rows to one drawing never take the same id. An id in use is refused.
//! - A [`Tag`] (a triangle with the revision in it) sits on a sheet, is bound to a row by its id and
//!   shows its revision, or its own text. Deleting a row reports the tags bound to it, which then
//!   show the revision they had, marked lost.
//! - A [`Cloud`] (a closed outline of arcs round what a revision changed) sits on a sheet or in a
//!   view, which it moves with, and is bound to a row as a tag is, and marked lost as a tag is.
//!   Each side is cut into [`chords`] about its arc size long, each chord one arc bulging outward.
//!   The record holds it as data: the rules that measure its sides and the arcs it draws are the
//!   drawing's, through the kernel.
//!
//! This is the drawing's revision only: the model's revision is its component's part property and
//! the time of an export is the writer's, and neither is kept or stood in for here.

use std::collections::{BTreeSet, HashSet};

use serde::{Deserialize, Serialize};

use crate::cell::{self, Content, HAlign, Part, Source, check_label, check_text};
use crate::drawing_view::is_paper_coordinate;
use crate::fill::segments_meet;
use crate::table::{self, Column, Heading, RowKind, Table};

/// The most rows a record may have.
pub const MAX_ROWS: usize = 1000;
/// The most entries the issued history may hold, the most tags and the most clouds.
pub const MAX_ISSUED: usize = 10_000;
const TAG_SIZES_MM: std::ops::RangeInclusive<f64> = 1.0..=50.0;
const DEFAULT_TAG_MM: f64 = 8.3;
/// The most corners a cloud's outline may have, and the most arcs it may draw.
pub const MAX_CLOUD_POINTS: usize = 200;
pub const MAX_CLOUD_ARCS: usize = 10_000;
const CLOUD_ARCS_MM: std::ops::RangeInclusive<f64> = 1.0..=50.0;
pub const DEFAULT_CLOUD_ARC_MM: f64 = 10.0;
/// The shortest side a cloud's outline may have, and the least area it may close.
pub const CLOUD_SIDE_MM: f64 = 0.1;
const CLOUD_AREA_MM2: f64 = 1.0;

/// A drawing's revision record.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevisionRecord {
    #[serde(default)]
    pub numbering: Numbering,
    /// Each sheet has its own rows, numbered apart; otherwise one record for the whole drawing.
    #[serde(default)]
    pub per_sheet: bool,
    rows: Vec<RevisionRow>,
    /// Append-only: [`Self::issue`] adds to it, nothing takes from it.
    #[serde(default)]
    issued: Vec<RevisionRow>,
    #[serde(default)]
    tags: Vec<Tag>,
    /// Written only when there are some, so a drawing with none reads in a release without clouds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    clouds: Vec<Cloud>,
}

/// How new revisions are numbered: 1, 2, 3… from `start`, 0 or 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Numbering {
    pub start: u8,
}

impl Default for Numbering {
    fn default() -> Self {
        Numbering { start: 1 }
    }
}

/// One revision, as people typed it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevisionRow {
    #[serde(with = "crate::ids")]
    pub id: u64,
    /// Its sheet in a record kept per sheet (opaque here), else none.
    #[serde(default, with = "crate::ids::option")]
    pub sheet: Option<u64>,
    pub revision: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub designer: String,
    #[serde(default)]
    pub checker: String,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub hidden: bool,
    /// The model version an issued copy was issued against, for the release step to pin: none
    /// until version control gives versions (#2869).
    #[serde(default)]
    pub model_version: Option<ModelVersion>,
}

/// The design a revision was issued from, in the version history's words, both opaque here. A
/// change rather than a commit: the row is saved in the file it describes, so it can't name that
/// file's own commit, and a change's id survives an amend.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelVersion {
    pub path: String,
    pub change: String,
}

/// One of a row's texts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Revision,
    Description,
    Designer,
    Checker,
    Date,
}

impl Field {
    pub const ALL: [Field; 5] = [Field::Revision, Field::Description, Field::Designer, Field::Checker, Field::Date];

    /// Its key in a revision table's rows and a title block's revision fields.
    pub fn key(self) -> &'static str {
        match self {
            Field::Revision => "revision",
            Field::Description => "description",
            Field::Designer => "designer",
            Field::Checker => "checker",
            Field::Date => "date",
        }
    }

    fn heading(self) -> &'static str {
        match self {
            Field::Revision => "Revision",
            Field::Description => "Description",
            Field::Designer => "Designer",
            Field::Checker => "Checker",
            Field::Date => "Date",
        }
    }
}

/// A triangular revision tag on a sheet, bound to a row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tag {
    #[serde(with = "crate::ids")]
    pub id: u64,
    #[serde(with = "crate::ids")]
    pub row: u64,
    /// The sheet it sits on.
    #[serde(with = "crate::ids")]
    pub sheet: u64,
    /// Its centre on the sheet, in millimetres from the sheet's lower-left corner.
    pub at: [f64; 2],
    /// The length of the triangle's side.
    pub size_mm: f64,
    /// Shown in place of the row's revision: an override.
    #[serde(default)]
    pub text: Option<String>,
    /// The revision it showed when its row was deleted.
    #[serde(default)]
    pub lost: Option<String>,
}

impl Tag {
    /// A tag's own rules: where it sits, its size and its text.
    fn check(&self) -> Result<()> {
        require(self.sheet != 0, "a tag is on a sheet")?;
        require(self.at.iter().all(|c| is_paper_coordinate(*c)), "a tag is on paper")?;
        require(TAG_SIZES_MM.contains(&self.size_mm), "a tag's side is 1 to 50 mm")?;
        if let Some(text) = &self.text {
            check_label(text).map_err(cell_rule)?;
        }
        Ok(())
    }
}

/// A revision cloud: a closed outline of arcs round what a revision changed, bound to a row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cloud {
    #[serde(with = "crate::ids")]
    pub id: u64,
    #[serde(with = "crate::ids")]
    pub row: u64,
    pub on: CloudOn,
    /// Its outline's corners, in millimetres from what it is on: a sheet's lower-left corner, or a
    /// view's centre.
    pub points: Vec<[f64; 2]>,
    /// How long each arc's chord is, about: each side is cut into equal chords nearest this.
    pub arc_mm: f64,
    /// The revision it showed when its row was deleted.
    #[serde(default)]
    pub lost: Option<String>,
}

/// What a cloud is on: a sheet, or a view it moves with. Both are opaque here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudOn {
    Sheet(#[serde(with = "crate::ids")] u64),
    View(#[serde(with = "crate::ids")] u64),
}

impl Cloud {
    /// A cloud's own rules: what it is on, its outline and its arc size.
    fn check(&self) -> Result<()> {
        require(!matches!(self.on, CloudOn::Sheet(0) | CloudOn::View(0)), "a cloud is on a sheet or a view")?;
        require((3..=MAX_CLOUD_POINTS).contains(&self.points.len()), "a cloud's outline has 3 to 200 corners")?;
        require(self.points.iter().flatten().all(|c| is_paper_coordinate(*c)), "a cloud is on paper")?;
        require(CLOUD_ARCS_MM.contains(&self.arc_mm), "a cloud's arcs are 1 to 50 mm")?;
        let sides: Vec<([f64; 2], [f64; 2])> = self.points.iter().copied().zip(self.points.iter().copied().cycle().skip(1)).collect();
        require(signed_area(&self.points).abs() / 2.0 >= CLOUD_AREA_MM2, "a cloud closes at least 1 mm²")?;
        // A simple outline, so its outside is one side of every side: no two sides meet but neighbours.
        let last = sides.len() - 1;
        for (k, (a, b)) in sides.iter().enumerate() {
            for (l, (c, d)) in sides.iter().enumerate().skip(k + 2) {
                let neighbours = k == 0 && l == last;
                require(neighbours || !segments_meet(*a, *b, *c, *d), "a cloud's outline never crosses itself")?;
            }
        }
        Ok(())
    }

    /// Whether its outline runs anticlockwise, so its inside is on the left of each side.
    pub fn anticlockwise(&self) -> bool {
        signed_area(&self.points) >= 0.0
    }
}

/// Twice the area `points` close, positive when they run anticlockwise.
fn signed_area(points: &[[f64; 2]]) -> f64 {
    let next = points.iter().cycle().skip(1);
    points.iter().zip(next).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum()
}

/// How many equal chords a side `length` long is cut into: the count nearest arcs `arc_mm` long, at
/// least one.
pub fn chords(length: f64, arc_mm: f64) -> usize {
    // Rounded and at least one; `as` saturates, and the caller's cap bounds the count.
    ((length / arc_mm).round() as usize).max(1)
}

/// The tags and clouds a row's delete leaves lost, each by id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lost {
    pub tags: Vec<u64>,
    pub clouds: Vec<u64>,
}

/// What a tag or a cloud shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TagText {
    Revision(String),
    Override(String),
    /// Its row is gone: the revision it had.
    Lost(String),
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("revision record: {0}")]
pub struct Invalid(pub &'static str);

type Result<T> = std::result::Result<T, Invalid>;

fn require(condition: bool, message: &'static str) -> Result<()> {
    if condition { Ok(()) } else { Err(Invalid(message)) }
}

fn cell_rule(e: cell::Invalid) -> Invalid {
    Invalid(e.0)
}

impl RevisionRow {
    /// The text `key` names ([`Field::key`]): what a revision table's cells and a title block's
    /// revision fields show.
    pub fn field(&self, key: &str) -> Option<&str> {
        Some(match Field::ALL.into_iter().find(|f| f.key() == key)? {
            Field::Revision => &self.revision,
            Field::Description => &self.description,
            Field::Designer => &self.designer,
            Field::Checker => &self.checker,
            Field::Date => &self.date,
        })
    }

    fn field_mut(&mut self, field: Field) -> &mut String {
        match field {
            Field::Revision => &mut self.revision,
            Field::Description => &mut self.description,
            Field::Designer => &mut self.designer,
            Field::Checker => &mut self.checker,
            Field::Date => &mut self.date,
        }
    }

    fn check(&self) -> Result<()> {
        check_label(&self.revision).map_err(cell_rule)?;
        if let Some(version) = &self.model_version {
            check_label(&version.path).map_err(cell_rule)?;
            check_label(&version.change).map_err(cell_rule)?;
        }
        check_text([&self.description, &self.designer, &self.checker, &self.date].map(String::as_str)).map_err(cell_rule)
    }
}

impl RevisionRecord {
    pub fn rows(&self) -> &[RevisionRow] {
        &self.rows
    }

    pub fn issued(&self) -> &[RevisionRow] {
        &self.issued
    }

    pub fn tags(&self) -> &[Tag] {
        &self.tags
    }

    /// Checks a record on its own, counting first: call it when one is read.
    pub fn validate(&self) -> Result<()> {
        require(self.rows.len() <= MAX_ROWS, "a record has at most 1000 rows")?;
        require(self.issued.len() <= MAX_ISSUED, "a record's issued history holds at most 10,000 entries")?;
        require(self.tags.len() <= MAX_ISSUED, "a record has at most 10,000 tags")?;
        require(matches!(self.numbering.start, 0 | 1), "numbers start at 0 or 1")?;
        let mut ids = HashSet::new();
        for row in &self.rows {
            require(ids.insert(row.id), "each row and tag has its own id")?;
            require(row.sheet.is_some() == self.per_sheet, "a row has a sheet when the record is kept per sheet, and only then")?;
            row.check()?;
        }
        let mut issued = HashSet::new();
        for row in &self.issued {
            require(issued.insert(row.id), "a row is issued once")?;
            row.check()?;
        }
        // An issued copy keeps its row's id, row or no row: only a tag can't have it.
        ids.extend(issued);
        for tag in &self.tags {
            require(ids.insert(tag.id), "each row and tag has its own id")?;
            require(tag.lost.is_some() || self.rows.iter().any(|r| r.id == tag.row), "a tag is bound to a row")?;
            tag.check()?;
            if let Some(text) = &tag.lost {
                check_label(text).map_err(cell_rule)?;
            }
        }
        require(self.clouds.len() <= MAX_ISSUED, "a record has at most 10,000 clouds")?;
        for cloud in &self.clouds {
            require(ids.insert(cloud.id), "each row, tag and cloud has its own id")?;
            require(cloud.lost.is_some() || self.rows.iter().any(|r| r.id == cloud.row), "a cloud is bound to a row")?;
            cloud.check()?;
            if let Some(text) = &cloud.lost {
                check_label(text).map_err(cell_rule)?;
            }
        }
        Ok(())
    }

    pub fn clouds(&self) -> &[Cloud] {
        &self.clouds
    }

    /// Every id the record holds, each once: its rows', its issued copies' (a copy has its row's),
    /// its tags' and its clouds'.
    pub fn ids(&self) -> impl Iterator<Item = u64> + '_ {
        let rows: BTreeSet<u64> = self.rows.iter().chain(&self.issued).map(|r| r.id).collect();
        rows.into_iter().chain(self.tags.iter().map(|t| t.id)).chain(self.clouds.iter().map(|c| c.id))
    }

    /// Whether row `id` has an issued copy.
    pub fn is_issued(&self, id: u64) -> bool {
        self.issued.iter().any(|r| r.id == id)
    }

    /// Whether a row, an issued copy, a tag or a cloud has `id`, or a tag or a cloud is bound to it.
    fn id_taken(&self, id: u64) -> bool {
        self.rows.iter().chain(&self.issued).any(|r| r.id == id)
            || self.tags.iter().any(|t| t.id == id || t.row == id)
            || self.clouds.iter().any(|c| c.id == id || c.row == id)
    }

    fn row_mut(&mut self, id: u64) -> Result<&mut RevisionRow> {
        self.rows.iter_mut().find(|r| r.id == id).ok_or(Invalid("no row has that id"))
    }

    /// The next revision for `sheet`: after the highest among its rows and its issued history.
    /// None when nothing follows the highest (past `u64`), so none is ever given out twice.
    pub fn next_revision(&self, sheet: Option<u64>) -> Option<String> {
        let labels = self.rows.iter().chain(&self.issued).filter(|r| r.sheet == sheet).map(|r| r.revision.as_str());
        let highest = labels.filter_map(|l| l.parse::<u64>().ok()).max();
        highest.map_or(Some(u64::from(self.numbering.start)), |n| n.checked_add(1)).map(|n| n.to_string())
    }

    /// Adds row `id` for `sheet` (none unless the record is kept per sheet) with the next revision
    /// and nothing else: people type the rest.
    pub fn add(&mut self, sheet: Option<u64>, id: u64) -> Result<()> {
        require(self.rows.len() < MAX_ROWS, "a record has at most 1000 rows")?;
        require(sheet.is_some() == self.per_sheet, "a row has a sheet when the record is kept per sheet, and only then")?;
        let revision = self.next_revision(sheet).ok_or(Invalid("no revision follows the highest one"))?;
        require(!self.id_taken(id), "that id is taken")?;
        self.rows.push(RevisionRow { id, sheet, revision, ..RevisionRow::default() });
        Ok(())
    }

    /// Sets one of a row's texts as typed, by the cell text rules (a revision is one line).
    pub fn set(&mut self, id: u64, field: Field, text: &str) -> Result<()> {
        if field == Field::Revision {
            check_label(text).map_err(cell_rule)?;
        } else {
            check_text([text]).map_err(cell_rule)?;
        }
        *self.row_mut(id)?.field_mut(field) = text.to_string();
        Ok(())
    }

    /// Hides a row from the table, or shows it again.
    pub fn hide(&mut self, id: u64, hidden: bool) -> Result<()> {
        self.row_mut(id)?.hidden = hidden;
        Ok(())
    }

    /// Deletes a row: the issued history keeps any copy of it. The tags and clouds bound to it, by
    /// id, which keep the revision they showed, marked lost.
    pub fn delete(&mut self, id: u64) -> Result<Lost> {
        let at = self.rows.iter().position(|r| r.id == id).ok_or(Invalid("no row has that id"))?;
        let row = self.rows.remove(at);
        let mut lost = Lost::default();
        for tag in self.tags.iter_mut().filter(|t| t.row == id) {
            tag.lost = Some(tag.text.clone().unwrap_or_else(|| row.revision.clone()));
            lost.tags.push(tag.id);
        }
        for cloud in self.clouds.iter_mut().filter(|c| c.row == id) {
            cloud.lost = Some(row.revision.clone());
            lost.clouds.push(cloud.id);
        }
        Ok(lost)
    }

    /// Appends a copy of a row, as it reads now, to the issued history, with the model version it
    /// was issued against when there is one. A row is issued once: a change is a new revision.
    pub fn issue(&mut self, id: u64, model_version: Option<ModelVersion>) -> Result<()> {
        require(self.issued.len() < MAX_ISSUED, "a record's issued history holds at most 10,000 entries")?;
        let mut row = self.rows.iter().find(|r| r.id == id).ok_or(Invalid("no row has that id"))?.clone();
        require(!self.is_issued(id), "a row is issued once: make a new revision")?;
        row.model_version = model_version;
        row.check()?;
        self.issued.push(row);
        Ok(())
    }

    /// Adds tag `id` bound to a row, on `sheet` at `at`, at the default size.
    pub fn add_tag(&mut self, row: u64, id: u64, sheet: u64, at: [f64; 2]) -> Result<()> {
        require(self.tags.len() < MAX_ISSUED, "a record has at most 10,000 tags")?;
        require(self.rows.iter().any(|r| r.id == row), "no row has that id")?;
        require(!self.id_taken(id), "that id is taken")?;
        let tag = Tag { id, row, sheet, at, size_mm: DEFAULT_TAG_MM, text: None, lost: None };
        tag.check()?;
        self.tags.push(tag);
        Ok(())
    }

    /// Changes tag `id` by `change`, which must leave it keeping a tag's rules.
    pub fn edit_tag(&mut self, id: u64, change: impl FnOnce(&mut Tag)) -> Result<()> {
        let tag = self.tags.iter_mut().find(|t| t.id == id).ok_or(Invalid("no tag has that id"))?;
        let mut edited = tag.clone();
        change(&mut edited);
        edited.check()?;
        *tag = edited;
        Ok(())
    }

    /// Deletes tag `id`.
    pub fn delete_tag(&mut self, id: u64) -> Result<()> {
        let at = self.tags.iter().position(|t| t.id == id).ok_or(Invalid("no tag has that id"))?;
        self.tags.remove(at);
        Ok(())
    }

    /// Deletes the tags `ids` lists, by id: what deleting their sheet takes.
    pub fn delete_tags(&mut self, ids: &[u64]) {
        self.tags.retain(|t| !ids.contains(&t.id));
    }

    /// Adds cloud `id` bound to a row, on `on`, round `points`, its arcs about `arc_mm` long.
    pub fn add_cloud(&mut self, row: u64, id: u64, on: CloudOn, points: Vec<[f64; 2]>, arc_mm: f64) -> Result<()> {
        require(self.clouds.len() < MAX_ISSUED, "a record has at most 10,000 clouds")?;
        require(self.rows.iter().any(|r| r.id == row), "no row has that id")?;
        require(!self.id_taken(id), "that id is taken")?;
        let cloud = Cloud { id, row, on, points, arc_mm, lost: None };
        cloud.check()?;
        self.clouds.push(cloud);
        Ok(())
    }

    /// Changes cloud `id` by `change`, which must leave it keeping a cloud's rules.
    pub fn edit_cloud(&mut self, id: u64, change: impl FnOnce(&mut Cloud)) -> Result<()> {
        let cloud = self.clouds.iter_mut().find(|c| c.id == id).ok_or(Invalid("no cloud has that id"))?;
        let mut edited = cloud.clone();
        change(&mut edited);
        edited.check()?;
        *cloud = edited;
        Ok(())
    }

    /// Deletes cloud `id`.
    pub fn delete_cloud(&mut self, id: u64) -> Result<()> {
        let at = self.clouds.iter().position(|c| c.id == id).ok_or(Invalid("no cloud has that id"))?;
        self.clouds.remove(at);
        Ok(())
    }

    /// Deletes the clouds `ids` lists, by id: what deleting their sheet or view takes.
    pub fn delete_clouds(&mut self, ids: &[u64]) {
        self.clouds.retain(|c| !ids.contains(&c.id));
    }

    /// The revision a cloud shows: its row's, or the one it had once its row went.
    pub fn cloud_text(&self, cloud: &Cloud) -> TagText {
        match (&cloud.lost, self.rows.iter().find(|r| r.id == cloud.row)) {
            (Some(lost), _) => TagText::Lost(lost.clone()),
            (None, Some(row)) => TagText::Revision(row.revision.clone()),
            // A damaged file's cloud of a row that isn't there.
            (None, None) => TagText::Lost(String::new()),
        }
    }

    /// What a tag shows.
    pub fn tag_text(&self, tag: &Tag) -> TagText {
        if let Some(lost) = &tag.lost {
            return TagText::Lost(lost.clone());
        }
        match (&tag.text, self.rows.iter().find(|r| r.id == tag.row)) {
            (Some(text), _) => TagText::Override(text.clone()),
            (None, Some(row)) => TagText::Revision(row.revision.clone()),
            // A damaged file's tag of a row that isn't there.
            (None, None) => TagText::Lost(String::new()),
        }
    }

    /// The newest row for `sheet`, hidden or not (hiding only changes the table): what a title
    /// block's revision fields read.
    pub fn newest(&self, sheet: Option<u64>) -> Option<&RevisionRow> {
        self.rows.iter().rev().find(|r| r.sheet == sheet)
    }

    /// `sheet`'s shown rows as a revision table reads them, in order, each keyed by its id as a file
    /// writes it.
    pub fn table_rows(&self, sheet: Option<u64>) -> Vec<table::Row> {
        let fields =
            |row: &RevisionRow| Field::ALL.into_iter().filter_map(|f| Some((f.key().to_string(), row.field(f.key())?.to_string()))).collect();
        self.rows
            .iter()
            .filter(|r| r.sheet == sheet && !r.hidden)
            .map(|r| table::Row { key: crate::ids::encode(r.id), kind: RowKind::Part, purchased: false, fields: fields(r) })
            .collect()
    }
}

/// The revision table's default definition: a column for each field, heading at the top, every
/// column as wide as its text until a width is set.
pub fn table() -> Table {
    let column = |f: Field| Column {
        name: f.key().to_string(),
        heading: f.heading().to_string(),
        content: Content(vec![Part::Field { source: Source::Row, key: f.key().to_string(), format: cell::Format::default() }]),
        width_mm: None,
        align: HAlign::Left,
        printed: true,
    };
    Table {
        columns: Field::ALL.into_iter().map(column).collect(),
        heading: Heading::Top,
        row_height_mm: 7.0,
        cap_mm: 2.5,
        outline_line_mm: 0.7,
        cell_line_mm: 0.35,
        filter: table::Filter::default(),
        overrides: Vec::new(),
    }
}

#[cfg(test)]
#[path = "revision_tests.rs"]
mod tests;
