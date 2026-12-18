//! Contracts and replies for the weld symbol commands in `cmd/drawing_weld.rs` (#33763).

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use solidcraft_feature_weld::symbol_drawing::{Convention, Weld};

use super::drawing_dimension::{EdgeParam, FaceParam};
use super::drawing_view::ViewIdParam;
use super::weld::SymbolSchema;

/// A weld annotation's id, in lowercase Crockford base32.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeldId(pub u64);

impl<'de> Deserialize<'de> for WeldId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) => solidcraft_doc::ids::decode(&s).map(WeldId).ok_or_else(|| D::Error::custom("must be a weld annotation id")),
            _ => Err(D::Error::custom("must be a weld annotation id")),
        }
    }
}

impl JsonSchema for WeldId {
    fn schema_name() -> Cow<'static, str> {
        "DrawingWeldAnnotationId".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "weld annotation id, in lowercase Crockford base32", "type": "string", "pattern": "^[0-9a-hjkmnp-tv-z]{13}$"})
    }
}

/// What a weld symbol points at: `{edge: pick}` a model edge of the view (a face seen edge-on
/// shows as one), or `{face: {face: pick, end: [x, y]}}` a curved face by its outline with the
/// leader's end on paper from the view's centre. Dimensions are not accepted.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum WeldControlsParam {
    Edge(EdgeParam),
    Face { face: FaceParam, end: [f64; 2] },
}

/// Page position of the identification (dashed) line in ISO system A.
#[derive(JsonSchema)]
#[schemars(rename_all = "snake_case")]
pub enum IdentificationLineSchema {
    Above,
    Below,
}

/// Drawing convention for a weld symbol: ISO 2553 system A (`iso2553_2019_a`), ISO 2553 system B
/// (`iso2553_2019_b`), or AWS A2.4 (`aws_a2_4_2020`).
#[derive(JsonSchema)]
#[schemars(deny_unknown_fields)]
pub enum ConventionSchema {
    #[schemars(rename = "iso2553_2019_a")]
    Iso2553_2019A { identification: IdentificationLineSchema },
    #[schemars(rename = "iso2553_2019_b")]
    Iso2553_2019B,
    #[schemars(rename = "aws_a2_4_2020")]
    AwsA2_4_2020,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldAddParams {
    pub view: ViewIdParam,
    pub controls: WeldControlsParam,
    /// The symbol's elbow, in millimetres of paper from the view's centre.
    pub at: [f64; 2],
    #[schemars(with = "SymbolSchema")]
    pub weld: Weld,
    /// Drawing convention; defaults from the drawing's standard and units (`aws_a2_4_2020` for
    /// ASME or inch/foot drawings, otherwise `{"iso2553_2019_a": {"identification": "below"}}`).
    #[serde(default)]
    #[schemars(with = "Option<ConventionSchema>")]
    pub convention: Option<Convention>,
    /// Check and answer without adding.
    #[serde(default)]
    pub dry_run: bool,
}

/// A weld annotation's changes: each given field replaces the saved one.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldSet {
    pub controls: Option<WeldControlsParam>,
    pub at: Option<[f64; 2]>,
    #[schemars(with = "Option<SymbolSchema>")]
    pub weld: Option<Weld>,
    #[schemars(with = "Option<ConventionSchema>")]
    pub convention: Option<Convention>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldEditParams {
    pub weld: WeldId,
    pub set: WeldSet,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldParams {
    pub weld: WeldId,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldResult {
    pub weld: String,
    pub view: String,
    pub record: Value,
    /// Semantic summary of the weld symbol, when valid.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Its reference's status: ok, lost, ambiguous, suppressed or failed.
    pub status: String,
    /// Why it needs attention, each in a sentence: its reference or a refused symbol.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attention: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ChangeResult {
    /// The weld annotation changed or removed.
    pub id: String,
    pub changed: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
}
