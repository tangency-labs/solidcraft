//! Contract and reply types for `inspect.recognize` in `cmd/recognize.rs` (#3237).
//!
//! The command reads the exact faces of an imported body and offers the ordinary SolidCraft
//! features that already make its shape: the holes and the constant-radius fillets. Each
//! candidate carries the faces it replaces and the exact parameters of the feature that rebuilds
//! it, so an agent can inspect, accept or edit it without guessing.

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::holes::{Hole, Unchecked};
use super::types::StringList;

/// The most candidates one call lists when `limit` is left out.
pub const DEFAULT_LIMIT: usize = 1000;
/// The largest `limit`.
pub const MAX_LIMIT: usize = 10_000;
/// The most candidates one call recognizes, before paging.
pub const MAX_CANDIDATES: usize = 10_000;

/// `limit`: an integer from 1 to [`MAX_LIMIT`], read as the handler reads it; `null` is the
/// default.
fn limit<'de, D: Deserializer<'de>>(d: D) -> Result<Option<usize>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        v => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| (1..=MAX_LIMIT).contains(n))
            .map(Some)
            .ok_or_else(|| D::Error::custom(format!("`limit` must be an integer from 1 to {MAX_LIMIT}"))),
    }
}

fn limit_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["integer", "null"], "minimum": 1, "maximum": MAX_LIMIT})
}

/// `offset`: a non-negative integer; `null` is 0.
fn offset<'de, D: Deserializer<'de>>(d: D) -> Result<Option<usize>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        v => v.as_u64().and_then(|n| usize::try_from(n).ok()).map(Some).ok_or_else(|| D::Error::custom("`offset` must be a non-negative integer")),
    }
}

fn offset_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["integer", "null"], "minimum": 0})
}

/// `inspect.recognize`: the editable features an imported body already has.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RecognizeParams {
    /// The body to inspect (default: every solid body).
    #[serde(default)]
    pub body: Option<String>,
    /// The kinds to recognize: `hole` and `fillet` (default: both).
    #[serde(default)]
    pub kinds: Option<StringList>,
    /// The most candidates to list (default 1000, at most 10000).
    #[serde(default, deserialize_with = "limit")]
    #[schemars(schema_with = "limit_schema")]
    pub limit: Option<usize>,
    /// How many candidates to skip before listing (default 0).
    #[serde(default, deserialize_with = "offset")]
    #[schemars(schema_with = "offset_schema")]
    pub offset: Option<usize>,
}

/// `inspect.recognize`'s reply: the features offered, grouped by identical specification, and
/// the shapes that are not offered, with why.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Recognize {
    /// The candidates, in body order and each body's in coordinate order, paged.
    pub candidates: Vec<Candidate>,
    /// The candidates grouped by identical feature specification.
    pub groups: Vec<RecognizeGroup>,
    /// Holes and rounds the command read but does not offer as a feature, and why (a modeled
    /// thread, a floor that is neither flat nor a drill point, a round that joins a curved face
    /// or a parallel plane, a body the kernel could not read).
    pub skipped: Vec<Skipped>,
    /// Bodies that could not be inspected (mesh bodies).
    pub unchecked: Vec<Unchecked>,
    /// How many candidates the whole body set has, before paging.
    pub total: usize,
    /// How many candidates were skipped before `candidates`.
    pub offset: usize,
    /// The most candidates `candidates` could hold.
    pub limit: usize,
}

/// One feature offered for a body, with the faces it replaces and the exact parameters that
/// rebuild it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Candidate {
    /// Stable for the body's current geometry: `hole:<body>:<n>-<digest>` or
    /// `fillet:<body>:<n>-<digest>`, `n` counting the body's offered features of that kind in
    /// coordinate order and `<digest>` binding the candidate's exact geometry. Applying an id
    /// for geometry that has since changed is refused.
    pub id: String,
    /// The feature kind: `hole` or `fillet`.
    pub kind: String,
    /// The body the feature changes.
    pub body: String,
    /// The final body's faces the feature replaces, named as `model.faces` names them: a hole's
    /// bore wall and any countersink, chamfer or drill-point cone (its flat blind floor may be
    /// left out; `face.delete` grows to it), or a round's blend face.
    pub faces: Vec<String>,
    /// The exact parameters of the feature that rebuilds it: a [`HoleSpec`] or a [`FilletSpec`].
    pub spec: FeatureSpec,
    /// The hole as `inspect.holes` reads it; absent for other kinds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hole: Option<Hole>,
    /// What may keep the feature from rebuilding the shape exactly.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// The exact parameters of the ordinary feature that rebuilds a candidate.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum FeatureSpec {
    /// The `solid.hole` parameters.
    Hole(Box<HoleSpec>),
    /// The `solid.fillet` parameters.
    Fillet(FilletSpec),
}

