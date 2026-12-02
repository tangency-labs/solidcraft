//! A drawing's saved tables (#3874): a parts list or a revision table on one of its sheets. The
//! record says what the table lists, how it reads ([`Table`]) and where it sits; its rows are never
//! saved, so it reads the design and the revision record as they are when it is drawn.
//!
//! - **A parts list** lists one bill of materials view of a component of the drawing's design,
//!   with the options [`crate::bom::ItemNumbers`] saves. Its source is checked against the
//!   drawing's sources; a component deleted since is for what draws it to report.
//!   [`PartsList::rows`] gives a list's rows as a table reads them.
//! - **Where it sits** is a corner of the sheet's drawing space with an offset, so a change of
//!   paper takes it along and moves nothing else, or a free place on paper.
//!
//! The rules, beside the record's: a table is on one of the drawing's sheets; its definition keeps
//! [`Table::validate`]; its place is on paper ([`is_paper_coordinate`]); at most [`MAX_TABLES`],
//! listed by id.

use serde::{Deserialize, Serialize};
use solidcraft_geom::cell::{Content, Format, HAlign, Part, Source};
use solidcraft_geom::drawing_view::is_paper_coordinate;
use solidcraft_geom::paper::MAX_SIDE_MM;
use solidcraft_geom::table::{self, BALLOONED, Column, Filter, Heading, Table};

use super::by_id::Record;
use super::{Drawing, SheetComponent, require};
use crate::assembly::BomType;
use crate::bom::{self, Bom, Group, Mass, Quantity, Request, View};
use crate::display_units::{NumberFormat, format_length, format_number};
use crate::{DocError, Result, ids};

/// The most tables a drawing may have.
pub const MAX_TABLES: usize = 1_000;
/// The most decimals a mass may show.
const MAX_MASS_DECIMALS: u8 = 6;

/// A table on a sheet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SheetTable {
    #[serde(with = "crate::ids")]
    pub id: u64,
    /// The sheet it is on.
    #[serde(with = "crate::ids")]
    pub sheet: u64,
    pub kind: Kind,
    pub table: Table,
    pub place: Place,
}

/// What a table lists.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Kind {
    PartsList(PartsList),
    /// The drawing's revision rows ([`Drawing::revisions`]).
    Revision,
}

/// The bill of materials view a parts list lists, in the words [`crate::bom::ItemNumbers`] saves.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartsList {
    /// The component listed (0: the design). Absent in a template, until its design is chosen.
    #[serde(default = "unbound", skip_serializing_if = "is_unbound")]
    pub of: SheetComponent,
    #[serde(default, rename = "levels")]
    pub view: View,
    #[serde(default, rename = "group_by")]
    pub group: Group,
    #[serde(default, rename = "group_children", skip_serializing_if = "std::ops::Not::not")]
    pub fold: bool,
    #[serde(default, rename = "show_purchased_contents", skip_serializing_if = "std::ops::Not::not")]
    pub purchased_contents: bool,
    #[serde(default)]
    pub mass: MassFormat,
}

fn unbound() -> SheetComponent {
    SheetComponent::UNBOUND
}

fn is_unbound(of: &SheetComponent) -> bool {
    *of == SheetComponent::UNBOUND
}

/// How a parts list shows a mass.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MassFormat {
    pub unit: MassUnit,
    pub decimals: u8,
}

