//! Contract and reply for `annotation.rebind` (`cmd/annotation_rebind.rs`, #36556).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::annotation::{KindParam, ReferenceResult};
use super::annotation_query::{DimensionResult, OnParam, RequirementFinding, StatusWord, TargetResult};

/// What `annotation.rebind` takes.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct RebindParams {
    /// The dimension, by the id `annotation.query` gives it: `dimension/4/k1`.
    pub id: String,
    /// The persistent name of the face, edge or corner the end is on, as `annotation.query` gives it in
    /// `targets`. Refused when the dimension isn't on it: something changed since it was read.
    pub was: String,
    /// The body `was` is on. Only needed where two ends have that name on different bodies.
    #[serde(default)]
    pub was_body: Option<String>,
    /// The occurrences that body is placed through, from the top. Only needed where two ends have that
    /// name on different placements.
    #[serde(default)]
    pub was_path: Option<Vec<u64>>,
    /// The face or edge the end goes on instead. Without it the reply only lists the faces it could go on.
    #[serde(default)]
    pub to: Option<OnParam>,
    /// Must be `true`: the command only shows what would change, and can't save it yet.
    #[serde(default)]
    pub dry_run: bool,
}

/// What `annotation.rebind` returns with `dry_run`. Nothing is changed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RebindResult {
    pub dry_run: bool,
    pub id: String,
    /// What the end is on, and how that stands now.
    pub was: TargetResult,
    /// What it would be on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<NewTarget>,
    /// The dimension as it reads now, or read last while what it is on is gone.
    pub before: Reading,
    /// The dimension as it would read. None without `to`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<Reading>,
    /// What `annotation.check` would say afterwards of the dimension and of what is on it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<FindingAfter>,
    /// The datum features and tolerances on the dimension, and the tolerances that name one of those
    /// datums.
    pub uses: Vec<Use>,
    /// The annotation planes that show the dimension or one of `uses`.
    pub views: Vec<ViewUse>,
    /// What drawings have on the same face or edge. Each keeps its own reference: this command never
    /// changes it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub drawings: Vec<DrawingUse>,
    /// Faces the end could go on, the likeliest first. None is ever chosen, also when there is one.
    pub candidates: Vec<CandidateFace>,
    /// More faces of the right kind and direction than are listed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub more_candidates: bool,
    /// What this reply can't say.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// The face or edge given as `to`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NewTarget {
    #[serde(flatten)]
    pub reference: ReferenceResult,
    /// The feature that made it, by id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub made_by: Option<u64>,
    /// The edge of that face the end would be measured to. None when `to` is an edge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edge: Option<ReferenceResult>,
}

/// A dimension before or after.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Reading {
    /// As the window writes it, in the design's length unit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub status: StatusWord,
    #[serde(flatten)]
    pub dimension: DimensionResult,
    /// What a tolerance on the dimension controls. None for a dimension that is no size, such as the
    /// distance to a hole's centre, and where the model doesn't tell.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub derived: Option<Derived>,
}

/// A size's derived feature.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Derived {
    pub feature: DerivedFeature,
    /// The axis's direction or the plane's normal, in the design's frame. None while what the dimension
    /// measures is gone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction: Option<[f64; 3]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DerivedFeature {
    /// A diameter's or a radius's.
    Axis,
    /// Halfway between two flat faces.
    MedianPlane,
}

/// One thing that would be wrong afterwards.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FindingAfter {
    /// What it is about: `dimension/4/k1`, `datum/5` or `frame/7`.
    pub id: String,
    #[serde(flatten)]
    pub finding: RequirementFinding,
}

/// A datum feature or a tolerance that uses the dimension.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Use {
    pub id: String,
    pub kind: KindParam,
    pub plane: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The datum features on the dimension it names, for a tolerance that isn't on the dimension itself.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub through: Vec<String>,
}

/// An annotation plane that shows something this concerns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ViewUse {
    pub plane: u64,
    pub name: String,
    pub component: u64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

/// Something in a drawing on the same face or edge.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DrawingUse {
    /// The drawing's id, as `drawing.list` gives it.
    pub drawing: String,
    pub name: String,
    /// The view's id.
    pub view: String,
    pub kind: DrawingRecord,
    pub id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DrawingRecord {
    Dimension,
    FeatureFrame,
    DatumFeature,
    Note,
    CentreMark,
}

/// A face the end could go on.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CandidateFace {
    /// Give its `name`, with `body` and `path`, as `to`.
    #[serde(flatten)]
    pub face: ReferenceResult,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub made_by: Option<u64>,
    pub reason: CandidateReason,
    /// The reason in words.
    pub why: String,
    /// What the dimension would read there, in its unit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nominal: Option<f64>,
}

/// Why a face is listed, the strongest reason it has. Each one is of the right kind and direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CandidateReason {
    /// The end was on it or on an edge of it, or it is a piece of that face which a later step cut.
    SameFace,
    /// It is where the end was: round about the same axis, or in the same plane.
    SamePlace,
    /// The step that made what the end was on made it.
    SameStep,
    /// Nothing more than its kind and direction speaks for it.
    SameKind,
}
