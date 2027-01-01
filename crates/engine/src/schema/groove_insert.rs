//! Contract and reply types for `inspect.groove_insert` in `cmd/groove_insert.rs` (#45010).

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::types::{PatternAxis, Point3};
use crate::params;

/// Largest width, offset or setback checked (mm).
pub const MAX_SIZE: f64 = 10_000.0;

/// A length in mm that `$takes` holds for, as the handler reads it.
macro_rules! length_mm {
    ($read:ident, $schema:ident, $key:literal, $takes:expr, $range:literal, $json:tt) => {
        fn $read<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
            let takes: fn(f64) -> bool = $takes;
            Value::deserialize(d)?
                .as_f64()
                .and_then(params::finite)
                .filter(|x| takes(*x))
                .ok_or_else(|| D::Error::custom(concat!("`", $key, "` must be a length in mm ", $range)))
        }

        fn $schema(_: &mut SchemaGenerator) -> Schema {
            json_schema!($json)
        }
    };
}

length_mm!(insert_width, insert_width_schema, "insert_width", |x| x > 0.0 && x <= MAX_SIZE, "above 0 and at most 10000", {
    "type": "number", "exclusiveMinimum": 0, "maximum": MAX_SIZE
});
length_mm!(shank_width, shank_width_schema, "holder.shank_width", |x| x > 0.0 && x <= MAX_SIZE, "above 0 and at most 10000", {
    "type": "number", "exclusiveMinimum": 0, "maximum": MAX_SIZE
});
length_mm!(setback, setback_schema, "holder.setback", |x| (0.0..=MAX_SIZE).contains(&x), "from 0 to 10000", {
    "type": "number", "minimum": 0, "maximum": MAX_SIZE
});
length_mm!(offset, offset_schema, "offset", |x| x.abs() <= MAX_SIZE, "from -10000 to 10000", {
    "type": ["number", "null"], "minimum": -MAX_SIZE, "maximum": MAX_SIZE
});

/// The offset, `null` being none given.
fn given_offset<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    let given = Value::deserialize(d)?;
    if given.is_null() { Ok(None) } else { offset(given).map(Some).map_err(D::Error::custom) }
}

/// The holder behind the insert: its shank as a block in line with the insert.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Holder {
    /// The shank's size along the shaft's axis, in mm. Its middle is in line with the insert's.
    #[serde(deserialize_with = "shank_width")]
    #[schemars(schema_with = "shank_width_schema")]
    pub shank_width: f64,
    /// How far behind the insert's cutting edge the shank starts, in mm.
    #[serde(deserialize_with = "setback")]
    #[schemars(schema_with = "setback_schema")]
    pub setback: f64,
}

/// `inspect.groove_insert`: whether a square-ended grooving insert goes into a groove turned
/// into a shaft.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct GrooveInsertParams {
    /// A point on the groove's floor or on one of its two shoulders.
    pub groove: Point3,
    /// The insert's cutting width along the shaft's axis, in mm.
    #[serde(deserialize_with = "insert_width")]
    #[schemars(schema_with = "insert_width_schema")]
    pub insert_width: f64,
    /// The shaft's axis. Default: the axis the picked face is turned about.
    #[serde(default)]
    pub axis: Option<PatternAxis>,
    /// How far along the axis the insert's middle stands from the groove's, in mm. Default: 0,
    /// the insert in the middle of the groove.
    #[serde(default, deserialize_with = "given_offset")]
    #[schemars(schema_with = "offset_schema")]
    pub offset: Option<f64>,
    /// The holder. Without it, its clearance is not checked, and the reply says so.
    #[serde(default)]
    pub holder: Option<Holder>,
    /// The shaft's body, where bodies touch at the picked point. Default: the body there.
    #[serde(default)]
    pub body: Option<String>,
}

/// What a check of a tool against the shaft's material found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Clearance {
    /// Nothing in the way.
    Clear,
    /// Material in the way.
    Blocked,
    /// Not checked: `reason` says why.
    Unchecked,
}

/// How the insert's width compares with the groove's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WidthFit {
    /// Wider than the groove: it cuts a shoulder wherever it stands.
    Wider,
    /// As wide as the groove.
    Same,
    /// Narrower: it leaves material beside it unless it moves along the axis.
    Narrower,
}

