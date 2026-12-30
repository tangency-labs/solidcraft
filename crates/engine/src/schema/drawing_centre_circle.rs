//! Command contracts for pitch circles: a centre line circle through several holes.

use super::drawing_dimension::{CandidateResult, EdgeParam};
use super::drawing_view::ViewIdParam;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CircleId(pub u64);

impl<'de> Deserialize<'de> for CircleId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) => solidcraft_doc::ids::decode(&s).map(CircleId).ok_or_else(|| D::Error::custom("must be a centre circle id")),
            _ => Err(D::Error::custom("must be a centre circle id")),
        }
    }
}

impl JsonSchema for CircleId {
    fn schema_name() -> Cow<'static, str> {
        "DrawingCentreCircleId".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "Centre circle id, in lowercase Crockford base32", "type": "string", "pattern": "^[0-9a-hjkmnp-tv-z]{13}$"})
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct AddParams {
    /// An existing view id (priority), saved Browser name, printed label text, or structural label in the open drawing; text is trimmed, case-sensitive, and must identify exactly one view across all forms.
    pub view: ViewIdParam,
    /// Each hole's circular rim edge: three or more for a pitch circle, one or more for the
    /// centre marks the holes make.
    pub holes: Vec<EdgeParam>,
    pub overshoot_mm: f64,
    /// Start a pitch circle's radial centre lines at the circle's centre, out through each hole,
    /// instead of drawing them across the holes alone. One or two holes make no such lines.
    #[serde(default)]
    pub from_centre: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct CircleParams {
    pub circle: CircleId,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct EditParams {
    pub circle: CircleId,
    /// Left out: as it is.
    #[serde(default)]
    pub overshoot_mm: Option<f64>,
    /// Whether the radial lines start at the circle's centre. Left out: as it is.
    #[serde(default)]
    pub from_centre: Option<bool>,
}

/// A hole the circle goes through: its centre in the design frame and its radius.
#[derive(Debug, Serialize, JsonSchema)]
pub struct HoleResult {
    pub centre: [f64; 3],
    pub radius_mm: f64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CircleResult {
    pub circle: String,
    pub view: String,
    pub record: Value,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub centre: Option<[f64; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius_mm: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub holes: Vec<HoleResult>,
    pub exact: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<CandidateResult>,
    /// Why its view no longer draws a referenced part, when changed after the annotation was added.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `drawing.center_marks.from_holes` made from the picked holes, and the new records' ids.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MadeResult {
    /// `mark` for one hole, `line` for two (a mark on each and a centre line), `circle` for more.
    pub made: String,
    pub marks: Vec<String>,
    pub lines: Vec<String>,
    pub circles: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ChangeResult {
    pub circle: String,
    pub changed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
