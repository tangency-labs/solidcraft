//! Contract and reply for `annotation.query` (`cmd/annotation_query.rs`, #36555).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use solidcraft_doc::annotations::FlatnessFilter;
use solidcraft_geom::gdt::{Characteristic, MaterialModifier, ZoneShape};

use super::annotation::{CheckKind, KindParam, ReferenceResult, filters_schema};
use super::annotation_general::{EffectiveTolerance, GeneralRequirement};
use super::drawing_dimension::{EdgeParam, FaceParam};
use super::edit::FeatureRef;

/// The face or edge asked about: exactly one of `face`, `edge` and `name`.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct OnParam {
    /// A face, by a point on it or by its body and index.
    #[serde(default)]
    pub face: Option<FaceParam>,
    /// An edge, picked the same way.
    #[serde(default)]
    pub edge: Option<EdgeParam>,
    /// A face's or an edge's persistent name, as `model.faces` and `annotation.list` give it. One the
    /// model no longer has finds what is still saved on it.
    #[serde(default)]
    pub name: Option<String>,
    /// The body `name` is on (default: any).
    #[serde(default)]
    pub body: Option<String>,
    /// The occurrences the body of `name` is placed through, from the top.
    #[serde(default)]
    pub path: Vec<u64>,
}

/// How what a requirement is on stands with the model now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StatusWord {
    /// Found.
    Ok,
    /// Gone from the model.
    Lost,
    /// Its name finds several faces or edges, and none is chosen.
    Ambiguous,
    /// Away with a suppressed or rolled back feature: it comes back with it.
    Suppressed,
    /// Away with a feature that failed.
    Failed,
    /// Can't be worked out yet.
    Unmeasurable,
}

/// What `annotation.query` takes. Several conditions narrow the result.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct QueryParams {
    /// Only what is on this face or edge, and the datums it uses.
    #[serde(default)]
    pub on: Option<OnParam>,
    /// Only what is on something this feature made, and the datums it uses: its id or name.
    #[serde(default)]
    #[schemars(with = "FeatureRef")]
    pub feature: Option<FeatureRef>,
    /// Only this component's (default: every component's).
    #[serde(default)]
    pub component: Option<u64>,
    /// Only what this annotation plane shows.
    #[serde(default)]
    pub plane: Option<u64>,
    /// `frame`, `datum` or `dimension`.
    #[serde(default)]
    pub kind: Option<KindParam>,
    #[serde(default)]
    pub status: Option<StatusWord>,
    /// `true`: only those with findings; `false`: only those without.
    #[serde(default)]
    pub needs_attention: Option<bool>,
    /// List every face and edge each one is on. Without it `targets` has only those not found.
    #[serde(default)]
    pub members: bool,
    /// Also say which tolerance holds for each dimension (`effective`), and what the component's general
    /// tolerance requires of what is asked about (`general`).
    #[serde(default)]
    pub include_general: bool,
    /// The most items to return, 1 to 1000 (default 200).
    #[serde(default)]
    pub limit: Option<u64>,
    /// How many to pass over first (default 0).
    #[serde(default)]
    pub offset: Option<u64>,
}

/// What `annotation.query` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct QueryResult {
    /// Each requirement once, in `annotation.list`'s order.
    pub items: Vec<RequirementResult>,
    /// How many there are, whatever the limit.
    pub total: usize,
    pub offset: usize,
    /// More follow after these: ask again with a greater `offset`.
    pub truncated: bool,
    /// With `include_general`: for each face asked about which surface profile holds for it, else what each
    /// component's general tolerance requires. The dimensions have theirs in `effective`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub general: Vec<GeneralRequirement>,
}