/// The parameters of the `solid.fillet` feature that rebuilds a round.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct FilletSpec {
    /// The constant radius, as a millimetre length expression.
    pub radius: String,
    /// A reference point on the sharp edge the round replaces, for `solid.fillet`'s `edges`
    /// pick once the round's faces are deleted (the middle of the edge).
    pub edge: [f64; 3],
}

/// The parameters of the `solid.hole` feature that rebuilds a candidate.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct HoleSpec {
    /// The entry point, as millimetre length expressions.
    pub position: [String; 3],
    /// The unit axis, from the entry point into the material.
    pub direction: [f64; 3],
    /// The narrowest diameter, as a millimetre length expression.
    pub diameter: String,
    /// The depth from the entry face, as a millimetre length expression; absent for a through
    /// hole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<String>,
    /// `drilled`, `counterbore` or `countersink`; absent for a plain hole with a flat bottom.
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub hole_type: Option<String>,
    /// The drill point's included angle, as a degree expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tip_angle: Option<String>,
    /// The counterbore's diameter, as a millimetre length expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cb_diameter: Option<String>,
    /// The counterbore's depth from the entry face, as a millimetre length expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cb_depth: Option<String>,
    /// The countersink's diameter at the entry, as a millimetre length expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cs_diameter: Option<String>,
    /// The countersink's included angle, as a degree expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cs_angle: Option<String>,
    /// A countersink's cylindrical access pocket above its cone, as a millimetre length
    /// expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_clearance: Option<String>,
    /// A cosmetic tapped thread's designation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    /// The tapped thread's tolerance class, when the design records one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_class: Option<String>,
    /// `left` for a left-hand thread; absent for a right-hand one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hand: Option<String>,
}

/// Candidates of one identical specification.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RecognizeGroup {
    /// The representative first member's full specification, position or edge reference
    /// included; the other members differ only in that position (holes) or edge reference
    /// (fillets), which each candidate's own `spec` gives.
    pub spec: FeatureSpec,
    /// How many candidates have it.
    pub quantity: usize,
    /// The members, by candidate id.
    pub candidates: Vec<String>,
}

/// A shape the command read but does not offer as a feature.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Skipped {
    /// The kind of shape: `hole` or `fillet`.
    pub kind: String,
    /// The body it is in.
    pub body: String,
    /// A representative point: a hole's entry point, or the middle of a round.
    pub center: [f64; 3],
    /// Its size: a hole's narrowest diameter, or twice a round's radius.
    pub diameter: f64,
    /// The faces read for it, named as `model.faces` names them; empty when none could be read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub faces: Vec<String>,
    /// Why it is not offered.
    pub reason: String,
}

/// `import.recognize`: turn offered candidates into ordinary features.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ApplyRecognizeParams {
    /// The body to rebuild (default: every solid body).
    #[serde(default)]
    pub body: Option<String>,
    /// The kinds to apply: `hole` and `fillet` (default: both).
    #[serde(default)]
    pub kinds: Option<StringList>,
    /// The candidate id or list of ids to apply (default: every offered candidate of the chosen
    /// kinds). An id that is not a current candidate is refused.
    #[serde(default)]
    pub candidates: Option<StringList>,
    /// Prove the rebuilt bodies match the imported volume, area and box (default true).
    #[serde(default)]
    pub validate: Option<bool>,
}

/// `import.recognize`'s reply: what became features, and what did not.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ApplyRecognize {
    /// The candidates rebuilt, each with its new Hole or Fillet feature.
    pub applied: Vec<AppliedFeature>,
    /// Candidates that could not be applied, with why; empty when all were applied.
    pub skipped: Vec<ApplySkipped>,
    /// True when nothing was applied.
    pub unchanged: bool,
    /// How many candidates were applied.
    pub total: usize,
}

/// One candidate that became an ordinary Hole or Fillet feature.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AppliedFeature {
    /// The candidate's id, as `inspect.recognize` gave it.
    pub id: String,
    /// The body the feature changes.
    pub body: String,
    /// The new feature's id.
    pub feature: u64,
}

/// One candidate that was not kept as a feature, with why.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ApplySkipped {
    /// The candidate's id, as `inspect.recognize` gave it.
    pub id: String,
    /// The body the candidate would have changed.
    pub body: String,
    /// Why the rebuilt feature was undone.
    pub reason: String,
}
