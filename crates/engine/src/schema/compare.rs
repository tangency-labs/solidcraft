//! Contract and result types for `inspect.compare` in `cmd/compare.rs` (#10994).

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use super::check::whole;
use super::compare_map::{CompareMap, DistanceMap};
use super::types::Point3;

/// Compare two bodies laid over each other, in world placement: measure both, sample each
/// surface's distance to the other, and find, measure and (with `color`) colour the places where
/// only one of them has material. It works from the two surfaces, without a boolean of the
/// bodies, so near-identical bodies compare too.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct CompareParams {
    /// The first body, by name. Give both `a` and `b`, or neither: then the two selected bodies,
    /// or the design's only two.
    #[serde(default, deserialize_with = "body_name")]
    pub a: Option<String>,
    /// The second body, by name.
    #[serde(default, deserialize_with = "body_name")]
    pub b: Option<String>,
    /// Surfaces closer than this agree, in mm: 0.001 to 10 (default 0.01).
    #[serde(default, deserialize_with = "tolerance")]
    #[schemars(schema_with = "tolerance_schema")]
    pub tolerance: Option<f64>,
    /// The largest piece of a face sampled as one point, in mm: 0.01 to 1000 (default 0.5),
    /// coarser for a body that would need more than `max_points` samples.
    #[serde(default, deserialize_with = "spacing")]
    #[schemars(schema_with = "spacing_schema")]
    pub spacing: Option<f64>,
    /// The most samples per body: 10 000 to 50 million (default 8 million).
    #[serde(default, deserialize_with = "max_points")]
    #[schemars(schema_with = "max_points_schema")]
    pub max_points: Option<f64>,
    /// The most regions measured: 1 to 1000 (default 50); more are counted in `unlisted_regions`.
    #[serde(default, deserialize_with = "max_regions")]
    #[schemars(schema_with = "max_regions_schema")]
    pub max_regions: Option<f64>,
    #[serde(default)]
    pub align: Option<CompareAlign>,
    #[serde(default)]
    pub color: Option<CompareColor>,
    /// Measure each region's volume, centre and box exactly, on the cuts a − b and b − a (default
    /// true). false skips the cuts: the regions and deviations, found from the surfaces, are given
    /// and the regions' volumes are not measured. Each cut is stopped after 30 s or at its work
    /// budget, for bodies whose surfaces lie almost on each other.
    #[serde(default, deserialize_with = "measure_regions")]
    pub measure_regions: Option<bool>,
    #[serde(default)]
    pub map: Option<CompareMap>,
    /// true turns the colours of `map` off and compares nothing (default false).
    #[serde(default, deserialize_with = "clear")]
    pub clear: Option<bool>,
}

/// The handler's message for a `clear` that is not a boolean.
pub(crate) const CLEAR_MESSAGE: &str = "`clear` must be true or false";

/// `clear`, as [`measure_regions`] reads its own.
fn clear<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(b)),
        _ => Err(D::Error::custom(whole(CLEAR_MESSAGE))),
    }
}

/// The handler's message for a `measure_regions` that is not a boolean.
pub(crate) const MEASURE_REGIONS_MESSAGE: &str = "`measure_regions` must be true or false";

/// `measure_regions`, with the handler's message for anything but a boolean; `null` is none.
fn measure_regions<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(b)),
        _ => Err(D::Error::custom(whole(MEASURE_REGIONS_MESSAGE))),
    }
}

/// A body name, with the handler's message for anything else; `null` is none.
fn body_name<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s)),
        _ => Err(D::Error::custom("must be a body name")),
    }
}

/// A number in `lo..=hi` with the handler's message, `null` none, for each ranged key.
macro_rules! ranged {
    ($read:ident, $schema:ident, $lo:literal, $hi:literal) => {
        fn $read<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
            match Value::deserialize(d)? {
                Value::Null => Ok(None),
                v => v
                    .as_f64()
                    .filter(|x| x.is_finite() && ($lo..=$hi).contains(x))
                    .map(Some)
                    .ok_or_else(|| D::Error::custom(format!("must be a number from {} to {}", $lo, $hi))),
            }
        }

        fn $schema(_: &mut SchemaGenerator) -> Schema {
            json_schema!({"type": ["number", "null"], "minimum": $lo, "maximum": $hi})
        }
    };
}

