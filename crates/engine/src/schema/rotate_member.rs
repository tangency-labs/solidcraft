//! Command contract for Rotate Member.
use super::end_cap::FacePick;
use super::{AngleExpr, FeatureCommon, LengthExpr, feature_common};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RotateMemberParams {
    /// A flat side or end face of the frame member to turn, picked in world mm.
    pub face: FacePick,
    /// The angle the member is turned to about its own line, counter-clockwise looking back from
    /// the line's end. Needed unless `parallel_to` is given.
    #[serde(default)]
    pub angle: Option<AngleExpr>,
    /// Turn the member so a side is parallel to this straight edge, sketch line or axis: the
    /// angle is worked out once and stored, the line is not. It wins over `angle`.
    #[serde(default)]
    pub parallel_to: Option<Value>,
    /// Then move the turned member square to its line until its outside just touches this straight edge, sketch
    /// line or axis, seen along the member, from the side its centre is on. With `line_2`, both; alone with
    /// `parallel_to`, that line too. The move is worked out once and stored, the line is not. It wins over
    /// `move_across` and `move_up`.
    #[serde(default)]
    pub line_1: Option<Value>,
    /// A second line to touch, as `line_1`.
    #[serde(default)]
    pub line_2: Option<Value>,
    /// How far the member stands from where the Frame Member laid it, along its profile's x as it lies before this
    /// turn (default 0).
    #[serde(default)]
    pub move_across: Option<LengthExpr>,
    /// The same along its profile's y (default 0).
    #[serde(default)]
    pub move_up: Option<LengthExpr>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}
