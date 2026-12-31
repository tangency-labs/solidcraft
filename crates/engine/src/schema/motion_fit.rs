//! Contracts and reply types for `motion.fit_linkage` and `motion.set_linkage` in
//! `cmd/motion_fit.rs` (#44942): the dimensions of a planar four-bar that take a point of its
//! coupler through target points, and setting them.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::joints::JointOriginParam;
use super::motion::{JointRef, PartRef};
use super::motion_trace::{occurrence_and_point_required, occurrence_schema, point_schema, some_occurrence, some_point};

/// A dimension of a four-bar that moves a joint's place on one of its links. The part's shape
/// stays as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LinkageDimension {
    /// The crank's length: its pivot stays.
    Crank,
    /// The coupler's length, between its pins: the crank pin stays.
    Coupler,
    /// The rocker's length: its pivot stays.
    Rocker,
    /// The distance between the ground pivots: the crank's stays.
    Ground,
    CrankPivotX,
    CrankPivotY,
    CrankPivotZ,
    RockerPivotX,
    RockerPivotY,
    RockerPivotZ,
}

/// One thing to vary: a parameter of the design, or dimensions of the linkage, which all get the
/// same value. Give `parameter` or `dimensions`.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LinkageVary {
    /// A parameter the parts or joints are built with, whose value is a number of its own rather
    /// than worked out from other parameters.
    #[serde(default)]
    pub parameter: Option<String>,
    /// Dimensions of the linkage itself, held equal when there are several.
    #[serde(default)]
    pub dimensions: Option<Vec<LinkageDimension>>,
    /// The least value: mm, degrees for an angle parameter, or a plain number for one without a
    /// unit.
    pub min: f64,
    /// The largest value.
    pub max: f64,
}

/// A point the marker is to pass.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LinkageTarget {
    /// In mm in `frame`: `[x, y, z]`, or `[x, y]` where the pins point along the frame's z.
    #[schemars(length(min = 2, max = 3))]
    pub point: Vec<f64>,
    /// The driving joint's value there, in degrees. Without it the marker may pass the point at any
    /// value between its neighbours', in the order given.
    #[serde(default)]
    pub angle: Option<f64>,
}

/// Find dimensions of a planar four-bar that take a point of its coupler through target points in
/// order, and check the motion through all of them. The design is not changed. Without `targets`,
/// only the linkage as it is.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(transform = occurrence_and_point_required)]
pub struct FitLinkageParams {
    /// The joint that drives the crank: a revolute joint between the ground and the crank.
    #[schemars(with = "JointRef")]
    pub joint: Value,
    // Required in the schema, optional in the type, as Motion Trace's.
    /// The marker's part, on the coupler.
    #[serde(default, deserialize_with = "some_occurrence", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "occurrence_schema")]
    pub occurrence: Option<Value>,
    #[serde(default, deserialize_with = "some_point", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "point_schema")]
    pub point: Option<Value>,
    /// The marker as a joint origin snap on `occurrence`, which follows the part's geometry when a
    /// parameter changes it (it must resolve to `point`). Default: `point` fixed on the part.
    #[serde(default)]
    #[schemars(with = "Option<JointOriginParam>")]
    pub point_ref: Option<Value>,
    /// The occurrence whose coordinates the targets and pivots are given in, fixed to the
    /// linkage's ground. Default: the design's own.
    #[serde(default)]
    #[schemars(with = "Option<PartRef>")]
    pub frame: Option<Value>,
    /// The points, in the order the marker is to pass them: at most 32.
    #[serde(default)]
    #[schemars(length(max = 32))]
    pub targets: Vec<LinkageTarget>,
    /// What may change, and between which values: at most 8. Everything else stays.
    #[serde(default)]
    #[schemars(length(max = 8))]
    pub vary: Vec<LinkageVary>,
    /// The driving joint's value the motion starts from, in degrees. Default: where it is now.
    #[serde(default)]
    pub from: Option<f64>,
    /// The value that targets without an angle are looked for up to, in degrees. Needed when the
    /// last target has no angle.
    #[serde(default)]
    pub to: Option<f64>,
    /// The largest error at a target that counts as a fit, in mm. Default: 0.01.
    #[serde(default)]
    #[schemars(range(min = 0.000_001, max = 1000.0))]
    pub tolerance: Option<f64>,
    /// The least transmission angle allowed anywhere on the way, in degrees: between coupler and
    /// rocker, 90 at best. Default: none is asked for, and the least one is reported.
    #[serde(default)]
    #[schemars(range(min = 0.0, max = 90.0))]
    pub min_transmission: Option<f64>,
    /// How many sets of values the search starts from. Default: 24.
    #[serde(default)]
    #[schemars(range(min = 1, max = 500))]
    pub starts: Option<u32>,
    /// How many different results to answer at most. Default: 5.
    #[serde(default)]
    #[schemars(range(min = 1, max = 10))]
    pub candidates: Option<u32>,
    /// Seconds the search may take, with the driving of what it found; stopped there, it answers
    /// what it has. Default: 20.
    #[serde(default)]
    #[schemars(range(min = 0.01, max = 3600.0))]
    pub budget_s: Option<f64>,
}

