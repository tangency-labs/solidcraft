//! Contracts and result types for the commands in `cmd/drawing_weld.rs` (W50, #24180): a model
//! weld's symbol on a drawing view.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::drawing_view::ViewIdParam;

/// A weld symbol on a drawing, by its id.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeldSymbolIdParam(pub u64);

impl<'de> Deserialize<'de> for WeldSymbolIdParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) => solidcraft_doc::ids::decode(&s).map(WeldSymbolIdParam).ok_or_else(|| D::Error::custom("must be a weld symbol's id")),
            _ => Err(D::Error::custom("must be a weld symbol's id")),
        }
    }
}

impl JsonSchema for WeldSymbolIdParam {
    fn schema_name() -> Cow<'static, str> {
        "DrawingWeldSymbolId".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A weld symbol's id: 13 characters of lowercase Crockford base32.", "type": "string", "pattern": "^[0-9a-hjkmnp-tv-z]{13}$"})
    }
}

/// What `drawing.weld.add` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct AddParams {
    pub view: ViewIdParam,
    /// The weld it shows, by the identity `weld.create` returned.
    pub weld: u64,
    /// Its elbow, where its reference line starts, on paper in millimetres from the view's centre.
    pub at: [f64; 2],
    /// Where along the weld's joint its arrow lands, from 0 (the joint's start) to 1; left out, its
    /// middle.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64", range(min = 0.0, max = 1.0))]
    pub along: Option<f64>,
}

/// What `drawing.weld.edit` takes: the symbol, and what to change.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct EditParams {
    pub symbol: WeldSymbolIdParam,
    pub set: WeldSymbolSet,
}

/// What `drawing.weld.edit` changes, each only when given. The weld it shows stays: to show
/// another, add a new one.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldSymbolSet {
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "[f64; 2]")]
    pub at: Option<[f64; 2]>,
    /// Where along its joint its arrow lands (0 to 1), or `null` for the joint's middle.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<f64>")]
    pub along: Option<Option<f64>>,
}

/// What `drawing.weld.delete` and `drawing.weld.inspect` take.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct SymbolParams {
    pub symbol: WeldSymbolIdParam,
}

/// What `drawing.weld.delete` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DeleteResult {
    pub symbol: String,
}

/// What `drawing.weld.edit` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct EditResult {
    pub symbol: String,
    /// The fields the edit changed.
    pub changed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A weld symbol as the model has it now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldSymbolResult {
    pub symbol: String,
    pub view: String,
    /// The weld it shows, by the identity `weld.create` returned.
    pub weld: u64,
    /// The record, as the drawing saves it.
    pub record: Value,
    /// `ok` (its view shows its joint where its arrow lands), `hidden` (its view hides or cuts away
    /// its joint there, or a break takes it out), `joint_lost`, `no_symbol` (its weld says nothing a
    /// symbol shows) or `no_weld` (its weld is gone). Every one but `ok` keeps its symbol with no
    /// leader; an `ok` one whose leader or symbol can't be drawn says why in `warnings`.
    pub status: String,
    /// Why it has no leader.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The name its weld goes by (`W<number>` or its own label).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The standard its view draws it to, by its drawing's drafting profile: `iso2553_2019_a`,
    /// `iso2553_2019_b` or `aws_a2_4_2020`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drawn_to: Option<String>,
    /// Where its arrow lands on its joint, in the design's frame.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub point: Option<[f64; 3]>,
    /// Where its leader's arrowhead is drawn on paper, in millimetres from its view's centre: none
    /// when it has no leader.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arrow: Option<[f64; 2]>,
    /// Such as its weld saved to another standard than its drawing draws.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
