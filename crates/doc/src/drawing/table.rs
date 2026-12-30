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
use super::{Drawing, Owner, SheetComponent, require};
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

fn bottom_right() -> Corner {
    Corner::BottomRight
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
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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
    /// Its `corner` on a corner `point` of the sheet's title block (#3874), moved by `offset_mm`.
    /// Its bottom right on the block's top right stands it on the block, growing up as rows are
    /// added; on the block's bottom left, beside it. On a sheet without a block, it is anchored to
    /// that corner of the drawing space.
    OnTitleBlock {
        #[serde(default)]
        point: BlockPoint,
        #[serde(default = "bottom_right")]
        corner: Corner,
        #[serde(default)]
        offset_mm: [f64; 2],
    },
    /// Its `corner` on point `on` of its sheet (#3874): a corner of another table, or a point of
    /// one of the sheet's own sketches, moved by `offset_mm`. It follows the point when the other
    /// table grows or moves, or the sketch changes. When the point goes, the table is set free
    /// where it stood (`Place::At`), so it doesn't jump.
    OnPoint {
        on: AnchorPoint,
        corner: Corner,
        #[serde(default)]
        offset_mm: [f64; 2],
    },
}

/// A point of a sheet a table can be anchored to ([`Place::OnPoint`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum AnchorPoint {
    /// Corner `corner` of table `table`, on the same sheet.
    Table {
        #[serde(with = "crate::ids")]
        table: u64,
        corner: Corner,
    },
    /// Point `point` of sketch `sketch`, one of the same sheet's own sketches (not a view's), by
    /// the id the sketch keeps for it through edits ([`solidcraft_sketch::Sketch::resolve_point`]:
    /// `p3`, `l1.end`).
    SketchPoint {
        #[serde(with = "crate::ids")]
        sketch: u64,
        point: String,
    },
}

impl Place {
    /// Its offset from its anchor, or its outline's top left for a free place.
    pub fn offset_mm(&self) -> [f64; 2] {
        match self {
            Place::Anchor { offset_mm, .. } | Place::OnTitleBlock { offset_mm, .. } | Place::OnPoint { offset_mm, .. } => *offset_mm,
            Place::At(at) => *at,
        }
    }
}

/// The corners of a title block a table can be placed on: those that face the drawing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockPoint {
    #[default]
    TopRight,
    BottomLeft,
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
        self.rows_with(list, units, &[])
    }

    /// [`PartsList::rows`], then, when the list shows press-in hardware, a row for each of
    /// `hardware` (what [`bom::Tree::press_in_hardware`] counts in the parts listed): a purchased
    /// part named by its kind and thread, with the catalogue part id as its part number.
    pub fn rows_with(&self, list: &Bom, units: &str, hardware: &[bom::HardwareCount]) -> Vec<table::Row> {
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
            // In one of the row it is listed under, as a list reads; `count` has them all.
            let quantity = match row.each_quantity.unwrap_or(row.quantity) {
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
        let mut rows: Vec<table::Row> = list.rows_deep().into_iter().map(row).collect();
        if self.hardware {
            rows.extend(hardware.iter().map(hardware_row));
        }
        rows
    }
}

/// The row of one kind of press-in hardware: its key is stable (`hardware:nut.m5`, a length after a
/// colon in millimetres), so a row's overrides stay with it.
fn hardware_row(h: &bom::HardwareCount) -> table::Row {
    use crate::hardware_catalog::HardwareKind;
    let shown = match h.kind {
        HardwareKind::Nut => "Self-clinching nut",
        HardwareKind::FlushNut => "Flush nut",
        HardwareKind::Stud => "Stud",
        HardwareKind::Standoff => "Standoff",
    };
    let length = h.length.filter(|_| h.kind.has_length());
    let description = match length {
        // The catalogue size is part of the metric designation (M4 × 10 mm), so it reads as the
        // nominal millimetres whatever the drawing's units, with no trailing zeros.
        Some(mm) => format!("{} \u{d7} {} mm", h.thread, (mm * 1000.0).round() / 1000.0),
        None => h.thread.clone(),
    };
    let key = match length {
        // To the micrometre, written the shortest way: 10 mm is `10`.
        Some(mm) => format!("hardware:{}:{}", h.part, (mm * 1000.0).round() / 1000.0),
        None => format!("hardware:{}", h.part),
    };
    let count = h.count.to_string();
    let fields = [
        ("name", format!("{shown} {}", h.thread)),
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
        let in_grams = match self.unit {
            MassUnit::G => 1.0,
            MassUnit::Kg => 1000.0,
            MassUnit::Lb => 453.592_37,
        };
        format_number(grams / in_grams, self.decimals, &NumberFormat::default()).ok().map(|shown| shown.text)
    }
}

