//! Contracts and replies for the manual weld symbol commands in `cmd/drawing_manual_weld.rs`
//! (#33763). These are a drawing view's own weld symbols, for welds that aren't modelled: they hold
//! their [`Weld`] content, unlike a model weld's symbol (W50, #33890), which saves only its place.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use solidcraft_feature_weld::symbol_drawing::Weld;

use super::drawing_dimension::{EdgeParam, FaceParam};
use super::drawing_view::ViewIdParam;
use super::weld::SymbolSchema;

/// A weld annotation's id, in lowercase Crockford base32.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ManualWeldId(pub u64);

impl<'de> Deserialize<'de> for ManualWeldId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) => solidcraft_doc::ids::decode(&s).map(ManualWeldId).ok_or_else(|| D::Error::custom("must be a weld annotation id")),
            _ => Err(D::Error::custom("must be a weld annotation id")),
        }
    }
}

impl JsonSchema for ManualWeldId {
    fn schema_name() -> Cow<'static, str> {
        "DrawingManualWeldAnnotationId".into()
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
pub enum ManualWeldControlsParam {
    Edge(EdgeParam),
    Face { face: FaceParam, end: [f64; 2] },
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ManualWeldAddParams {
    pub view: ViewIdParam,
    pub controls: ManualWeldControlsParam,
    /// The symbol's elbow, in millimetres of paper from the view's centre.
    pub at: [f64; 2],
    #[schemars(with = "SymbolSchema")]
    pub weld: Weld,
    /// ISO 2553 system B (default false, system A): drawn only on an ISO-profile drawing — the
    /// drawing's drafting profile otherwise decides the convention (AWS A2.4 on `asme_y14_5`), and
    /// the choice is kept for when the profile is ISO again.
    #[serde(default)]
    pub system_b: Option<bool>,
    /// Check and answer without adding.
    #[serde(default)]
    pub dry_run: bool,
}

/// A weld annotation's changes: each given field replaces the saved one.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ManualWeldSet {
    pub controls: Option<ManualWeldControlsParam>,
    pub at: Option<[f64; 2]>,
    #[schemars(with = "Option<SymbolSchema>")]
    pub weld: Option<Weld>,
    pub system_b: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ManualWeldEditParams {
    pub weld: ManualWeldId,
    pub set: ManualWeldSet,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ManualWeldParams {
    pub weld: ManualWeldId,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ManualWeldResult {
    pub weld: String,
    pub view: String,
    pub record: Value,
    /// The convention the sheet draws it in now, from the drawing's drafting profile:
    /// `iso2553_2019_a`, `iso2553_2019_b` or `aws_a2_4_2020`.
    pub drawn_to: String,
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
    /// Why it needs attention (for example `system_b` saved under an `asme_y14_5` profile).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attention: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
}