ranged!(tolerance, tolerance_schema, 0.001, 10.0);
ranged!(spacing, spacing_schema, 0.01, 1000.0);
ranged!(max_points, max_points_schema, 1e4, 5e7);
ranged!(max_regions, max_regions_schema, 1.0, 1000.0);

const ALIGN_SHAPE: &str = "`align` must be {points_a, points_b}: three points on each body, [x, y, z] in mm";
const ALIGN_AUTO: &str = "`align: \"auto\"` is not available yet: give {points_a, points_b}, three points on each body";

/// Three points on each body, in world coordinates in mm, the first of one belonging to the first of the
/// other and so on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AlignPoints {
    pub points_a: [[f64; 3]; 3],
    pub points_b: [[f64; 3]; 3],
}

impl AlignPoints {
    /// The points in an `align` parameter: `None` where it asks for no alignment. The error is the
    /// message for the parameter.
    pub(crate) fn read(v: Option<&Value>) -> Result<Option<AlignPoints>, String> {
        let o = match v {
            None | Some(Value::Null) => return Ok(None),
            Some(Value::String(s)) if s == "auto" => return Err(ALIGN_AUTO.into()),
            Some(Value::Object(o)) if o.keys().all(|k| k == "points_a" || k == "points_b") => o,
            Some(_) => return Err(ALIGN_SHAPE.into()),
        };
        let points = |key: &str| {
            let given = o.get(key).and_then(Value::as_array).map(Vec::as_slice);
            let Some([p, q, r]) = given else {
                let count = given.map(|g| format!(" (got {})", g.len())).unwrap_or_default();
                return Err(format!("`align.{key}` must be three points [x, y, z] in mm{count}"));
            };
            let point = |v: &Value| {
                crate::params::vec3(v)
                    .map(<[f64; 3]>::from)
                    .ok_or_else(|| format!("`align.{key}`: each point must be [x, y, z] of numbers in mm, each below 1e9 in size"))
            };
            Ok([point(p)?, point(q)?, point(r)?])
        };
        Ok(Some(AlignPoints { points_a: points("points_a")?, points_b: points("points_b")? }))
    }
}

/// `inspect.compare`'s `align`: the points of the two bodies that belong together.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompareAlign(pub Option<AlignPoints>);

impl<'de> Deserialize<'de> for CompareAlign {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        AlignPoints::read(Some(&v)).map(CompareAlign).map_err(|message| D::Error::custom(whole(message)))
    }
}

impl JsonSchema for CompareAlign {
    fn schema_name() -> Cow<'static, str> {
        "CompareAlign".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let mut points = |of: &str| {
            json_schema!({
                "description": format!("Three points on {of}, not on one line, in world coordinates in mm."),
                "type": "array", "items": generator.subschema_for::<Point3>(), "minItems": 3, "maxItems": 3
            })
        };
        let (points_a, points_b) = (points("`a`"), points("`b`"));
        json_schema!({
            "description": "Compare a copy of `b` lined up with `a`: the same part somewhere else, turned or not. The three points `points_b` go onto `points_a` in their order: the first onto the first, the second onto the line through the first two, the third into their plane. Neither body moves and there is no undo step. The copy is only turned and moved, never mirrored. Everything the reply says of `b` is then of the lined-up copy, and `alignment` says how it was moved. Not together with `map`. Default: the bodies as they are placed.",
            "type": "object",
            "properties": {"points_a": points_a, "points_b": points_b},
            "required": ["points_a", "points_b"],
            "additionalProperties": false
        })
    }
}

/// Colour the faces that hold a region: `true` for red where only `a` has material and green
/// where only `b` has, or `{only_in_a?, only_in_b?}` to choose either colour (`"#rrggbb"` or
/// `[r, g, b]`, 0 to 255). `false` colours nothing. One undo step.
#[derive(Clone, Debug, PartialEq)]
pub struct CompareColor(pub Value);

