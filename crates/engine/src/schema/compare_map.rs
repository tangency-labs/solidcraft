//! The `map` option of `inspect.compare`: the settings it takes and what the reply says of it
//! (#40207).

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::check::whole;
use super::compare::Comparison;
use super::compare_curves::CurvesReply;

/// Distances and ranges a map takes stay under this (mm): far past any real part.
pub(crate) const MAX_MAP_MM: f64 = 1.0e6;

const SHAPE: &str = "`map` must be true or {range_mm, within_mm, only}";
const RANGE: &str = "`map.range_mm` must be [low, high] in mm, low less than high, each under a million";
const WITHIN: &str = "`map.within_mm` must be a number of mm above 0, under a million";
const ONLY: &str = "`map.only` must be true or false";

/// The settings of a map.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MapSettings {
    /// The distances the colours run between; none: fitted to what is measured.
    pub range_mm: Option<[f64; 2]>,
    /// The farthest `b` counts as opposite; none: at any distance.
    pub within_mm: Option<f64>,
    /// The map alone, without looking for the regions.
    pub only: bool,
}

impl MapSettings {
    /// The settings in a `map` parameter: `None` where it asks for no map. The error is the
    /// message for the parameter.
    pub(crate) fn read(v: Option<&Value>) -> Result<Option<MapSettings>, &'static str> {
        let o = match v {
            None | Some(Value::Null | Value::Bool(false)) => return Ok(None),
            Some(Value::Bool(true)) => return Ok(Some(MapSettings::default())),
            Some(Value::Object(o)) => o,
            Some(_) => return Err(SHAPE),
        };
        if o.keys().any(|k| !matches!(k.as_str(), "range_mm" | "within_mm" | "only")) {
            return Err(SHAPE);
        }
        let range_mm = match o.get("range_mm") {
            None | Some(Value::Null) => None,
            Some(v) => match v.as_array().map(Vec::as_slice) {
                Some([low, high]) => match (low.as_f64(), high.as_f64()) {
                    (Some(low), Some(high)) if low < high && low.abs() < MAX_MAP_MM && high.abs() < MAX_MAP_MM => Some([low, high]),
                    _ => return Err(RANGE),
                },
                _ => return Err(RANGE),
            },
        };
        let within_mm = match o.get("within_mm") {
            None | Some(Value::Null) => None,
            Some(v) => Some(v.as_f64().filter(|d| *d > 0.0 && *d < MAX_MAP_MM).ok_or(WITHIN)?),
        };
        let only = match o.get("only") {
            None | Some(Value::Null) => false,
            Some(v) => v.as_bool().ok_or(ONLY)?,
        };
        Ok(Some(MapSettings { range_mm, within_mm, only }))
    }
}

/// `inspect.compare`'s `map`: `true`, or its settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompareMap(pub Option<MapSettings>);

impl<'de> Deserialize<'de> for CompareMap {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        MapSettings::read(Some(&v)).map(CompareMap).map_err(|message| D::Error::custom(whole(message)))
    }
}

impl JsonSchema for CompareMap {
    fn schema_name() -> Cow<'static, str> {
        "CompareMap".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Colour `a` in the view by its distance to `b`, measured at points of `a`'s exact faces: plus on the side `b`'s normals point to (outside a solid), minus on the other. View only: no change to the design and no undo step. true, or the settings below; the reply's `map` has the numbers. clear turns the colours off. Of two curves, `a` is coloured along its length, without a sign.",
            "anyOf": [
                {"type": "boolean"},
                {"type": "object", "properties": {
                    "range_mm": {
                        "description": "The distances the colours run between, [low, high] in mm. Default: as far as the largest distance found, the same both ways, so that zero has the middle colour; for curves from 0 to the largest.",
                        "anyOf": [{"type": "array", "items": {"type": "number", "exclusiveMinimum": -MAX_MAP_MM, "exclusiveMaximum": MAX_MAP_MM}, "minItems": 2, "maxItems": 2}, {"type": "null"}]
                    },
                    "within_mm": {
                        "description": "A point of `a` further than this from `b` (mm) has nothing opposite it: it is grey, and counts as not compared. Default: at any distance.",
                        "anyOf": [{"type": "number", "exclusiveMinimum": 0, "exclusiveMaximum": MAX_MAP_MM}, {"type": "null"}]
                    },
                    "only": {
                        "description": "true: the map alone, without looking for the regions; the reply has `map` alone. Default false.",
                        "type": ["boolean", "null"]
                    }
                }, "additionalProperties": false}
            ]
        })
    }
}

