//! Two curves in place of two bodies in `inspect.compare` (#40207): how `a` and `b` name them, and
//! what the reply says of the distance between them.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use solidcraft_kernel::api::record::Vec3;

use super::types::{Point3, SketchRef};

const SHAPE: &str = "must be a body name, an edge as {edge: [x, y, z], body?} or a sketch curve as {sketch, curve}";

/// `inspect.compare`'s `a` or `b`.
#[derive(Clone, Debug, PartialEq)]
pub enum CompareItem {
    /// A body, by name.
    Body(String),
    /// The edge nearest a point, of any body or of `body`.
    Edge { at: Vec3, body: Option<String> },
    /// A curve of a sketch, the sketch by its id or name.
    SketchCurve { sketch: String, curve: String },
}

impl CompareItem {
    /// What an `a` or `b` parameter names: `None` where it is left out. The error is the message
    /// for the parameter, after its name.
    pub(crate) fn read(v: Option<&Value>) -> Result<Option<CompareItem>, &'static str> {
        let o = match v {
            None | Some(Value::Null) => return Ok(None),
            Some(Value::String(name)) => return Ok(Some(CompareItem::Body(name.clone()))),
            Some(Value::Object(o)) => o,
            Some(_) => return Err(SHAPE),
        };
        let only = |keys: [&str; 2]| o.keys().all(|k| keys.contains(&k.as_str()));
        if let Some(at) = o.get("edge").filter(|_| only(["edge", "body"])) {
            let body = match o.get("body") {
                None | Some(Value::Null) => None,
                Some(body) => Some(body.as_str().ok_or(SHAPE)?.to_owned()),
            };
            return Ok(Some(CompareItem::Edge { at: crate::params::vec3(at).ok_or(SHAPE)?, body }));
        }
        let sketch = crate::cmd::sketch_key(o.get("sketch")).filter(|_| only(["sketch", "curve"])).ok_or(SHAPE)?;
        let curve = o.get("curve").and_then(Value::as_str).ok_or(SHAPE)?.to_owned();
        Ok(Some(CompareItem::SketchCurve { sketch, curve }))
    }
}

impl<'de> Deserialize<'de> for CompareItem {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        CompareItem::read(Some(&Value::deserialize(d)?)).map_err(D::Error::custom)?.ok_or_else(|| D::Error::custom(SHAPE))
    }
}

impl JsonSchema for CompareItem {
    fn schema_name() -> Cow<'static, str> {
        "CompareItem".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        let sketch = generator.subschema_for::<SketchRef>();
        json_schema!({
            "description": "What to compare: a body by name, the edge nearest a point (mm) of any body or of `body`, or a curve of a sketch by its id. Two bodies, or two curves: edges and sketch curves in any mix.",
            "anyOf": [
                {"type": "string"},
                {"type": "object", "properties": {"edge": point, "body": {"type": ["string", "null"]}}, "required": ["edge"], "additionalProperties": false},
                {"type": "object", "properties": {"sketch": sketch, "curve": {"type": "string"}}, "required": ["sketch", "curve"], "additionalProperties": false}
            ]
        })
    }
}

/// What was compared, in the form `a` and `b` take.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Compared {
    /// A body, by name.
    Body(String),
    /// The edge of `body` at a point (mm).
    Edge { edge: [f64; 3], body: String },
    /// Curve `curve` of the sketch with the id `sketch`.
    SketchCurve { sketch: u64, curve: String },
}

/// The reply for two curves.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CurvesReply {
    pub curves: CurveDistances,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// The distance from curve `a` to curve `b`, all along `a`. A curve in space has no side, so no
/// distance has a sign.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct CurveDistances {
    /// The curve measured from, which `map` colours.
    pub a: Compared,
    /// The curve measured to.
    pub b: Compared,
    /// With `map`, the distances the colours run between (mm); `null` without it, and while they
    /// are fitted to a measurement still under way.
    pub range_mm: Option<[f64; 2]>,
    /// The `within_mm` asked for; `null` for none.
    pub within_mm: Option<f64>,
    /// In the desktop app, true while the measuring goes on beside the window: the view colours
    /// `a` once it is done; run the command again for the numbers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub measuring: bool,
    /// The numbers; `null` while measuring.
    pub measured: Option<MeasuredCurves>,
}

/// The numbers of two curves compared, measured on the exact curves.
#[derive(Clone, Debug, Default, PartialEq, Serialize, JsonSchema)]
pub struct MeasuredCurves {
    /// The largest distance; `null` when nothing of `a` is compared.
    pub largest: Option<LargestApart>,
    /// The mean distance by length, over the length compared (mm); `null` when nothing is.
    pub mean_mm: Option<f64>,
    /// The length of `a` compared (mm).
    pub compared_length_mm: f64,
    /// The length of `a` with nothing of `b` opposite it (mm): past an end of `b` by more than
    /// `tolerance`, or further than `within_mm`. It is grey, and counts in no distance.
    pub not_compared_length_mm: f64,
    /// At how many points of `a` the distance was measured.
    pub points: usize,
    /// How far apart they are at most (mm): `spacing`, or finer or coarser to keep to between 64
    /// and 10 000 steps along the curve.
    pub spacing_mm: f64,
}

/// The largest distance between two curves.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct LargestApart {
    /// The distance (mm).
    pub distance_mm: f64,
    /// The point of `a` it is at (mm).
    pub at: [f64; 3],
    /// The point of `b` nearest to it.
    pub closest: [f64; 3],
}