/// `inspect.groove_insert`'s reply: the groove as it is on the solid and the insert in it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GrooveInsert {
    /// The shaft's body.
    pub body: String,
    /// The axis the shaft turns about: positions in this reply are along it.
    pub axis: ShaftAxis,
    /// The groove, measured.
    pub groove: GrooveMeasured,
    /// The insert at the groove's floor.
    pub insert: InsertResult,
    /// The holder with the insert at the floor, apart from the insert's own fit.
    pub holder: HolderResult,
}

/// The shaft's axis.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ShaftAxis {
    /// A point on it, in mm.
    pub origin: [f64; 3],
    /// A unit vector along it.
    pub direction: [f64; 3],
}

/// The groove between its two shoulders.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GrooveMeasured {
    /// From one shoulder to the other along the axis, in mm.
    pub width_mm: f64,
    /// From the higher shoulder's edge in to the floor, in mm. A chamfer or round that breaks
    /// the edge counts to the cylinder it ends at.
    pub radial_depth_mm: f64,
    /// The radius of the floor, in mm.
    pub root_radius_mm: f64,
    /// The middle of the groove on the axis, in mm.
    pub center: [f64; 3],
    /// The two shoulders, in order along the axis.
    pub shoulders: [Shoulder; 2],
}

/// A shoulder of the groove and the insert's room beside it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Shoulder {
    /// Its faces, by their index in the body.
    pub faces: Vec<usize>,
    /// A point on it, in mm.
    pub point: [f64; 3],
    /// Where its plane meets the axis, in mm.
    pub on_axis: [f64; 3],
    /// The radius it reaches out to, in mm.
    pub outer_radius_mm: f64,
    /// How far the round or chamfer at its root reaches along the floor, in mm: 0 for a sharp
    /// corner, and for one relieved below the floor.
    pub root_corner_mm: f64,
    /// The room between the insert's side and the shoulder, in mm: 0 where they meet, less than
    /// 0 for how far the insert cuts into the shoulder.
    pub clearance_mm: f64,
    /// The room between the insert's square corner and the round or chamfer at the root, in mm:
    /// less than 0 where the insert cuts into it.
    pub root_clearance_mm: f64,
    /// Whether the insert cuts into the shoulder or its root corner.
    pub conflict: bool,
}

/// The insert at the groove's floor.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InsertResult {
    /// Its cutting width, in mm.
    pub width_mm: f64,
    /// How far along the axis its middle stands from the groove's, in mm.
    pub offset_mm: f64,
    /// Its middle on the axis, in mm.
    pub center: [f64; 3],
    /// Its width against the groove's.
    pub width_fit: WidthFit,
    /// Where it stands. `clear`: it cuts neither a shoulder nor a root corner, and nothing stands
    /// over the floor on its way in.
    pub clearance: Clearance,
    /// How far it can move along the axis at the floor without cutting a shoulder or a root
    /// corner, in mm. An insert narrower than the groove has to move to cover the whole floor.
    pub travel_mm: f64,
    /// Over the whole of that way, where there is one. `clear`: nothing stands over any of the
    /// floor between the shoulders' corners, so the insert can cover all of it. `blocked`: material
    /// over the floor is in its way somewhere, though it may be clear where it stands.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub travel_clearance: Option<Clearance>,
    /// Where it clears the shoulders and is still blocked: the radius the material over the
    /// floor reaches out to, in mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub material_radius_mm: Option<f64>,
    /// Why it is unchecked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The holder's shank with the insert at the groove's floor, where the insert stands.
#[derive(Debug, Serialize, JsonSchema)]
pub struct HolderResult {
    /// `unchecked` without a holder.
    pub clearance: Clearance,
    /// The shank's size along the axis, in mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shank_width_mm: Option<f64>,
    /// How far behind the cutting edge it starts, in mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setback_mm: Option<f64>,
    /// The room between the shank's front and the material under it, in mm: less than 0 for how
    /// far short of the floor the insert stops.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clearance_mm: Option<f64>,
    /// How deep the insert gets into the groove before the shank meets the material, in mm: the
    /// whole depth when it doesn't, 0 when the insert doesn't get into the groove.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub depth_reached_mm: Option<f64>,
    /// Whether the shank clears the material wherever the insert can move at the floor
    /// (`insert.travel_mm`), where it can.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub travel_clearance: Option<Clearance>,
    /// The radius the shaft's material reaches out to under the shank, anywhere round the axis,
    /// in mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub material_radius_mm: Option<f64>,
    /// Why it is unchecked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}