/// One value to set.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LinkageSet {
    /// As in `motion.fit_linkage`'s `vary`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameter: Option<String>,
    /// As in `motion.fit_linkage`'s `vary`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dimensions: Option<Vec<LinkageDimension>>,
    /// In mm, or degrees for an angle parameter.
    pub value: f64,
}

/// Set dimensions of a planar four-bar, such as a result of `motion.fit_linkage`, in one undo step.
/// Refused, with nothing changed, when the loop does not close with them where the crank stands.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetLinkageParams {
    /// The joint that drives the crank.
    #[schemars(with = "JointRef")]
    pub joint: Value,
    /// As for `motion.fit_linkage`.
    #[serde(default)]
    #[schemars(with = "Option<PartRef>")]
    pub frame: Option<Value>,
    /// The values: at most 8.
    #[schemars(length(min = 1, max = 8))]
    pub set: Vec<LinkageSet>,
}

/// The linkage's lengths, in mm.
#[derive(Clone, Copy, Debug, Serialize, JsonSchema)]
pub struct LinkLengths {
    pub ground: f64,
    pub crank: f64,
    pub coupler: f64,
    pub rocker: f64,
}

/// A dimension that `vary` can name.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct LinkageDimensionNow {
    pub dimension: LinkageDimension,
    /// In mm.
    pub value: f64,
    /// Why it can't be set directly: the joint sits on geometry of the part, which only the part's
    /// own dimensions move.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixed: Option<String>,
}

/// A part whose coordinates `frame` can take.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LinkageFrame {
    pub occurrence: u64,
    pub name: String,
}

/// The four-bar the joint drives, as it is.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct LinkageNow {
    /// The joints between ground and crank, crank and coupler, coupler and rocker, ground and
    /// rocker, by name.
    pub joints: [String; 4],
    pub lengths: LinkLengths,
    pub dimensions: Vec<LinkageDimensionNow>,
    /// The parts that stand still with the ground, by occurrence id and name: what `frame` can be
    /// besides the design's own.
    pub frames: Vec<LinkageFrame>,
    /// The driving joint's value now, in degrees.
    pub angle: f64,
    /// The transmission angle there, in degrees.
    pub transmission: f64,
}

/// What a result amounts to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LinkageVerdict {
    /// Every target is met within the tolerance, and the motion from the start through all of them
    /// holds, between them too.
    Fits,
    /// The targets are met and the motion holds by the linkage's lengths, but the joints did not
    /// follow it when it was replayed.
    NotVerified,
    /// The motion holds, but a target is missed by more than the tolerance.
    Misses,
    /// The targets are met, but something is wrong on the way between them.
    Breaks,
    /// The targets are met only by jumping between the two ways the links can be assembled.
    Jumps,
    /// The targets are missed and the motion does not hold.
    Fails,
}