impl<'de> Deserialize<'de> for CompareColor {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        match &v {
            Value::Bool(_) => {}
            Value::Object(o) => {
                if o.keys().any(|k| k != "only_in_a" && k != "only_in_b") {
                    return Err(D::Error::custom("must be true or {only_in_a, only_in_b}"));
                }
                for k in ["only_in_a", "only_in_b"] {
                    if o.get(k).is_some_and(|c| !c.is_null() && crate::cmd::color_param(c).is_none()) {
                        return Err(D::Error::custom(whole(format!("`color.{k}` must be \"#rrggbb\" or [r, g, b] with values 0–255"))));
                    }
                }
            }
            _ => return Err(D::Error::custom("must be true or {only_in_a, only_in_b}")),
        }
        Ok(CompareColor(v))
    }
}

impl JsonSchema for CompareColor {
    fn schema_name() -> Cow<'static, str> {
        "CompareColor".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let color = || {
            serde_json::json!({
                "anyOf": [
                    {"description": "\"#rrggbb\": six hex digits, the # optional.", "type": "string", "pattern": "^\\s*#?[0-9a-fA-F]{6}\\s*$"},
                    {"type": "array", "items": {"type": "number", "minimum": 0, "maximum": 255}, "minItems": 3, "maxItems": 3},
                    {"type": "null"}
                ]
            })
        };
        json_schema!({
            "description": "Colour the faces that hold a region: true for red where only `a` has material and green where only `b` has, or {only_in_a?, only_in_b?} to choose either colour (\"#rrggbb\" or [r, g, b], 0 to 255). false colours nothing.",
            "anyOf": [
                {"type": "boolean"},
                {"type": "object", "properties": {"only_in_a": color(), "only_in_b": color()}, "additionalProperties": false}
            ]
        })
    }
}

/// What `inspect.compare` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Comparison {
    /// `a`'s measures, as `inspect.measure` gives a body's.
    pub a: Map<String, Value>,
    /// `b`'s measures, as `inspect.measure` gives a body's; with `align`, of the copy lined up.
    pub b: Map<String, Value>,
    /// `b` less `a`.
    pub difference: Difference,
    /// The tolerance used (mm).
    pub tolerance_mm: f64,
    /// How far each surface is from the other.
    pub deviation: Deviations,
    /// Whether no region differs by more than the tolerance.
    pub identical: bool,
    /// The comparison in a sentence.
    pub verdict: String,
    /// With `align`: how the copy of `b` that was compared was moved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alignment: Option<Alignment>,
    /// The regions where only one body has material, largest first.
    pub regions: Vec<Region>,
    /// The regions with material only in `a`, and their volume together.
    pub only_in_a: SideTotal,
    /// The regions with material only in `b`, and their volume together.
    pub only_in_b: SideTotal,
    /// Regions beyond `max_regions`, counted but not measured.
    pub unlisted_regions: usize,
    /// What makes the comparison less certain: a body with faces that don't mesh (the comparison
    /// reads its surface without them), a cut that couldn't be made or was stopped (after 30 s or
    /// at its work budget), a body that encloses no volume, points of `align` that do not match.
    pub warnings: Vec<String>,
    /// How the surfaces were sampled.
    pub sampling: Sampling,
    /// With `color`: how many faces were coloured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colored_faces: Option<usize>,
    /// With `map`: the distance from `a`'s surface to `b`, as the view colours it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub map: Option<DistanceMap>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// How `b`'s copy was moved onto `a`: turned about its first point, then moved. `b` itself stays
/// where it is.
#[derive(Clone, Copy, Debug, Serialize, JsonSchema)]
pub struct Alignment {
    pub method: AlignMethod,
    /// How far its first point moved (mm).
    pub translation: [f64; 3],
    /// How far it was turned, 0 to 180.
    pub angle_deg: f64,
    /// How far the second or the third point still is from the one it belongs to, whichever is
    /// further (mm): 0 when the points are as far apart on both bodies.
    pub point_error_mm: f64,
}

/// How an alignment was found.
#[derive(Clone, Copy, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AlignMethod {
    /// From three points on each body.
    ThreePoints,
}

/// `b` less `a`; `null` where either has no such measure.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Difference {
    pub volume_mm3: Option<f64>,
    /// The volume difference as a share of `a`'s (%).
    pub volume_percent: Option<f64>,
    pub area_mm2: Option<f64>,
    pub center_of_mass: Option<[f64; 3]>,
    pub center_of_mass_distance_mm: Option<f64>,
    pub bbox_min: Option<[f64; 3]>,
    pub bbox_max: Option<[f64; 3]>,
}

