//! Contracts and result types for the commands in `cmd/drawing_table.rs` (#3874).
//!
//! A table's definition is the record's own words: `columns`, `filter` and `overrides` as a drawing
//! saves them, checked by the record's rules, so nothing here says them twice.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A table, by its id as `drawing.inspect` lists it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TableIdParam(pub u64);

impl<'de> Deserialize<'de> for TableIdParam {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) => solidcraft_doc::ids::decode(&s).map(TableIdParam).ok_or_else(|| serde::de::Error::custom("must be a table's id")),
            _ => Err(serde::de::Error::custom("must be a table's id")),
        }
    }
}

impl JsonSchema for TableIdParam {
    fn schema_name() -> Cow<'static, str> {
        "DrawingTableId".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A table's id: 13 characters of lowercase Crockford base32.", "type": "string", "pattern": "^[0-9a-hjkmnp-tv-z]{13}$"})
    }
}

/// What a table lists: `revision`, or `parts_list`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KindParam {
    Revision,
    PartsList,
}

/// The view a parts list lists, as `assembly.bom` takes it: each left out stays as it is, or is the
/// default on a new list.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ListSet {
    /// Id or name. A new list takes the component its sheet documents, else the design.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Value")]
    pub component: Option<Value>,
    /// `flat`, `top` or `all`.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub levels: Option<Value>,
    /// `part_number` or `definition`.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub group_by: Option<Value>,
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub group_children: Option<Value>,
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub show_purchased_contents: Option<Value>,
    /// A row for each kind of press-in hardware in the parts listed, with how many (default true on a new list; a list saved
    /// without it has none).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub press_in_hardware: Option<Value>,
    /// How it shows a mass: `{unit: g | kg | lb, decimals: 0 to 6}` (default kg to 2).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    pub mass: Option<Value>,
}

/// What a table reads like and where it sits: each left out stays as it is.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct TableSet {
    /// The sheet, by id or name.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub sheet: Option<String>,
    /// A parts list's view: refused on a revision table.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ListSet")]
    pub list: Option<ListSet>,
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    pub columns: Option<Value>,
    /// `top` or `bottom`.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub heading: Option<Value>,
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub row_height_mm: Option<Value>,
    /// From a cell's text to the lines at its left and right: 0 to 100, 1 when the record gives none.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub padding_horizontal_mm: Option<Value>,
    /// From a cell's text to the lines above and below it: 0 to 100, 1 when the record gives none. A row
    /// its height leaves less for grows.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub padding_vertical_mm: Option<Value>,
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub cap_mm: Option<Value>,
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    pub filter: Option<Value>,
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    pub overrides: Option<Value>,
    /// `{anchor: {corner: top_left | top_right | bottom_left | bottom_right, offset_mm?: [x, y]}}`,
    /// or `{at: [x, y]}`, its outline's top left from the sheet's lower-left corner.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    pub place: Option<Value>,
}

/// What `drawing.table.add` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct AddParams {
    /// The sheet, by id or name.
    #[serde(deserialize_with = "super::drawing_sheet::sheet_ref")]
    pub sheet: String,
    pub kind: KindParam,
    #[serde(default)]
    pub set: TableSet,
}

/// What `drawing.revision_table` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct RevisionTableParams {
    /// The sheet, by id or name.
    #[serde(deserialize_with = "super::drawing_sheet::sheet_ref")]
    pub sheet: String,
    /// The texts of a first revision, added with the table when the drawing has no revision yet
    /// (its revision the drawing's first number unless given).
    #[serde(default)]
    pub first: Option<super::drawing_revision::RowSet>,
}

/// What `drawing.table.edit` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct EditParams {
    pub table: TableIdParam,
    pub set: TableSet,
}

/// What `drawing.table.delete` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DeleteParams {
    pub table: TableIdParam,
}

/// A table on a sheet.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TableResult {
    pub table: String,
    pub sheet: String,
    /// The record, as the drawing saves it.
    pub record: Value,
    /// Its view's item numbers couldn't be saved, so they can still move, and why; an override just
    /// given that names no row.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// What `drawing.table.delete` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DeleteResult {
    pub table: String,
    /// The balloons that named it, which name no list now.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub balloons: Vec<String>,
}

/// What `drawing.table.inspect` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct InspectParams {
    pub table: TableIdParam,
}

/// One row of a table placed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InspectRow {
    /// What an override names it by.
    pub key: String,
    /// `[x0, y0, x1, y1]` on the sheet.
    pub rect_mm: [f64; 4],
    /// How many balloons point at it: a parts list's only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub balloons: Option<usize>,
}

/// One cell an override shows in place of its value.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InspectOverride {
    pub row: String,
    pub column: String,
    pub text: String,
    pub replaced: String,
}

/// One cell whose text doesn't fit its column.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InspectWarning {
    /// Its row's key; none in the heading.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row: Option<String>,
    pub column: String,
    /// `width`: a word wider than the column; `height`: more lines than the row holds; `chars`: more
    /// characters than the fit allows.
    pub warning: &'static str,
}

/// What `drawing.table.inspect` returns: where a table sits and what it shows, or why it can't draw.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InspectResult {
    pub table: String,
    pub sheet: String,
    /// `ok`, or `failed` with why.
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// `[x0, y0, x1, y1]` on the sheet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outline_mm: Option<[f64; 4]>,
    /// The rows it shows, in their order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rows: Vec<InspectRow>,
    /// The rows it lists before its filter.
    pub listed: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<InspectOverride>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<InspectWarning>,
}

/// What `drawing.parts_list.renumber` takes: the list, and the renumber as `assembly.bom.renumber`
/// takes it, but in item-number order unless `order` says otherwise.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct RenumberParams {
    /// The parts list. Default: `sheet`'s only one, else the drawing's only one.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    pub table: Option<TableIdParam>,
    /// The sheet, by id or name, whose only parts list is meant.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    pub sheet: Option<String>,
    /// The first number, 1 to 999999 (default 1).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u32")]
    pub start: Option<Value>,
    /// The step between numbers, 1 to 999999 (default 1).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u32")]
    pub step: Option<Value>,
    /// `item` (the order the list shows, closing the gaps; the default) or `list` (by part number).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub order: Option<Value>,
}

/// What `drawing.parts_list.renumber` returns: the list's view as `assembly.bom` lists it, renumbered.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RenumberResult {
    /// The parts list renumbered.
    pub table: String,
    /// The component it lists, by id (0: the design).
    pub component: u64,
    /// `flat`, `top` or `all`.
    pub levels: String,
    /// Whether the view's item numbers are saved.
    pub numbered: bool,
    /// The rows in item-number order; in all levels each is followed by the rows under it.
    #[schemars(with = "Vec<super::bom::BomRow>")]
    pub rows: Vec<Value>,
    pub total_occurrences: u64,
}