/// What is wrong on part of the way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LinkageProblemKind {
    /// The loop does not close: the crank can't pass.
    Open,
    /// A dead point: the links lie in one line and may go on either way.
    DeadPoint,
    /// A joint is past its limits.
    Limit,
    /// The transmission angle is below `min_transmission`.
    Transmission,
    /// Not checked, because the linkage does not get there on its own side.
    NotReached,
    /// The replayed joints were not where the lengths put them, or stopped.
    Replay,
}

/// A stretch of the motion where something is wrong.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct LinkageProblem {
    pub kind: LinkageProblemKind,
    /// The target it is on the way to, from 1.
    pub target: usize,
    /// The driving joint's value where it begins, in degrees.
    pub from: f64,
    /// And where it ends.
    pub to: f64,
    /// The joint past its limits, by name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub joint: Option<String>,
}

/// Where the marker is for one target.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct LinkageHit {
    /// The driving joint's value, in degrees.
    pub angle: f64,
    /// The marker there, in world coordinates.
    pub at: [f64; 3],
    /// Its distance from the target, in mm.
    pub error: f64,
    /// The distance with the links assembled the other way, where that is the nearer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_other_way: Option<f64>,
}

/// The joints driven through the motion on a copy of the design with these values.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct LinkageReplay {
    /// Poses solved.
    pub poses: usize,
    /// The largest distance of the marker from where the lengths put it, in mm.
    pub largest_difference: f64,
}

/// A result.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct LinkageCandidate {
    pub verdict: LinkageVerdict,
    /// One value for each of `vary`, ready for `motion.set_linkage`.
    pub set: Vec<LinkageSet>,
    pub lengths: LinkLengths,
    /// The targets, in order.
    pub hits: Vec<LinkageHit>,
    /// The largest error at a target, in mm.
    pub worst_error: f64,
    /// Which target that is, from 1.
    pub worst_target: usize,
    /// The least transmission angle on the way, in degrees, and the driving joint's value there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub least_transmission: Option<[f64; 2]>,
    /// What is wrong on the way, in the order it is met.
    pub problems: Vec<LinkageProblem>,
    /// What driving the design's joints through the motion showed. Without it nothing confirmed the
    /// motion: it is wrong from the start, or the time was up.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replay: Option<LinkageReplay>,
    /// The marker's path from the start to the last target or as far as it gets, in world
    /// coordinates.
    pub path: Vec<[f64; 3]>,
}

impl LinkageCandidate {
    /// Whether its dimensions may be set as a result: the motion holds and the joints were driven
    /// through it, though a target may be missed.
    #[must_use]
    pub fn can_be_set(&self) -> bool {
        matches!(self.verdict, LinkageVerdict::Fits | LinkageVerdict::Misses) && self.replay.is_some() && self.problems.is_empty()
    }
}

/// How the search went.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct LinkageSearch {
    /// Whether it ran to its end. If not, there may be better results.
    pub complete: bool,
    /// Sets of values gone through to the end, of `starts`.
    pub starts_done: usize,
    pub starts: usize,
    /// Linkages tried.
    pub tried: usize,
    /// Times the design was built again for them.
    pub rebuilt: usize,
    /// Values within the ranges the design can't be built with.
    pub not_built: usize,
}

/// What `motion.fit_linkage` returns.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct LinkageFit {
    pub linkage: LinkageNow,
    /// The targets in world coordinates.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<[f64; 3]>,
    /// The best first. One is a fit only where its `verdict` says `fits`.
    pub candidates: Vec<LinkageCandidate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search: Option<LinkageSearch>,
    /// What was not checked, and what stays as it is.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// What `motion.set_linkage` returns.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct LinkageSetReply {
    /// The parameters changed, and their values.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub parameters: BTreeMap<String, f64>,
    /// The joints with a side that moved on its part, by name.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub joints: Vec<String>,
    /// The linkage's lengths now.
    pub lengths: LinkLengths,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}
