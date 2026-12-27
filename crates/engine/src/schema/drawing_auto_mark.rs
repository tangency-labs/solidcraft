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
    /// The kinds the view keeps, as its own: those left out keep the values it follows now.
    #[serde(default)]
    pub kinds: Option<KindsParams>,
    /// Drop the view's own kinds, so it follows its parent's, then the drawing's.
    #[serde(default)]
    pub inherit: bool,
}

/// Which automatic centre marks and lines are drawn. One left out keeps its value.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct KindsParams {
    /// Marks on round holes.
    #[serde(default)]
    pub holes: Option<bool>,
    /// Marks on other round edges: bosses, rims, fillets' arcs.
    #[serde(default)]
    pub rounds: Option<bool>,
    /// Centre lines of round features seen from the side.
    #[serde(default)]
    pub axes: Option<bool>,
    /// Circles through holes laid evenly round one circle.
    #[serde(default)]
    pub bolt_circles: Option<bool>,
    /// Centre lines through the rows and columns of holes laid out as a rectangular grid.
    #[serde(default)]
    pub patterns: Option<bool>,
    /// The smallest radius that gets a mark, in model millimetres.
    #[serde(default)]
    pub min_radius_mm: Option<f64>,
    /// The largest radius that gets a mark, in model millimetres; 0 for no upper limit.
    #[serde(default)]
    pub max_radius_mm: Option<f64>,
    /// The least angle an arc short of a whole circle covers to get a mark, in degrees; 360 for
    /// whole circles only.
    #[serde(default)]
    pub min_arc_deg: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DefaultsParams {
    /// Whether new views start with automatic centre marks: a base view on, a view made from
    /// another as its parent has them.
    #[serde(default)]
    pub new_views: Option<bool>,
    /// The kinds the drawing's views follow when neither they nor a parent set their own.
    #[serde(default)]
    pub kinds: Option<KindsParams>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DefaultsResult {
    pub new_views: bool,
    /// The kinds the drawing's views follow, as `KindsParams` names them, the largest radius
    /// absent for no upper limit.
    pub kinds: Value,
    /// Whether the drawing keeps a rule of its own; false: the default, saved as nothing.
    pub own: bool,
    /// The settings this call changed.
    pub changed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct HideParams {
    pub view: ViewIdParam,
    /// The point on the sheet, in paper millimetres from its lower-left corner.
    pub at: [f64; 2],
    /// How near the point a mark's stroke may be, in paper millimetres; 1 when left out.
    #[serde(default)]
    pub band_mm: Option<f64>,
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

#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct ExclusionResult {
    pub reference: Value,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    pub exact: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<CandidateResult>,
}

#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct RuleResult {
    pub view: String,
    pub enabled: bool,
    pub exclusions: Vec<ExclusionResult>,
    pub changed: bool,
    /// Why automatic marks cannot be scanned from the model as it is now, while the rule is on. A
    /// deferred drawing's sheet may still show its last marks until `drawing.update`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The kinds the view draws now, while its marks are on, as `KindsParams` names them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kinds: Option<Value>,
    /// Whether the view keeps kinds of its own; false: it follows its parent's, then the drawing's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own_kinds: bool,
    /// The bolt circles the view's holes make, while its kinds draw them, read before exclusions:
    /// each is drawn while any of its holes' marks isn't hidden.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bolt_circles: Vec<BoltCircleResult>,
    /// Each placed body whose holes make no bolt circle, and why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub no_bolt_circle: Vec<NoBoltCircleResult>,
    /// The centre lines through the rows and columns of the view's hole grids, while its kinds draw
    /// them, read before exclusions: each is drawn while any of its holes' marks isn't hidden.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub grid_lines: Vec<GridLineResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A bolt circle: a circle through the centres of holes laid evenly round it.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct BoltCircleResult {
    /// Its centre, in model millimetres.
    pub centre: [f64; 3],
    /// Its diameter, in model millimetres.
    pub diameter: f64,
    /// How many automatic marks it passes through.
    pub marks: usize,
}

/// A centre line through one row or one column of a hole grid.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GridLineResult {
    /// Its ends, the centres of the first and the last hole on it, in model millimetres.
    pub ends: [[f64; 3]; 2],
    /// How many automatic marks it passes through.
    pub marks: usize,
}

/// A placed body's holes that make no bolt circle.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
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