impl Kind {
    /// The definition a new table of this kind starts with: headings on top, rows of 7 mm; a parts
    /// list's columns as wide as their text, a revision table's at set widths. A parts list's last column says how many balloons point at each
    /// row, for its editor alone: it isn't printed.
    pub fn default_table(&self) -> Table {
        let columns = match self {
            Kind::PartsList(_) => vec![
                column("item", "ITEM", HAlign::Centre),
                column("quantity", "QTY", HAlign::Centre),
                column("name", "NAME", HAlign::Left),
                column("description", "DESCRIPTION", HAlign::Left),
                column("material", "MATERIAL", HAlign::Left),
                column("mass", "MASS", HAlign::Right),
                Column { printed: false, ..column(BALLOONED, "BALLOONED", HAlign::Centre) },
            ],
            // Set widths, 196 mm in all, so the table keeps its size as rows are added: room for a
            // sentence of description, the names and dates centred under their headings.
            Kind::Revision => vec![
                sized(column("revision", "REV", HAlign::Centre), 12.0),
                sized(column("description", "DESCRIPTION", HAlign::Left), 100.0),
                sized(column("designer", "DRAWN", HAlign::Centre), 28.0),
                sized(column("checker", "CHECKED", HAlign::Centre), 28.0),
                sized(column("date", "DATE", HAlign::Centre), 28.0),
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

    /// Where a new table of this kind goes without a title block: a parts list at the top right, a
    /// revision table at the bottom left. A new parts list stands on its sheet's block when it has
    /// one (`drawing.table.add`).
    pub fn default_place(&self) -> Place {
        let corner = match self {
            Kind::PartsList(_) => Corner::TopRight,
            Kind::Revision => Corner::BottomLeft,
        };
        Place::Anchor { corner, offset_mm: [0.0, 0.0] }
    }
}

fn sized(column: Column, width_mm: f64) -> Column {
    Column { width_mm: Some(width_mm), ..column }
}

fn column(key: &str, heading: &str, align: HAlign) -> Column {
    let content = Content(vec![Part::Field { source: Source::Row, key: key.into(), format: Format::default() }]);
    Column { name: key.into(), heading: heading.into(), content, width_mm: None, align, printed: true }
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
        let [x, y] = t.place.offset_mm();
        require(is_paper_coordinate(x) && is_paper_coordinate(y), || format!("its place is at most {MAX_SIDE_MM} mm on paper"))?;
        let Place::OnPoint { on, .. } = &t.place else { return Ok(()) };
        match on {
            AnchorPoint::Table { table, .. } => {
                let other = self
                    .tables
                    .by_id(*table)
                    .ok_or_else(|| invalid_anchor(format!("table {}, which the drawing doesn't have", ids::encode(*table))))?;
                require(other.sheet == t.sheet, || format!("it is anchored to table {}, which is on another sheet", ids::encode(*table)))?;
                // Each table along the chain is anchored to the next; one that comes back round
                // would have no place to start from.
                let mut seen = vec![t.id];
                let mut next = Some(other);
                while let Some(at) = next {
                    require(!seen.contains(&at.id), || {
                        format!("it is anchored to table {} round a loop of tables anchored to each other", ids::encode(*table))
                    })?;
                    seen.push(at.id);
                    next = match &at.place {
                        Place::OnPoint { on: AnchorPoint::Table { table, .. }, .. } => self.tables.by_id(*table),
                        _ => None,
                    };
                }
                Ok(())
            }
            AnchorPoint::SketchPoint { sketch, point } => {
                let record = self
                    .sheet_sketch(*sketch)
                    .ok_or_else(|| invalid_anchor(format!("sketch {}, which the drawing doesn't have", ids::encode(*sketch))))?;
                require(record.owner == Owner::Sheet(t.sheet), || {
                    format!("it is anchored to sketch {}, which is not one of its sheet's own sketches", ids::encode(*sketch))
                })?;
                require(record.sketch.resolve_point(point).is_some(), || {
                    format!("it is anchored to point `{point}` of sketch {}, which the sketch doesn't have", ids::encode(*sketch))
                })
            }
        }
    }

    /// Whether `t` is anchored to a point of its sheet ([`Place::OnPoint`]) that this drawing no
    /// longer has there: a table gone or on another sheet, a sketch gone or not its sheet's own,
    /// or a point its sketch no longer has.
    pub fn anchor_is_lost(&self, t: &SheetTable) -> bool {
        let Place::OnPoint { on, .. } = &t.place else { return false };
        match on {
            AnchorPoint::Table { table, .. } => self.tables.by_id(*table).is_none_or(|other| other.sheet != t.sheet),
            AnchorPoint::SketchPoint { sketch, point } => {
                self.sheet_sketch(*sketch).is_none_or(|record| record.owner != Owner::Sheet(t.sheet) || record.sketch.resolve_point(point).is_none())
            }
        }
    }
}

/// A table anchored to something the drawing doesn't have.
fn invalid_anchor(what: String) -> DocError {
    DocError::Invalid(format!("it is anchored to {what}"))
}

#[cfg(test)]
#[path = "table_tests.rs"]
mod tests;