/// How far each surface is from the other.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Deviations {
    /// From `a`'s surface to `b`'s.
    pub a_to_b: Deviation,
    /// From `b`'s surface to `a`'s.
    pub b_to_a: Deviation,
    /// The larger of the two maxima (mm).
    pub max_mm: f64,
}

/// One surface's distance to the other, over its samples.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Deviation {
    pub max_mm: f64,
    pub mean_mm: f64,
    /// Where the largest is.
    pub at: [f64; 3],
    /// The area further than the tolerance (mm²).
    pub area_beyond_mm2: f64,
    /// The area sampled (mm²).
    pub area_mm2: f64,
    /// How many samples.
    pub points: usize,
}

/// Which body alone has a region's material.
#[derive(Clone, Copy, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CompareSide {
    OnlyInA,
    OnlyInB,
}

/// A region where only one body has material.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Region {
    /// Its number, from 1, largest first.
    pub index: usize,
    pub side: CompareSide,
    /// The body that has the material.
    pub material_of: String,
    /// Its volume (mm³), measured exactly on the pieces of the cut on its side (a − b or b − a)
    /// that lie there, or estimated by sampling (`measured_by: "sampled"`) if that cut failed,
    /// ran past its work budget, or timed out; `null` when it isn't measured.
    pub volume_mm3: Option<f64>,
    /// `boolean` when measured on the cut, `sampled` when estimated from mesh line sampling after
    /// a cut failure/limit, else `not measured`.
    pub measured_by: MeasuredBy,
    /// Why it isn't measured (the cut was cancelled or wasn't asked for; a body encloses no volume;
    /// no piece fell here; or sampling found no volume after a cut failure); `null` when it is.
    pub not_measured: Option<String>,
    /// Its surface on both bodies (mm²).
    pub area_mm2: f64,
    pub area_a_mm2: f64,
    pub area_b_mm2: f64,
    /// How far the surfaces are apart there at most (mm).
    pub max_deviation_mm: f64,
    /// Where that is.
    pub at: [f64; 3],
    /// Its centre of volume, measured or sampled with the volume; `null` when it isn't measured.
    pub center: Option<[f64; 3]>,
    /// The measured pieces' box, or the box the region was found in when it isn't measured.
    pub bbox: Bounds,
    /// The faces of `a` it lies on, by index, as `model.faces` lists them.
    pub faces_a: Vec<u32>,
    /// The faces of `b` it lies on.
    pub faces_b: Vec<u32>,
    /// The lines through it the surfaces were sampled along.
    pub resolution: Resolution,
}

/// How a region was measured.
#[derive(Clone, Copy, Debug, Serialize, JsonSchema)]
pub enum MeasuredBy {
    /// Exactly, on the pieces of the cut that lie there.
    #[serde(rename = "boolean")]
    Boolean,
    /// Estimated from line sampling through the region's box (when the exact cut failed, ran past
    /// its work budget, or timed out).
    #[serde(rename = "sampled")]
    Sampled,
    /// Not at all: see `not_measured`.
    #[serde(rename = "not measured")]
    NotMeasured,
}

/// A box, by its corners.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Bounds {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

/// The lines through a region the surfaces were sampled along.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Resolution {
    /// The axis they run along: `X`, `Y` or `Z`.
    pub along: String,
    /// Their spacing across the other two axes (mm).
    pub line_spacing_mm: [f64; 2],
    pub lines: usize,
    /// Lines that crossed a gap in a surface and were left out.
    pub skipped_lines: usize,
}

/// The regions on one side, and their volume together.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SideTotal {
    pub regions: usize,
    /// Their volume together (mm³); `null` when one of them isn't measured.
    pub volume_mm3: Option<f64>,
}

/// How the surfaces were sampled.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Sampling {
    /// The sample spacing used (mm).
    pub spacing_mm: f64,
    /// How closely the meshes follow the surfaces (mm): a quarter of the tolerance.
    pub chord_mm: f64,
    pub triangles_a: usize,
    pub triangles_b: usize,
}