impl Default for MassFormat {
    fn default() -> Self {
        MassFormat { unit: MassUnit::Kg, decimals: 2 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MassUnit {
    G,
    Kg,
    Lb,
}

/// Where a table sits.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Place {
    /// The table's `corner` at that corner of the sheet's drawing space, moved by `offset_mm`.
    Anchor {
        corner: Corner,
        #[serde(default)]
        offset_mm: [f64; 2],
    },
    /// Its outline's top left, in millimetres from the sheet's lower-left corner.
    At([f64; 2]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl PartsList {
    /// The list as the bill of materials asks for it, unweighed.
    pub fn request(&self) -> Request {
        Request {
            source: self.of.component,
            view: self.view,
            group: self.group,
            fold: self.fold,
            mass: false,
            purchased_contents: self.purchased_contents,
            suppressed_parts: false,
        }
    }

    /// Each row of `list` as a table reads it, each followed by the rows listed under it, with its
    /// values formatted. A length is shown in `units`. A value the row doesn't have is left out, so the
    /// cell shows [`solidcraft_geom::cell::MISSING`]: a mass not weighed or not known, or a quantity that doesn't add up.
    pub fn rows(&self, list: &Bom, units: &str) -> Vec<table::Row> {
        let row = |(item, row): (Vec<u32>, &bom::Row)| {
            // Free properties first, so that none takes the place of a value below.
            let mut fields = row.properties.clone();
            let values = [
                ("item", bom::item_text(&item)),
                ("part_number", row.part_number.clone()),
                ("name", row.names.join("; ")),
                ("description", row.description.clone()),
                ("revision", row.revision.clone()),
                ("material", row.materials.join("; ")),
                ("count", row.count.to_string()),
            ];
            fields.extend(values.map(|(key, value)| (key.to_string(), value)));
            // A column named `finish` (a list starts without one; the editor adds it) shows the part's
            // finish; without one the free property of that name (already in `fields`) shows, as it always did.
            if !row.finish.is_empty() {
                fields.insert("finish".to_string(), row.finish.clone());
            }
            // In one of the row it is listed under, as a list reads; `count` has them all.
            let quantity = match row.quantity {
                Quantity::Count => Some(row.each.to_string()),
                Quantity::Pieces(n) => Some(n.to_string()),
                Quantity::Length(mm) => Some(format_length(mm, units, 2)),
                Quantity::Unknown(_) => None,
            };
            let values = [("quantity", quantity), ("mass", self.mass.text(row.mass))];
            fields.extend(values.into_iter().filter_map(|(key, value)| Some((key.to_string(), value?))));
            let kind = if row.assembly { table::RowKind::Assembly } else { table::RowKind::Part };
            table::Row { key: row.key.text(), kind, purchased: row.bom_type == BomType::Purchased, fields }
        };
        list.rows_deep().into_iter().map(row).collect()
    }
}

impl MassFormat {
    /// A mass as this format shows it, without its unit: the column's heading says that.
    fn text(self, mass: Mass) -> Option<String> {
        let Mass::Grams(grams) = mass else { return None };
        let in_grams = match self.unit {
            MassUnit::G => 1.0,
            MassUnit::Kg => 1000.0,
            MassUnit::Lb => 453.592_37,
        };
        format_number(grams / in_grams, self.decimals, &NumberFormat::default()).ok().map(|shown| shown.text)
    }
}

impl Kind {
    /// The definition a new table of this kind starts with: headings on top, rows of 7 mm, each
    /// column as wide as its text. A parts list's last column says how many balloons point at each
    /// row, for its editor alone: it isn't printed.
    pub fn default_table(&self) -> Table {
        let columns = match self {
            Kind::PartsList(_) => {
                let fields = PARTS_LIST_FIELDS.iter().take(DEFAULT_FIELDS).map(|&(key, heading, align)| column(key, heading, align));
                fields.chain([Column { printed: false, ..column(BALLOONED, "BALLOONED", HAlign::Centre) }]).collect()
            }
            Kind::Revision => vec![
                column("revision", "REV", HAlign::Centre),
                column("description", "DESCRIPTION", HAlign::Left),
                column("designer", "DRAWN", HAlign::Left),
                column("checker", "CHECKED", HAlign::Left),
                column("date", "DATE", HAlign::Left),
            ],
        };
        Table {
            columns,
            heading: Heading::Top,
            row_height_mm: 7.0,
            cap_mm: 3.5,
            outline_line_mm: 0.7,
            cell_line_mm: 0.35,
            filter: Filter::default(),
            overrides: Vec::new(),
        }
    }

    /// Where a new table of this kind goes: a parts list at the top right, a revision table at the
    /// bottom left.
    pub fn default_place(&self) -> Place {
        let corner = match self {
            Kind::PartsList(_) => Corner::TopRight,
            Kind::Revision => Corner::BottomLeft,
        };
        Place::Anchor { corner, offset_mm: [0.0, 0.0] }
    }
}

fn column(key: &str, heading: &str, align: HAlign) -> Column {
    let content = Content(vec![Part::Field { source: Source::Row, key: key.into(), format: Format::default() }]);
    Column { name: key.into(), heading: heading.into(), content, width_mm: None, align, printed: true }
}

/// The fields every parts list row has (see [`PartsList::rows`]), each with the heading and
/// alignment a column of it starts with. A new list shows the first [`DEFAULT_FIELDS`].
pub const PARTS_LIST_FIELDS: [(&str, &str, HAlign); 9] = [
    ("item", "ITEM", HAlign::Centre),
    ("quantity", "QTY", HAlign::Centre),
    ("name", "NAME", HAlign::Left),
    ("description", "DESCRIPTION", HAlign::Left),
    ("material", "MATERIAL", HAlign::Left),
    ("mass", "MASS", HAlign::Right),
    ("part_number", "PART NUMBER", HAlign::Left),
    ("revision", "REV", HAlign::Centre),
    ("finish", "FINISH", HAlign::Left),
];
const DEFAULT_FIELDS: usize = 6;

/// A new column for the built-in parts list field `key`, named after it; `None` for a key that
/// isn't one of [`PARTS_LIST_FIELDS`].
pub fn parts_list_field(key: &str) -> Option<Column> {
    PARTS_LIST_FIELDS.iter().find(|field| field.0 == key).map(|&(key, heading, align)| column(key, heading, align))
}

/// A new column showing the row's free property `key` under `heading`, left-aligned and as wide as
/// its text. Its name comes from the heading in snake case and is none of `taken` (nor
/// [`BALLOONED`]): `_2`, `_3` on a clash, `column_N` when the heading has no ASCII letter or digit,
/// `column_` before a leading digit, at most 64 bytes.
pub fn column_for_property(key: &str, heading: &str, taken: &[&str]) -> Column {
    // Short enough that "_" and a 7-digit number still fit in a name's 64 bytes.
    const BASE_BYTES: usize = 56;
    let mut base = String::new();
    for word in heading.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()) {
        if base.len() + 1 + word.len() > BASE_BYTES {
            break;
        }
        if !base.is_empty() {
            base.push('_');
        }
        base.push_str(&word.to_ascii_lowercase());
    }
    if base.is_empty() && heading.bytes().any(|b| b.is_ascii_alphanumeric()) {
        // One word longer than the limit: its first bytes (all ASCII, so any cut is a char boundary).
        let word = heading.split(|c: char| !c.is_ascii_alphanumeric()).find(|w| !w.is_empty()).unwrap_or_default();
        base = word.get(..BASE_BYTES).unwrap_or(word).to_ascii_lowercase();
    }
    if base.starts_with(|c: char| c.is_ascii_digit()) {
        let prefixed = format!("column_{base}");
        base = prefixed.get(..BASE_BYTES).unwrap_or(&prefixed).trim_end_matches('_').to_string();
    }
    let free = |name: &String| name != BALLOONED && !taken.contains(&name.as_str());
    // One of `taken.len() + 2` candidates is free: the loop is bounded by the caller's list.
    let name = if base.is_empty() {
        (1..=taken.len() + 2).map(|n| format!("column_{n}")).find(free)
    } else {
        std::iter::once(base.clone()).chain((2..=taken.len() + 2).map(|n| format!("{base}_{n}"))).find(free)
    }
    .unwrap_or_default();
    let content = Content(vec![Part::Field { source: Source::Row, key: key.into(), format: Format::default() }]);
    Column { name, heading: heading.into(), content, width_mm: None, align: HAlign::Left, printed: true }
}

/// `table` without its column `name`, and without the overrides and text filters that name it, so
/// it stays a table [`Table::validate`] accepts. A name the table doesn't have changes nothing.
pub fn without_column(table: &Table, name: &str) -> Table {
    let mut table = table.clone();
    table.columns.retain(|c| c.name != name);
    table.overrides.retain(|o| o.column != name);
    table.filter.text.retain(|f| f.column != name);
    table
}

impl Record for SheetTable {
    fn id(&self) -> u64 {
        self.id
    }
}

impl Drawing {
    /// The tables' rules (the module's notes).
    pub(super) fn check_tables(&self) -> Result<()> {
        self.tables.check(MAX_TABLES, "table", |t| self.check_table(t))
    }

    fn check_table(&self, t: &SheetTable) -> Result<()> {
        require(self.sheets.iter().any(|s| s.id == t.sheet), || format!("it is on sheet {}, which the drawing doesn't have", ids::encode(t.sheet)))?;
        t.table.validate().map_err(|e| DocError::Invalid(e.to_string()))?;
        if let Kind::PartsList(list) = &t.kind {
            let named = || format!("it lists source {}, which the drawing doesn't have", ids::encode(list.of.source));
            let unbound = self.sources.is_empty() && list.of == SheetComponent::UNBOUND;
            require(unbound || self.sources.iter().any(|s| s.id == list.of.source), named)?;
            require(list.mass.decimals <= MAX_MASS_DECIMALS, || format!("a mass shows at most {MAX_MASS_DECIMALS} decimals"))?;
        } else {
            require(t.table.filter.ballooned.is_none(), || "only a parts list has rows a balloon reads".to_string())?;
        }
        let [x, y] = match t.place {
            Place::Anchor { offset_mm, .. } => offset_mm,
            Place::At(at) => at,
        };
        require(is_paper_coordinate(x) && is_paper_coordinate(y), || format!("its place is at most {MAX_SIDE_MM} mm on paper"))
    }
}

#[cfg(test)]
#[path = "table_tests.rs"]
mod tests;
