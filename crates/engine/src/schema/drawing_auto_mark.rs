//! Command contracts for a view's automatic centre-mark rule.

use super::drawing_dimension::{CandidateResult, EdgeParam};
use super::drawing_view::ViewIdParam;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct SetParams {
    /// An existing view id (priority), saved Browser name, printed label text, or structural label in the open drawing; text is trimmed, case-sensitive, and must identify exactly one view across all forms.
    pub view: ViewIdParam,
    pub enabled: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ViewParams {
    /// An existing view id (priority), saved Browser name, printed label text, or structural label in the open drawing; text is trimmed, case-sensitive, and must identify exactly one view across all forms.
    pub view: ViewIdParam,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ExcludeParams {
    /// An existing view id (priority), saved Browser name, printed label text, or structural label in the open drawing; text is trimmed, case-sensitive, and must identify exactly one view across all forms.
    pub view: ViewIdParam,
    /// A rim picked on the model. Give this or `reference`, not both.
    #[serde(default)]
    pub edge: Option<EdgeParam>,
    /// A rim as the sheet names it (`drawing.scene`'s automatic marks) or as inspect returns an
    /// exclusion. Give this or `edge`, not both.
    #[serde(default)]
    pub reference: Option<Value>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct IncludeParams {
    /// An existing view id (priority), saved Browser name, printed label text, or structural label in the open drawing; text is trimmed, case-sensitive, and must identify exactly one view across all forms.
    pub view: ViewIdParam,
    /// One saved exclusion, as inspect returns it. Give this or `all`.
    #[serde(default)]
    pub reference: Option<Value>,
    /// `true` takes every saved exclusion of the view away in one undo step.
    #[serde(default)]
    pub all: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ExclusionResult {
    pub reference: Value,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    pub exact: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<CandidateResult>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RuleResult {
    pub view: String,
    pub enabled: bool,
    pub exclusions: Vec<ExclusionResult>,
    pub changed: bool,
    /// Why automatic marks cannot be scanned from the model as it is now, while the rule is on. A
    /// deferred drawing's sheet may still show its last marks until `drawing.update`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The bolt circles the view's holes make, read before exclusions: each is drawn while any of
    /// its holes keeps its mark.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bolt_circles: Vec<BoltCircleResult>,
    /// Each placed body whose holes make no bolt circle, and why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub no_bolt_circle: Vec<NoBoltCircleResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A bolt circle: a circle through the centres of holes laid evenly round it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoltCircleResult {
    /// Its centre, in model millimetres.
    pub centre: [f64; 3],
    /// Its diameter, in model millimetres.
    pub diameter: f64,
    /// How many automatic marks it passes through.
    pub marks: usize,
}

/// A placed body's holes that make no bolt circle.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NoBoltCircleResult {
    /// The body's name; absent for marks that name no body.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// The occurrences the body is placed through, from the top; empty for the design's own body.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<String>,
    /// How many hole centres it has in the view, holes on one centre counted once.
    pub holes: usize,
    pub why: String,
}
