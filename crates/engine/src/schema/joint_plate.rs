//! Command contracts for joint plates (#21885).
use super::gusset::FacePick;
use super::types::{FeatureCommon, IdOrName, LengthExpr, feature_common};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A member meeting at a joint.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemberPick {
    /// The member's body: a body a Frame Member made.
    pub body: String,
    /// This member's own reach, when it isn't the feature's.
    #[serde(default)]
    pub reach: Option<LengthExpr>,
}

/// A joint: the face the plate lies on and the members meeting there.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JointPick {
    /// A planar face of one of the members, on the side the plate goes.
    pub face: FacePick,
    #[schemars(length(min = 2, max = 6))]
    pub members: Vec<MemberPick>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Edges {
    #[default]
    Straight,
    Arc,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Sides {
    #[default]
    One,
    Both,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Lines {
    #[default]
    None,
    One,
    Two,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Pattern {
    #[default]
    Opposite,
    Staggered,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct JointPlateParams {
    #[schemars(length(min = 1, max = 64))]
    pub joints: Vec<JointPick>,
    /// How far the plate runs along each member from the joint.
    pub reach: LengthExpr,
    /// Fit each member's reach to this many holes (with hole lines) instead.
    #[serde(default)]
    #[schemars(range(min = 1, max = 60))]
    pub fit_holes: Option<u32>,
    #[serde(default)]
    pub edges: Edges,
    pub thickness: LengthExpr,
    #[serde(default)]
    pub sides: Sides,
    #[serde(default)]
    pub cutback: Option<LengthExpr>,
    #[serde(default)]
    pub setback: Option<LengthExpr>,
    #[serde(default)]
    pub lines: Lines,
    #[serde(default)]
    pub pattern: Pattern,
    #[serde(default)]
    pub hole_diameter: Option<LengthExpr>,
    #[serde(default)]
    pub edge_distance: Option<LengthExpr>,
    #[serde(default)]
    pub pitch: Option<LengthExpr>,
    #[serde(default)]
    pub gauge: Option<LengthExpr>,
    #[serde(default)]
    pub end_clearance: Option<LengthExpr>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JointPlateCheckParams {
    /// The Joint Plate feature.
    pub feature: IdOrName,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckLevel {
    Info,
    Warn,
    Error,
}

/// What a joint plate's layout says about it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct JointPlateCheck {
    pub level: CheckLevel,
    pub text: String,
}

/// What `frame.joint_plate.check` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct JointPlateChecks {
    pub checks: Vec<JointPlateCheck>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JointPlateJointsParams {
    /// A planar face of a frame member, on the side a plate would go.
    pub face: FacePick,
}

/// A joint found in the picked face's plane.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FoundJoint {
    /// The member bodies meeting there, as `frame.joint_plate`'s `members[].body` takes them.
    pub members: Vec<String>,
}

/// What `frame.joint_plate.joints` returns: the joints nearest the picked point first.
#[derive(Debug, Serialize, JsonSchema)]
pub struct JointPlateJoints {
    pub joints: Vec<FoundJoint>,
}
