//! Contracts and replies for the edge indication commands in `cmd/drawing_edge_indication.rs`
//! (#37705).

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use solidcraft_geom::edge_indication::Indication;

use super::drawing_dimension::EdgeParam;
use super::drawing_view::ViewIdParam;

/// An edge indication's id, in lowercase Crockford base32.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeIndicationId(pub u64);

impl<'de> Deserialize<'de> for EdgeIndicationId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let id = Value::deserialize(d)?;
        id.as_str().and_then(solidcraft_doc::ids::decode).map(EdgeIndicationId).ok_or_else(|| D::Error::custom("must be an edge indication id"))
    }
}

impl JsonSchema for EdgeIndicationId {
    fn schema_name() -> Cow<'static, str> {
        "DrawingEdgeIndicationId".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "edge indication id, in lowercase Crockford base32", "type": "string", "pattern": "^[0-9a-hjkmnp-tv-z]{13}$"})
    }
}

/// [`Indication`] as the schemas describe it: the geometry crate has no schemas of its own.
#[derive(JsonSchema)]
#[schemars(rename = "EdgeIndicationContent", deny_unknown_fields)]
pub struct IndicationSchema {
    pub limits: LimitsSchema,
    /// The way the burr or the undercut goes on paper; left out, either way.
    #[schemars(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<DirectionSchema>,
    /// It holds for every edge around the outline shown.
    #[schemars(default, skip_serializing_if = "std::ops::Not::not")]
    pub all_round: bool,
}

/// How far the edge may be from sharp.
#[derive(JsonSchema)]
#[schemars(rename = "EdgeIndicationLimits", rename_all = "snake_case", deny_unknown_fields)]
pub enum LimitsSchema {
    /// One limit, above 0 and at most 1000 mm: `plus`, a burr or passing up to it and nothing
    /// missing; `minus`, an undercut of up to it and nothing standing out; `either`, up to it both
    /// ways.
    One { sign: SignSchema, size_mm: f64 },
    /// An upper and a lower limit with their signs (above 0 stands out, below 0 is cut back),
    /// neither of them 0.
    Two { upper_mm: f64, lower_mm: f64 },
}

#[derive(JsonSchema)]
#[schemars(rename = "EdgeIndicationSign", rename_all = "snake_case")]
pub enum SignSchema {
    Plus,
    Minus,
    Either,
}

#[derive(JsonSchema)]
#[schemars(rename = "EdgeIndicationDirection", rename_all = "snake_case")]
pub enum DirectionSchema {
    Horizontal,
    Vertical,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct EdgeIndicationAddParams {
    pub view: ViewIdParam,
    /// The edge its leader ends on: one the view draws.
    pub edge: EdgeParam,
    /// Where on the edge the leader ends, as a part of its length from its start, 0 to 1 (default:
    /// the point of a straight edge nearest the symbol, a curved one's middle).
    #[serde(default)]
    pub along: Option<f64>,
    /// The corner of the symbol's two legs, in millimetres of paper from the view's centre.
    pub at: [f64; 2],
    #[schemars(with = "IndicationSchema")]
    pub indication: Indication,
    /// Check and answer without adding.
    #[serde(default)]
    pub dry_run: bool,
}

/// An edge indication's changes: each given field replaces the saved one.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct EdgeIndicationSet {
    /// Another edge of the view; its leader then ends where `along` says, or by default.
    pub edge: Option<EdgeParam>,
    pub along: Option<f64>,
    pub at: Option<[f64; 2]>,
    #[schemars(with = "Option<IndicationSchema>")]
    pub indication: Option<Indication>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct EdgeIndicationEditParams {
    pub edge_indication: EdgeIndicationId,
    pub set: EdgeIndicationSet,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct EdgeIndicationParams {
    pub edge_indication: EdgeIndicationId,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct EdgeIndicationResult {
    pub edge_indication: String,
    pub view: String,
    pub record: Value,
    /// What it asks for in words, its limits in millimetres.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Its edge's status: ok, lost, ambiguous, suppressed or failed.
    pub status: String,
    /// Why it needs attention, each in a sentence: its edge, or a limit the drawing can't write.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attention: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct EdgeIndicationChange {
    /// The edge indication changed or removed.
    pub id: String,
    pub changed: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
}