/// One requirement: a dimension, a datum feature or a tolerance.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RequirementResult {
    /// `frame/7`, `datum/5` or `dimension/4/k1` (the plane, then the dimension on it). Made of saved
    /// ids alone, so it stays the same when steps move, names change or the design is opened again,
    /// and it isn't used again after a delete. Valid inside one design.
    pub id: String,
    pub kind: KindParam,
    pub component: u64,
    /// The annotation plane it is shown on.
    pub plane: u64,
    /// That plane is hidden.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// As the window writes it, in the design's length unit. The numbers below are the values.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub standard: StandardInUse,
    /// A tolerance's.
    #[serde(flatten)]
    pub tolerance: Option<ToleranceResult>,
    /// A dimension's.
    #[serde(flatten)]
    pub dimension: Option<DimensionResult>,
    /// With `include_general`, which tolerance holds for a dimension: its own, or its component's general one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effective: Option<EffectiveTolerance>,
    /// A datum feature's letters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub letters: Option<String>,
    /// The dimension a tolerance or datum feature is on, by id. None on a face or an edge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub of: Option<String>,
    /// The tolerances that name this datum, or the tolerances and datum features on this dimension.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub used_by: Vec<String>,
    /// Set on a datum that isn't itself on what was asked about: the tolerances there that use it, with
    /// `include_general` the general one too.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub through: Vec<String>,
    pub status: StatusWord,
    /// What is wrong with it, as `annotation.check` says it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<RequirementFinding>,
    /// The faces, edges and corners it is on: every one with `members`, else those not found.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<TargetResult>,
}

/// The standard an item is read in, and why that one.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StandardInUse {
    /// `iso` or `asme`, as `annotation.standard` names it. More can follow.
    pub name: String,
    pub from: StandardFrom,
}

#[derive(Clone, Copy, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StandardFrom {
    /// Chosen for the component (`annotation.standard`).
    Chosen,
    /// Follows the design's units.
    Units,
}

/// A tolerance's content.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceResult {
    #[schemars(with = "super::drawing_gdt::CharacteristicParam")]
    pub characteristic: Characteristic,
    pub tolerance_mm: f64,
    /// `width`, `diameter` or `spherical_diameter`.
    #[schemars(with = "String")]
    pub zone: ZoneShape,
    /// `maximum` or `least`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "Vec<String>")]
    pub modifiers: Vec<MaterialModifier>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub projected_height_mm: Option<f64>,
    /// The filter conditions the points are measured under. Without them it has none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schemars(schema_with = "filters_schema")]
    pub filters: Vec<FlatnessFilter>,
    /// Its datums in their order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub datums: Vec<DatumUse>,
}

/// A datum as a tolerance names it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DatumUse {
    pub letters: String,
    /// The datum feature with these letters. None when the component has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "Vec<String>")]
    pub modifiers: Vec<MaterialModifier>,
}

/// A dimension's content.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DimensionResult {
    pub measures: Measures,
    /// Read off the model now, in `unit`. While what it measures isn't found, what it was saved with,
    /// and nothing for one between two places.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nominal: Option<f64>,
    /// The greatest and the least value its tolerance allows. None without one, for a fit, and for a
    /// deviation from a number that isn't known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upper: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lower: Option<f64>,
    pub unit: Unit,
    /// A fit code, such as `H7`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fit: Option<String>,
    /// `normal`, `auxiliary` or `exact`.
    #[schemars(with = "String")]
    pub role: solidcraft_sketch::DimensionRole,
    /// How many like features it is for (`4×`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quantity: Option<u32>,
    /// What this reply can't say about it yet.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

#[derive(Clone, Copy, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Measures {
    Diameter,
    Radius,
    Distance,
    Angle,
    ArcLength,
    /// A pattern's.
    Spacing,
}

#[derive(Clone, Copy, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Mm,
    Deg,
}

/// One thing wrong with a requirement.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct RequirementFinding {
    pub kind: CheckKind,
    pub why: String,
    pub fix: String,
    /// It is wrong with the annotation plane, and so with all that is on it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub on_plane: bool,
}

/// One face, edge or corner a requirement is on.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TargetResult {
    #[serde(flatten)]
    pub reference: ReferenceResult,
    /// The feature that made it, by id: the one that made its body, where its name doesn't say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub made_by: Option<u64>,
    pub status: StatusWord,
    /// Why it isn't found.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}
