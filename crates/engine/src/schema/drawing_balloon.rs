//! Contracts and result types for the commands in `cmd/drawing_balloon.rs` (#3874, W26).
//!
//! The edge a balloon points at is picked as a dimension's edge is
//! ([`super::drawing_dimension::EdgeParam`]) and saved by name; its path is the part it numbers.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::drawing_dimension::{CandidateResult, EdgeParam, PickParam};
use super::drawing_table::TableIdParam;
use super::drawing_view::ViewIdParam;

/// A balloon, by its id.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BalloonIdParam(pub u64);

impl<'de> Deserialize<'de> for BalloonIdParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) => solidcraft_doc::ids::decode(&s).map(BalloonIdParam).ok_or_else(|| D::Error::custom("must be a balloon's id")),
            _ => Err(D::Error::custom("must be a balloon's id")),
        }
    }
}

impl JsonSchema for BalloonIdParam {
    fn schema_name() -> Cow<'static, str> {
        "DrawingBalloonId".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A balloon's id: 13 characters of lowercase Crockford base32.", "type": "string", "pattern": "^[0-9a-hjkmnp-tv-z]{13}$"})
    }
}

/// Where on its edge a balloon's arrow or a note's leader ends (#22195).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AtEdge {
    /// The edge's middle.
    #[default]
    Middle,
    /// Where the edge was picked: its `point`, kept as a part of the edge's length from its start,
    /// so it follows the edge as the model changes.
    Picked,
}

/// What `drawing.balloon.add` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct AddParams {
    /// An existing view id (priority), saved Browser name, printed label text, or structural label in the open drawing; text is trimmed, case-sensitive, and must identify exactly one view across all forms.
    pub view: ViewIdParam,
    /// The edge its arrow points at. `path` is a field of this object, not of the call: the ids of
    /// the occurrences its body is placed through, from the top (at least one), which is the part
    /// the balloon numbers. Example: `{"point": [40, 0, 0], "path": [3]}`. A design of one part,
    /// with no component, has no occurrence to name: place the part as a component first.
    pub edge: EdgeParam,
    /// The balloon's centre on paper, in millimetres from the view's centre.
    pub at: [f64; 2],
    /// The parts list it reads. Left out, its sheet's only one, else the drawing's only one.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "TableIdParam")]
    pub parts_list: Option<TableIdParam>,
    /// Where its arrow ends on the edge: `middle` (the default) or `picked`, the edge's `point`.
    #[serde(default)]
    pub at_edge: AtEdge,
}

/// What `drawing.balloon.auto` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct AutoParams {
    pub view: ViewIdParam,
    /// The parts list its balloons read and number by. Left out, the one a balloon on the view reads:
    /// its sheet's only one, else the drawing's only one.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "TableIdParam")]
    pub parts_list: Option<TableIdParam>,
}

/// What `drawing.balloon.inspect` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct InspectParams {
    pub balloon: BalloonIdParam,
}

/// What `drawing.balloon.edit` takes: the balloon, and what to change.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct EditParams {
    pub balloon: BalloonIdParam,
    pub set: BalloonSet,
}

/// What `drawing.balloon.edit` changes, each only when given. The part a balloon numbers stays: to
/// number another part, add a new one.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct BalloonSet {
    /// The balloon's centre on paper, in millimetres from the view's centre, as add takes it.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "[f64; 2]")]
    pub at: Option<[f64; 2]>,
    /// The parts list it reads, or `null` to read its sheet's only one, else the drawing's.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<TableIdParam>")]
    pub parts_list: Option<Option<TableIdParam>>,
    /// Where its arrow ends along its edge (0 to 1), or `null` for the edge's middle.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<f64>")]
    pub along: Option<Option<f64>>,
    /// Manual arrow tip position on paper, in millimetres from its view's centre, or `null` to
    /// return the arrow tip to its edge.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<[f64; 2]>")]
    pub tip: Option<Option<[f64; 2]>>,
}

/// What `drawing.balloon.repair` takes: the balloon, and the edge it points at now (`{edge: …}`), on
/// the part it numbers.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct RepairParams {
    pub balloon: BalloonIdParam,
    pub pick: PickParam,
}

/// What `drawing.balloon.delete` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DeleteParams {
    pub balloon: BalloonIdParam,
}

/// What `drawing.balloon.delete` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DeleteResult {
    pub balloon: String,
}

/// What `drawing.balloon.edit` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct EditResult {
    pub balloon: String,
    /// The fields the edit changed.
    pub changed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `drawing.balloon.auto` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AutoResult {
    /// The parts list its balloons read.
    pub parts_list: String,
    /// The balloons added, one per row, in the order of the view's parts.
    pub added: Vec<AutoAdded>,
    /// The parts the view shows that got no balloon, and why.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<AutoSkipped>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A balloon `drawing.balloon.auto` added.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AutoAdded {
    pub balloon: String,
    /// Its row's item ("1.2").
    pub item: String,
}

/// A part a view shows that `drawing.balloon.auto` gave no balloon.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AutoSkipped {
    /// The part: the ids of the occurrences its body is placed through.
    pub occurrence: Vec<u64>,
    /// Its row's item, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    pub why: String,
}

/// A balloon as the model has it now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BalloonResult {
    pub balloon: String,
    pub view: String,
    /// The record, as the drawing saves it.
    pub record: Value,
    /// The part it numbers: the ids of the occurrences its edge's body is placed through.
    pub occurrence: Vec<u64>,
    /// `ok`, `ambiguous`, `suppressed`, `failed` or `lost`.
    pub status: String,
    /// Why it failed or is lost.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Where its arrow ends, the middle of its edge, in the design's frame.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub point: Option<[f64; 3]>,
    /// Its edge was found by exact history.
    pub exact: bool,
    /// What its edge's name finds when ambiguous, or the leads when lost: never taken but by a repair.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<CandidateResult>,
    /// The parts list it reads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parts_list: Option<String>,
    /// With no parts list to go by, the ones it could name.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    /// Its row's item in that list ("1.2").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    /// `ok`, `no_list`, `reference`, `no_row`, `not_found` or `unread` (its list's design can't be read).
    pub row_status: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
