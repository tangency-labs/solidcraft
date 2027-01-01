//! The contracts and replies of `weld.part.place`, `weld.part.edit` and `weld.part.library`.
use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::types::{Direction3, Point3};

/// Parts in a row.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WeldPartRow {
    /// How many parts.
    #[schemars(range(min = 1, max = 1000))]
    pub count: u32,
    /// From one to the next, mm.
    pub pitch: f64,
    /// The way the row runs, laid into the face (default: the face's longest straight edge).
    #[serde(default)]
    pub along: Option<Direction3>,
}

/// Parts in rows and columns.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WeldPartGrid {
    /// How many parts along and across.
    pub count: [u32; 2],
    /// From one to the next along and across, mm.
    pub pitch: [f64; 2],
    /// The way the first count runs, laid into the face (default: the face's longest straight edge).
    #[serde(default)]
    pub along: Option<Direction3>,
}

/// Parts on a circle.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WeldPartCircle {
    /// How many parts, evenly spread.
    #[schemars(range(min = 1, max = 1000))]
    pub count: u32,
    /// The circle's diameter, mm.
    pub diameter: f64,
    /// Where the first part stands, degrees (default 0).
    #[serde(default)]
    pub start_deg: Option<f64>,
}

/// How several parts are set out from one place.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WeldPartLayout {
    /// One part at each place; on a change, back to that.
    Single,
    /// A row from the place.
    Row(WeldPartRow),
    /// A grid from the place, its first corner.
    Grid(WeldPartGrid),
    /// A circle about the place.
    Circle(WeldPartCircle),
}

/// Place a weld-on part with its weld. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WeldPartPlaceParams {
    /// The kind, as `weld.part.library` lists it.
    pub kind: String,
    /// The size, as `weld.part.library` lists it. Give this, `typed` or both.
    #[serde(default)]
    pub size: Option<String>,
    /// Dimensions in mm by the kind's keys: all of them, or with `size` those that differ.
    #[serde(default)]
    #[schemars(schema_with = "typed_schema")]
    pub typed: Option<BTreeMap<String, f64>>,
    /// The name of an inch or other thread, `1/4-20 UNC`: only with `typed` and without `size`.
    #[serde(default)]
    #[schemars(length(max = 32))]
    pub thread_name: Option<String>,
    /// The part's length, mm (default: the listed one nearest 2.5 diameters).
    #[serde(default)]
    pub length: Option<f64>,
    /// How its metric thread is made: cosmetic (noted on its face, the default) or modeled (cut into it, which takes seconds).
    #[serde(default)]
    pub thread: Option<String>,
    /// Points on flat faces, on sketch points or on the rims or walls of holes. Exactly one with `layout`.
    #[schemars(length(min = 1, max = 1000))]
    pub at: Vec<Point3>,
    /// Set several out from the one place.
    #[serde(default)]
    pub layout: Option<WeldPartLayout>,
    /// The welding process, ISO 4063 (default: the kind's first).
    #[serde(default)]
    pub process: Option<String>,
    /// One of the kind's `materials` (default: the first), a material of the design that is no wood, polymer or glass, or
    /// a name the design does not know: a material of that name is then made, as `material_like`.
    #[serde(default)]
    pub material: Option<String>,
    /// Which of the kind's `materials` a new one takes its density and look from (default: the first).
    #[serde(default)]
    pub material_like: Option<String>,
    /// Whether the weld shows its symbol (default: true).
    #[serde(default)]
    pub symbol: Option<bool>,
    /// true: each bare place on a flat face gets a point in the sketch on that face, one for all weld-on parts there, made where
    /// there is none, and the part follows it. A sketch's id or name: the points go into that one. Default: no sketch.
    #[serde(default)]
    #[schemars(schema_with = "sketch_schema")]
    pub sketch: Option<serde_json::Value>,
    /// The component's name (default: the part's).
    #[serde(default)]
    pub name: Option<String>,
}