/// What `inspect.compare` replies: the comparison, or with `map.only` or `clear` the map alone;
/// for two curves, the distance between them.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum CompareReply {
    Comparison(Box<Comparison>),
    Map(Box<MapReply>),
    Curves(Box<CurvesReply>),
}

/// The reply to `map.only` and to `clear`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MapReply {
    /// The map shown now; `null` once it is turned off.
    pub map: Option<DistanceMap>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// The distance from `a`'s surface to `b`, as the view colours it. The numbers are measured at
/// points of `a`'s exact faces, never on the triangles the colours are drawn on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, JsonSchema)]
pub struct DistanceMap {
    /// The body coloured, `a`.
    pub body: String,
    /// The body measured to, `b`. The view leaves it out while the colours are shown, as it lies
    /// on them.
    pub to: String,
    /// The distances the colours run between (mm); `null` while they are fitted to a measurement
    /// still under way.
    pub range_mm: Option<[f64; 2]>,
    /// The `within_mm` asked for; `null` for none.
    pub within_mm: Option<f64>,
    /// In the desktop app, true while the measuring goes on beside the window: the view colours
    /// `a` once it is done; run the command again for the numbers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub measuring: bool,
    /// The numbers; `null` while measuring.
    pub measured: Option<MeasuredMap>,
}

/// The numbers of a map.
#[derive(Clone, Debug, Default, PartialEq, Serialize, JsonSchema)]
pub struct MeasuredMap {
    /// The largest distance on the side `b`'s normals point to; `null` when no point is there.
    pub largest_positive: Option<LargestDistance>,
    /// The largest on the other side, a negative distance; `null` when no point is there.
    pub largest_negative: Option<LargestDistance>,
    /// The mean of the distances with their signs, by area, over the area compared (mm); `null`
    /// when none of `a` is.
    pub mean_mm: Option<f64>,
    /// The area of `a` compared (mm²).
    pub compared_area_mm2: f64,
    /// What of `a` has nothing of `b` opposite it.
    pub not_compared: NotCompared,
    /// The faces of `a` the kernel could take no points from, by index: left grey, in none of the
    /// areas.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unsampled_faces: Vec<usize>,
    /// How many points of `a` were measured.
    pub points: usize,
    /// How far apart they are on a face at most (mm): `spacing`, or coarser to keep to about
    /// 20 000 points.
    pub spacing_mm: f64,
}

/// The largest distance on one side of `b`.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct LargestDistance {
    /// The distance (mm), with its sign.
    pub distance_mm: f64,
    /// The point of `a` it is at (mm).
    pub at: [f64; 3],
    /// The point of `b` nearest to it.
    pub closest: [f64; 3],
    /// The face of `a` it is on, by index, as `model.faces` lists them.
    pub face: usize,
}

/// The part of `a` with nothing of `b` opposite it: past a free edge of a surface body `b` by
/// more than `tolerance`, or further than `within_mm`. It is grey, and counts in no distance.
#[derive(Clone, Debug, Default, PartialEq, Serialize, JsonSchema)]
pub struct NotCompared {
    /// Its area (mm²).
    pub area_mm2: f64,
    /// The faces of `a` it is on, by index.
    pub faces: Vec<usize>,
}
