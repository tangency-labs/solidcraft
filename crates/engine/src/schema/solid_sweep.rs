//! Contract of `solid.solid_sweep` (`cmd/solid_sweep.rs`).

use schemars::JsonSchema;
use serde::Deserialize;

use super::types::{
    AngleExpr, AxisDirExpr, FeatureCommon, LengthExpr, OperationParam, PathList, PointExpr3, SketchRef, StringList, feature_common, present,
};

/// How the tool is carried.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SolidSweepMotionParam {
    /// Along the curves of a sketch, without turning.
    Path,
    /// In a straight line.
    Slide,
    /// About an axis, short of a whole turn.
    Turn,
    /// About an axis while rising along it.
    Screw,
}

/// Carry a tool body along a path, a slide, a turn or a screw and make everything it passes
/// through (its swept volume) a new body, or join, cut or intersect it with bodies.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SolidSweepParams {
    /// The body carried. It stays as it is.
    pub tool: String,
    /// How the tool is carried. Default: path.
    #[serde(default)]
    pub motion: Option<SolidSweepMotionParam>,
    /// Path: the sketch holding the path, by id or name.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "SketchRef")]
    pub path_sketch: Option<SketchRef>,
    /// Path: the path's curve ids, in order along it. The tool's points follow it from where the
    /// tool is.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PathList")]
    pub path: Option<PathList>,
    /// Slide: the direction, `[x, y, z]` of numbers or unitless expressions.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "AxisDirExpr")]
    pub direction: Option<AxisDirExpr>,
    /// Slide: how far.
    #[serde(default)]
    pub distance: Option<LengthExpr>,
    /// Turn and screw: a point on the axis. Default: the origin.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PointExpr3")]
    pub origin: Option<PointExpr3>,
    /// Turn and screw: the axis's direction. Default: Z.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "AxisDirExpr")]
    pub axis: Option<AxisDirExpr>,
    /// Turn and screw: the turn, right-handed about the axis; a turn less than a whole one, a
    /// screw at most 100 turns.
    #[serde(default)]
    pub angle: Option<AngleExpr>,
    /// Screw: the rise along the axis per whole turn.
    #[serde(default)]
    pub pitch: Option<LengthExpr>,
    /// How the swept volume combines with existing bodies. Default: new.
    #[serde(default)]
    pub operation: Option<OperationParam>,
    /// A cut only: each body the cut takes material from also gives a new body of that
    /// material, the first named `body_name`. Default: false.
    #[serde(default)]
    pub keep_removed: Option<bool>,
    /// True: as `operation: new_component`. False, in `timeline.redefine`: take the feature out
    /// of the component it started.
    #[serde(default)]
    pub new_component: Option<bool>,
    /// With `new_component`: the component's name. Default: `Component1`, `Component2`…
    #[serde(default)]
    pub component_name: Option<String>,
    /// The bodies a join, cut or intersect works on; never the tool. Default: the bodies of the
    /// active component but the tool.
    #[serde(default)]
    pub targets: Option<StringList>,
    /// Upstream features whose live created bodies take part in a join, cut or intersect.
    #[serde(default)]
    pub target_features: Option<super::types::FeatureRefList>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}