/// Change a weld-on part; its weld follows and keeps its id and number. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WeldPartEditParams {
    /// The part's component, by id or name.
    #[schemars(schema_with = "component_schema")]
    pub component: serde_json::Value,
    /// Only these of its placements: they become a part of their own, with a weld of their own set as the old one, and the rest of
    /// the change is made to that part, whose component the reply gives (default, or all of them named: the part itself).
    #[serde(default)]
    #[schemars(length(min = 1, max = 1000))]
    pub occurrences: Option<Vec<u64>>,
    /// The new size.
    #[serde(default)]
    pub size: Option<String>,
    /// The new typed dimensions, mm.
    #[serde(default)]
    #[schemars(schema_with = "typed_schema")]
    pub typed: Option<BTreeMap<String, f64>>,
    /// The new name of an inch or other thread: only with `typed` and without `size`.
    #[serde(default)]
    #[schemars(length(max = 32))]
    pub thread_name: Option<String>,
    /// The new length, mm.
    #[serde(default)]
    pub length: Option<f64>,
    /// The thread cosmetic or modeled (default: as it is).
    #[serde(default)]
    pub thread: Option<String>,
    /// The new welding process, ISO 4063.
    #[serde(default)]
    pub process: Option<String>,
    /// The new material, as `weld.part.place` takes it.
    #[serde(default)]
    pub material: Option<String>,
    /// Which of the kind's `materials` a new one takes its density and look from (default: the first).
    #[serde(default)]
    pub material_like: Option<String>,
    /// Whether the weld shows its symbol (default: as it is).
    #[serde(default)]
    pub symbol: Option<bool>,
    /// The new layout; left out or null: as it is.
    #[serde(default)]
    pub layout: Option<WeldPartLayout>,
}

fn component_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"description": "The part's component, by id or name.", "type": ["number", "string"]})
}

/// Every key some kind has; whether the kind asked for has it is the command's check.
fn typed_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    let dims: serde_json::Map<String, serde_json::Value> = crate::cmd::weld_part_dimension_keys()
        .into_iter()
        .map(|key| (key.to_owned(), serde_json::json!({"type": "number", "format": "double"})))
        .collect();
    schemars::json_schema!({
        "description": "Dimensions in mm by the kind's keys, which `weld.part.library` lists: all of them, or with `size` those that differ.",
        "type": ["object", "null"],
        "properties": dims
    })
}

fn sketch_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({
        "description": "true: each bare place on a flat face gets a point in the sketch on that face, one for all weld-on parts there, made where there is none, and the part follows it. A sketch's id or name: the points go into that one. Default: no sketch.",
        "type": ["boolean", "number", "string", "null"]
    })
}

/// List the weld-on parts with their sizes, or one kind.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WeldPartLibraryParams {
    /// One kind by its id (default: all).
    #[serde(default)]
    pub kind: Option<String>,
}

/// A place without its part or its weld.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct WeldPartLeftOut {
    /// Which place, counted from 1 in the order asked for.
    pub place: usize,
    /// Why, in words.
    pub why: String,
}

/// What placing or changing a weld-on part made.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldPartPlaced {
    /// The part's component.
    pub component: u64,
    /// Its placements.
    pub occurrences: Vec<u64>,
    /// The joints that hold them.
    pub joints: Vec<u64>,
    /// The weld's id.
    pub weld: Option<u64>,
    /// The weld's number, W1, W2, etc.
    pub number: Option<String>,
    /// The places left out.
    pub left_out: Vec<WeldPartLeftOut>,
    /// What else there is to know.
    pub notes: Vec<String>,
    /// Parameter diagnostics in warn mode.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One size of a kind.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldPartSize {
    /// The size's name, `M8`.
    pub size: &'static str,
    /// Its dimensions by key, mm.
    pub dims: BTreeMap<String, f64>,
    /// The lengths it is listed in, mm.
    pub lengths: Vec<f64>,
    /// The length it gets when none is given, mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_length: Option<f64>,
}

/// One kind of weld-on part.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldPartKind {
    /// Its id, as `weld.part.place` takes it.
    pub id: &'static str,
    /// stud, nut, screw, earthing, pin, boss or plate.
    pub group: &'static str,
    /// stud, nut, screw, tab or pin.
    pub what: &'static str,
    /// The short name, as the tree shows it.
    pub name: &'static str,
    /// The name in full.
    pub label: &'static str,
    /// The standard; empty where there is none.
    pub standard: &'static str,
    /// Where the sizes were read.
    pub source: &'static str,
    /// The sizes are one maker's.
    pub one_maker: bool,
    /// The welding processes it allows, ISO 4063, the usual one first.
    pub processes: Vec<&'static str>,
    /// The metals it comes in, the usual one first.
    pub materials: Vec<&'static str>,
    /// The dimensions that can be typed.
    pub keys: Vec<&'static str>,
    /// The dimensions no source gives; `len`: its listed lengths.
    pub proposed: Vec<&'static str>,
    /// The listed sizes; none where every dimension is typed.
    pub sizes: Vec<WeldPartSize>,
}

/// What `weld.part.library` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldPartLibrary {
    /// The groups, in order.
    pub groups: Vec<&'static str>,
    /// The kinds, in the order the panel lists them.
    pub kinds: Vec<WeldPartKind>,
    /// Parameter diagnostics in warn mode.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
