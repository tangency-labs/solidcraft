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
use solidcraft_geom::cell::{CellAlign, Content, Format, PADDING_MM, PaperText, Part, Source};
use solidcraft_geom::drawing_view::is_paper_coordinate;
use solidcraft_geom::paper::MAX_SIDE_MM;
use solidcraft_geom::table::{self, BALLOONED, Column, Filter, Heading, Table};

use super::by_id::Record;
use super::{Drawing, SheetComponent, require};
use crate::assembly::BomType;
use crate::bom::{self, Bom, Group, Mass, Quantity, Request, View};
use crate::display_units::{DecimalMarker, NumberFormat, format_length, format_number, legible_mass};
use crate::hardware_catalog::HardwareKind;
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
    /// One more row for each kind of press-in hardware (a self-clinching nut, stud or standoff) in
    /// the parts listed (#20112). A drawing saved without it lists none, as it always did.
    #[serde(default, rename = "press_in_hardware", skip_serializing_if = "std::ops::Not::not")]
    pub hardware: bool,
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
        self.rows_with(list, units, DecimalMarker::Point, &[], &|_| String::new())
    }

    /// [`PartsList::rows`], then, when the list shows press-in hardware, a row for each of
    /// `hardware` (what [`bom::Tree::press_in_hardware`] counts in the parts listed): a purchased
    /// part named by its kind, as `named` calls it in the drawing's language, and thread, with the
    /// catalogue part id as its part number. The list's numbers are written with `marker`.
    pub fn rows_with(
        &self,
        list: &Bom,
        units: &str,
        marker: DecimalMarker,
        hardware: &[bom::HardwareCount],
        named: &dyn Fn(HardwareKind) -> String,
    ) -> Vec<table::Row> {
        let row = |(item, row): (Vec<u32>, &bom::Row)| {
            // Free properties first, so that none takes the place of a value below.
            let mut fields = row.properties.clone();
            // These two are left out when the row has none, so a property of the name must not stay.
            fields.remove("quantity");
            fields.remove("mass");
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
            // Which published library the part came from, under names of their own: a part's free
            // property `source` or `license` stays what its column shows.
            for (key, value) in SOURCE_KEYS.into_iter().zip([&row.source, &row.source_version, &row.license]) {
                if !value.is_empty() {
                    fields.insert(key.to_string(), value.clone());
                }
            }
            // In one of the row it is listed under, as a list reads; `count` has them all.
            let quantity = match row.each_quantity.unwrap_or(row.quantity) {
                Quantity::Count => Some(row.each.to_string()),
                Quantity::Pieces(n) => Some(n.to_string()),
                Quantity::Length(mm) => Some(format_length(mm, units, 2)),
                Quantity::Unknown(_) => None,
            };
            // Its numbers with the drawing's decimal mark (`Drawing::decimal_marker`).
            let written = |number: Option<String>| number.map(|number| marker.written(&number).into_owned());
            let values = [("quantity", written(quantity)), ("mass", written(self.mass.text(row.mass)))];
            fields.extend(values.into_iter().filter_map(|(key, value)| Some((key.to_string(), value?))));
            let kind = if row.assembly { table::RowKind::Assembly } else { table::RowKind::Part };
            table::Row { key: row.key.text(), kind, purchased: row.bom_type == BomType::Purchased, fields }
        };
        let mut rows: Vec<table::Row> = list.rows_deep().into_iter().map(row).collect();
        if self.hardware {
            rows.extend(hardware.iter().map(|h| hardware_row(h, &named(h.kind), marker)));
        }
        rows
    }
}

