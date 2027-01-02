//! Command contracts for manually added centre marks.

use super::drawing_dimension::{CandidateResult, EdgeParam};
use super::drawing_view::ViewIdParam;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use solidcraft_doc::drawing::centre_mark::{ARMS, CentreBreaks};
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarkId(pub u64);

impl<'de> Deserialize<'de> for MarkId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) => solidcraft_doc::ids::decode(&s).map(MarkId).ok_or_else(|| D::Error::custom("must be a centre mark id")),
            _ => Err(D::Error::custom("must be a centre mark id")),
        }
    }
}

impl JsonSchema for MarkId {
    fn schema_name() -> Cow<'static, str> {
        "DrawingCentreMarkId".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "Centre mark id, in lowercase Crockford base32", "type": "string", "pattern": "^[0-9a-hjkmnp-tv-z]{13}$"})
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct AddParams {
    /// An existing view id (priority), saved Browser name, printed label text, or structural label in the open drawing; text is trimmed, case-sensitive, and must identify exactly one view across all forms.
    pub view: ViewIdParam,
    pub edge: EdgeParam,
    pub overshoot_mm: f64,
    /// Mark the whole slot that `edge` is a round end of, at its centre, instead of that end.
    #[serde(default)]
    pub slot: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct MarkParams {
    pub mark: MarkId,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct EditParams {
    pub mark: MarkId,
    pub overshoot_mm: f64,
    /// The one arm to set, as a drag on its end does; with none, every arm.
    #[serde(default)]
    pub end: Option<MarkArm>,
}

/// Centre marks of one view turned to lie along a straight edge, or put back on the sheet's axes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct AlignParams {
    /// The marks, each once, all on one view.
    pub marks: Vec<MarkId>,
    /// The straight edge they lie along, drawn in their view; left out or null puts them back on
    /// the sheet's axes.
    #[serde(default)]
    pub edge: Option<EdgeParam>,
}

/// The marks an alignment named, and those whose alignment it changed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AlignResult {
    pub marks: Vec<String>,
    pub changed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One arm of a centre mark, by its name in [`ARMS`] (`+x`, `+y`, `-x`, `-y`, along the mark's own
/// axes: the sheet's, or its edge's for a mark that lies along one): its index there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarkArm(pub usize);

impl<'de> Deserialize<'de> for MarkArm {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let must = || D::Error::custom(format!("must be one of {}", ARMS.join(", ")));
        match Value::deserialize(d)? {
            Value::String(s) => ARMS.iter().position(|arm| *arm == s).map(MarkArm).ok_or_else(must),
            _ => Err(must()),
        }
    }
}

impl JsonSchema for MarkArm {
    fn schema_name() -> Cow<'static, str> {
        "DrawingCentreMarkArm".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A centre mark's arm, out from its centre along its own axes (the sheet's, or its edge's)", "type": "string", "enum": ARMS})
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct MarkResult {
    pub mark: String,
    pub view: String,
    pub record: Value,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub centre: Option<[f64; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius_mm: Option<f64>,
    pub exact: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<CandidateResult>,
    /// Why its view no longer draws a referenced part, when changed after the annotation was added.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// The drawing's centre style: each length on paper, in millimetres, and where centre marks and lines
/// break. One left out keeps its value.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct StyleParams {
    /// How far automatic centre marks and lines run past their circle or ends, and where the Center
    /// Mark and Center Line tools start.
    #[serde(default)]
    pub extension_mm: Option<f64>,
    /// The gap between a centre mark's small cross and its arms; 0 for one stroke each way.
    #[serde(default)]
    pub gap_mm: Option<f64>,
    /// The small cross's size, end to end, drawn once a mark has a gap.
    #[serde(default)]
    pub mark_mm: Option<f64>,
    /// The break each side of a dimension's line or text that a centre mark or line crosses.
    #[serde(default)]
    pub break_mm: Option<f64>,
    /// What of a dimension breaks a centre mark or line: `text_and_lines` (the default) or `text`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "breaks_schema")]
    pub breaks: Option<CentreBreaks>,
    /// Whether every other annotation that carries text breaks a centre mark or line too, as a
    /// dimension's text does: notes, balloons, GD&T, view labels, detail and section letters, symbols'
    /// text and revision tags.
    #[serde(default)]
    pub break_at_text: Option<bool>,
    /// The text a new pitch circle dimension starts with, `{value}` standing for its measured
    /// diameter or radius; `null` for the default, `{value} PCD`. Placed dimensions keep their own.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    pub pitch_text: Option<Option<String>>,
}

/// The schema of a centre style's breaks choice: a word.
fn breaks_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "string", "enum": ["text_and_lines", "text"]})
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StyleResult {
    /// The style the drawing's centre marks and lines are drawn in now, each length in millimetres,
    /// `breaks` and `break_at_text`, and `pitch_text`, the text a new pitch circle dimension starts
    /// with.
    pub style: Value,
    /// Whether the drawing keeps a style of its own; false: the default, saved as nothing.
    pub own: bool,
    /// The lengths, breaks, and `pitch_text`, this call changed.
    pub changed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ChangeResult {
    pub mark: String,
    pub changed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
