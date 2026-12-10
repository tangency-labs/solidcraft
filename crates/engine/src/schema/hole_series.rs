//! Contract of `solid.hole_series` (`cmd/hole_series.rs`).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::features::{FeatureResult, ThreadRunoutParam};
use super::types::{AngleExpr, FeatureCommon, LengthExpr, Point3, SketchRef, StringList, feature_common};

/// The wall of a round hole the series follows: a point on it, and the body holding it.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum FaceParam {
    /// A point on the wall, in mm; the body is the one with a round face there.
    Point(Point3),
    /// A point on the wall, and the body holding it.
    Picked {
        point: Point3,
        #[serde(default)]
        body: Option<String>,
    },
}

/// What a stage's hole looks like.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StageType {
    Simple,
    Drilled,
    Counterbore,
    Countersink,
}

/// A fit of ISO 273's clearance holes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StageFit {
    Close,
    Fine,
    Normal,
    Medium,
    Loose,
    Coarse,
}

/// A tapped thread's hand.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StageHand {
    Right,
    Left,
}

/// One stage: the hole drilled into one body, from where the axes enter it. The keys are those of
/// `solid.hole` of the same name.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HoleSeriesStageParam {
    /// The body this stage drills, and the only body it cuts. Each body is a stage once.
    pub body: String,
    /// The drill's diameter. Give this, `thread` (its tap drill) or `clearance`.
    #[serde(default)]
    pub diameter: Option<LengthExpr>,
    /// A tapped hole's thread, such as `M6`, drilled with the tap maker's drill.
    #[serde(default)]
    pub thread: Option<String>,
    /// A bolt size, such as `M6`: a clearance hole of ISO 273.
    #[serde(default)]
    pub clearance: Option<String>,
    /// The fit of the clearance hole (default normal).
    #[serde(default)]
    pub fit: Option<StageFit>,
    /// A screw head's standard (`ISO 4762`, `ISO 7380-1`, `ISO 10642`): the recess it sits in,
    /// for the bolt size in `clearance`.
    #[serde(default)]
    pub head: Option<String>,
    /// The room left round and below the head (default 0.5 mm).
    #[serde(default)]
    pub head_gap: Option<LengthExpr>,
    /// The depth from where the axis enters this body. Default: through this body.
    #[serde(default)]
    pub depth: Option<LengthExpr>,
    /// The hole's shape (default simple; counterbore or countersink with `head`).
    #[serde(default, rename = "type")]
    pub hole_type: Option<StageType>,
    #[serde(default)]
    pub cb_diameter: Option<LengthExpr>,
    #[serde(default)]
    pub cb_depth: Option<LengthExpr>,
    #[serde(default)]
    pub cs_diameter: Option<LengthExpr>,
    #[serde(default)]
    pub cs_angle: Option<AngleExpr>,
    /// A drill point's angle.
    #[serde(default)]
    pub tip_angle: Option<AngleExpr>,
    /// A counterbore's printing bridge layers.
    #[serde(default)]
    pub bridge: Option<LengthExpr>,
    /// The threaded depth from the wall's entry. Needs `thread`.
    #[serde(default)]
    pub thread_depth: Option<LengthExpr>,
    /// The thread's hand (default right). Needs `thread`.
    #[serde(default)]
    pub hand: Option<StageHand>,
    /// The thread's tolerance class, as written. Needs `thread`.
    #[serde(default)]
    pub thread_class: Option<String>,
    /// Cut the thread into the wall instead of only listing it. Needs `thread`.
    #[serde(default)]
    pub modeled: Option<bool>,
    /// A modelled thread's runout: a length, `standard` or `short`.
    #[serde(default)]
    pub ease_out: Option<ThreadRunoutParam>,
}

/// The same axes drilled once into each of several bodies, each stage with its own size, depth,
/// hole shape and thread. The axes come from the points of a sketch (`sketch`, `points`) or from
/// existing round holes (`faces`); give one of them. A stage measures its depths from where the
/// axes enter its own body and cuts that body alone, so bodies that touch or lie apart behave
/// alike. A stage the axes miss, or whose holes remove nothing, is told in the reply's warning and
/// the other stages still cut. A mesh or sheet metal body is refused.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct HoleSeriesParams {
    /// The sketch whose points are the axes, by id or name.
    #[serde(default)]
    pub sketch: Option<SketchRef>,
    /// The sketch point ids to drill at. Default: every hole point of the sketch.
    #[serde(default)]
    pub points: Option<StringList>,
    /// The walls of existing round holes to follow, 1 to 1000. A body that holds one cannot be
    /// a stage.
    #[serde(default)]
    pub faces: Option<Vec<FaceParam>>,
    /// Drill the other way: against the side the series would run by itself.
    #[serde(default)]
    pub flip: Option<bool>,
    /// The stages, 1 to 64, in drilling order, each body once.
    #[schemars(length(min = 1, max = 64))]
    pub stages: Vec<HoleSeriesStageParam>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// One stage of the reply.
#[derive(Debug, Serialize, JsonSchema)]
pub struct HoleSeriesStageResult {
    /// The stage's body.
    pub body: String,
    /// Whether the series changed the body.
    pub cut: bool,
}

/// What `solid.hole_series` returns: the feature, and what each stage did.
#[derive(Debug, Serialize, JsonSchema)]
pub struct HoleSeriesResult {
    #[serde(flatten)]
    pub feature: FeatureResult,
    /// The stages, in order.
    pub stages: Vec<HoleSeriesStageResult>,
}

#[cfg(test)]
#[path = "hole_series_tests.rs"]
mod tests;