/// The row of one kind of press-in hardware, called `shown` and its sizes with `marker`: its key is
/// stable (`hardware:nut.m5`, a length after a colon in millimetres), so a row's overrides stay with it.
fn hardware_row(h: &bom::HardwareCount, shown: &str, marker: DecimalMarker) -> table::Row {
    let thread = marker.written(&h.thread);
    let length = h.length.filter(|_| h.kind.has_length());
    let description = match length {
        // The catalogue size is part of the metric designation (M4 × 10 mm), so it reads as the
        // nominal millimetres whatever the drawing's units, with no trailing zeros.
        Some(mm) => format!("{thread} \u{d7} {} mm", marker.written(&((mm * 1000.0).round() / 1000.0).to_string())),
        None => thread.to_string(),
    };
    let key = match length {
        // To the micrometre, written the shortest way: 10 mm is `10`.
        Some(mm) => format!("hardware:{}:{}", h.part, (mm * 1000.0).round() / 1000.0),
        None => format!("hardware:{}", h.part),
    };
    let count = h.count.to_string();
    let fields = [
        ("name", format!("{shown} {thread}")),
        ("description", description),
        ("part_number", h.part.clone()),
        ("quantity", count.clone()),
        ("count", count),
    ];
    table::Row { key, kind: table::RowKind::Part, purchased: true, fields: fields.into_iter().map(|(k, v)| (k.to_string(), v)).collect() }
}

impl MassFormat {
    /// A mass as this format shows it, without its unit: the column's heading says that.
    fn text(self, mass: Mass) -> Option<String> {
        let Mass::Grams(grams) = mass else { return None };
        let (unit, in_grams) = match self.unit {
            MassUnit::G => ("g", 1.0),
            MassUnit::Kg => ("kg", 1000.0),
            MassUnit::Lb => ("lb", 453.592_37),
        };
        let shown = format_number(grams / in_grams, self.decimals, &NumberFormat::default()).ok()?.text;
        Some(legible_mass(shown, grams, unit, self.decimals))
    }
}

impl Kind {
    /// The definition a new table of this kind starts with: headings on top, rows of 7 mm; a parts
    /// list's columns as wide as their text, a revision table's at set widths. Each heading is the
    /// built-in message named after its column (`drawing.paper.heading.quantity`, "QTY" in English),
    /// so it prints in the drawing's language. A parts list's last column says how many balloons
    /// point at each row, for its editor alone: it isn't printed.
    pub fn default_table(&self) -> Table {
        let columns = match self {
            Kind::PartsList(_) => vec![
                column("item", CellAlign::Centre),
                column("quantity", CellAlign::Centre),
                column("name", CellAlign::Start),
                column("description", CellAlign::Start),
                column("material", CellAlign::Start),
                column("mass", CellAlign::Right),
                Column { printed: false, ..column(BALLOONED, CellAlign::Centre) },
            ],
            // Set widths, 196 mm in all, so the table keeps its size as rows are added: room for a
            // sentence of description, the names and dates centred under their headings.
            Kind::Revision => vec![
                sized(column("revision", CellAlign::Centre), 12.0),
                sized(column("description", CellAlign::Start), 100.0),
                sized(column("designer", CellAlign::Centre), 28.0),
                sized(column("checker", CellAlign::Centre), 28.0),
                sized(column("date", CellAlign::Centre), 28.0),
            ],
        };
        Table {
            columns,
            heading: Heading::Top,
            row_height_mm: 7.0,
            padding_horizontal_mm: PADDING_MM,
            padding_vertical_mm: PADDING_MM,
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

/// The row values, and the columns, that say which published library a part came from.
const SOURCE_KEYS: [&str; 3] = ["library_source", "library_version", "library_license"];

/// The columns that say which published library a row's parts came from, that library's version and
/// the license it states. A new parts list has none of them.
pub fn source_columns() -> [Column; 3] {
    SOURCE_KEYS.map(|key| column(key, CellAlign::Start))
}

fn sized(column: Column, width_mm: f64) -> Column {
    Column { width_mm: Some(width_mm), ..column }
}

fn column(key: &str, align: CellAlign) -> Column {
    let content = Content(vec![Part::Field { source: Source::Row, key: key.into(), format: Format::default() }]);
    let heading = PaperText::built_in(&format!("drawing.paper.heading.{key}"));
    Column { name: key.into(), heading, content, width_mm: None, align, printed: true }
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
