//! Contract and reply types for `inspect.motion_timing` and `inspect.find_motion_delay` in
//! `cmd/removal_path_timing.rs` (#44140): what moves by itself ([`Mover`]) and when ([`Timing`]).

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::clearance::MAX_CLEARANCE;
use super::component::PlacementPose;
use super::motion::{ExcludeRef, JointRef};
use super::motion_analysis::DeclaredPair;
use super::removal_path::{LegUnit, MAX_BUDGET_S, MAX_LISTED, MAX_MOVED, MAX_WAYPOINTS, MovedPart, NamedJoint, Route};
use super::sweep_clearance::{MAX_GAP_TOLERANCE, MIN_GAP_TOLERANCE, UncheckedPair};
use super::types::StringList;

/// Most movers of one call.
pub const MAX_MOVERS: usize = 8;
/// Most schedules of one call.
pub const MAX_SCHEDULES: usize = 20;
/// The longest time of one leg, one wait or one delay (s).
pub const MAX_SECONDS: f64 = 86_400.0;
/// The shortest time of a leg (s).
pub const MIN_LEG_S: f64 = 1e-3;
/// Most positions a schedule is solved at.
pub const MAX_SAMPLES: usize = 1000;
/// Positions a schedule is solved at without `sample_step`.
pub const DEFAULT_SAMPLES: usize = 100;
/// Most delays of one search.
pub const MAX_DELAYS: usize = 1000;
/// Most values a joint is driven to, one after the other.
pub const MAX_VALUES: usize = MAX_WAYPOINTS;

/// A design's joint, study or occurrence, by its id or name.
#[derive(Clone, Debug, PartialEq)]
pub struct Named(pub Value);

impl<'de> Deserialize<'de> for Named {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            v @ (Value::String(_) | Value::Number(_)) => Ok(Named(v)),
            _ => Err(D::Error::custom("must be an id or a name")),
        }
    }
}

impl JsonSchema for Named {
    fn schema_name() -> Cow<'static, str> {
        "NamedOrId".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "An id (a number) or a name.", "type": ["number", "string"]})
    }
}

/// Something that moves by itself: parts carried along a route (`occurrences` with `route`), what a
/// joint moves (`joint` with `values`), or what a saved motion study moves (`study`). Give one of
/// the three.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Mover {
    /// What the schedules and the reply call it, such as `guard`. Each needs its own.
    #[schemars(length(min = 1, max = 200))]
    pub name: String,
    /// The occurrences that are carried along `route`, held together as one: ids or names. One that
    /// is grounded is refused.
    #[serde(default)]
    #[schemars(length(min = 1, max = MAX_MOVED))]
    pub occurrences: Option<Vec<Named>>,
    /// With `occurrences`: the legs of their way, as `inspect.removal_path` takes them.
    #[serde(default)]
    pub route: Option<Route>,
    /// The joint that is driven: its id or name. Everything it carries goes along, and the other
    /// joints keep their values but where a closed loop or a motion link makes them follow.
    #[serde(default)]
    pub joint: Option<Named>,
    /// With `joint`: which of its values is driven, 0 for the first. Default: 0.
    #[serde(default)]
    #[schemars(range(max = 5))]
    pub index: Option<usize>,
    /// With `joint`: the values it is driven to, in degrees or mm as `joint.drive` takes them, one leg
    /// each, from the value it has in the design. Leave it out where it is only ever parked.
    #[serde(default)]
    #[schemars(length(min = 1, max = MAX_VALUES))]
    pub values: Option<Vec<f64>>,
    /// With `joint`: the travel it is allowed, `[lowest, highest]`, inside the limits it has in the
    /// design, which count in any case.
    #[serde(default)]
    pub within: Option<[f64; 2]>,
    /// A saved motion study, by its id or name, played once from its first step to its last: one leg.
    #[serde(default)]
    pub study: Option<Named>,
    /// How long each leg takes, in seconds: one number for each. Within a leg the pace is the same
    /// throughout. A schedule may give others.
    #[serde(default)]
    #[schemars(length(max = MAX_WAYPOINTS))]
    pub durations: Option<Vec<f64>>,
}

/// When one mover moves, on the one clock of its schedule, or where it is parked.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Timing {
    /// The mover's `name`.
    pub mover: String,
    /// How long it waits before its first leg, in seconds, from the start of the clock or, with
    /// `after`, from when that mover is done. Default: 0.
    #[serde(default)]
    #[schemars(range(min = 0.0, max = MAX_SECONDS))]
    pub start: Option<f64>,
    /// The mover that has to be done first, its last wait included.
    #[serde(default)]
    pub after: Option<String>,
    /// How long it waits after each leg, in seconds, in the order of the legs. Default: not at all.
    #[serde(default)]
    #[schemars(length(max = MAX_WAYPOINTS))]
    pub dwell: Option<Vec<f64>>,
    /// How long each leg takes in this schedule, in place of the mover's `durations`.
    #[serde(default)]
    #[schemars(length(max = MAX_WAYPOINTS))]
    pub durations: Option<Vec<f64>>,
    /// Of a joint: it is parked at this value (degrees or mm) for the whole schedule and does not
    /// move. One outside its travel is rejected.
    #[serde(default)]
    pub park_at: Option<f64>,
    /// Of parts with a route: they are parked where this many legs leave them, 0 for where the
    /// design has them, and do not move. Where a joint does not let them stand there it is rejected.
    #[serde(default)]
    #[schemars(range(max = MAX_WAYPOINTS))]
    pub park_after: Option<usize>,
}

/// One way to time the movers.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Schedule {
    /// What the reply calls it. Default: `schedule 1` and so on.
    #[serde(default)]
    #[schemars(length(max = 200))]
    pub name: Option<String>,
    /// When the movers move. One that is not listed starts at 0.
    #[serde(default)]
    #[schemars(length(max = MAX_MOVERS))]
    pub timing: Vec<Timing>,
}

/// Whether parts that move at the same time keep clear of each other and of what stands still, on one
/// clock: which pair fails first and when, for each of several schedules. On a copy: the design, its
/// undo steps and its placements stay as they are.
///
/// Where each mover goes along a known line or axis, every pair is followed between the positions
/// measured too, and `free` holds for the whole time. A motion that only the joint solver tells (a
/// closed loop, a motion link, a study) is measured at single times: the best such a schedule gets is
/// `sampled`, which is not a proof.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MotionTimingParams {
    /// What moves, each by itself: 1 to 8.
    #[schemars(length(min = 1, max = MAX_MOVERS))]
    pub movers: Vec<Mover>,
    /// The ways to time them that are compared, 1 to 20, each checked by itself. Default: one in which
    /// all start at once.
    #[serde(default)]
    #[schemars(length(min = 1, max = MAX_SCHEDULES))]
    pub schedules: Option<Vec<Schedule>>,
    /// The most time between two solves of the joints, in seconds, for what only the solver tells.
    /// Default: a hundredth of the schedule. A schedule is solved at 1000 times at most.
    #[serde(default)]
    #[schemars(extend("exclusiveMinimum" = 0))]
    pub sample_step: Option<f64>,
    /// What the movers are checked against besides each other: bodies, or occurrences (each means
    /// the bodies under it), by name. Default: every other body.
    #[serde(default)]
    pub against: Option<StringList>,
    /// Pairs that are not checked: `[a, b]`, each an occurrence id or name (all bodies under it) or
    /// a placed body name, such as a hinge pin pressed into its guard. Default: none.
    #[serde(default)]
    #[schemars(length(max = MAX_LISTED))]
    pub exclude_pairs: Option<Vec<[ExcludeRef; 2]>>,
    /// Joints that are taken apart first: ids or names. Default: none, every joint is kept.
    #[serde(default)]
    #[schemars(length(max = MAX_LISTED))]
    pub release: Option<Vec<JointRef>>,
    /// How much room the parts need, in mm. With 0, the default, only an overlap fails.
    #[serde(default)]
    #[schemars(range(min = 0.0, max = MAX_CLEARANCE))]
    pub clearance: Option<f64>,
    /// How exactly the ways are followed, in mm. From 0.00001; default: 0.01.
    #[serde(default)]
    #[schemars(range(min = MIN_GAP_TOLERANCE, max = MAX_GAP_TOLERANCE))]
    pub gap_tolerance: Option<f64>,
    /// How long the check may take, in seconds, above 0 and at most 3600, shared by the schedules.
    /// What it did not come to by then is told in `unsettled`. Default: 60 (10 in a browser).
    #[serde(default)]
    #[schemars(extend("exclusiveMinimum" = 0), range(max = MAX_BUDGET_S))]
    pub budget_s: Option<f64>,
    /// The `basis` of an earlier reply to the same call. Nothing is checked then: `holds` says whether
    /// that reply still does.
    #[serde(default)]
    pub basis: Option<String>,
}

/// What a schedule, or one stretch of its time, came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimingOutcome {
    /// No pair is too close at any time, between the positions measured too, to `gap_tolerance`.
    Free,
    /// A pair is too close, or a joint does not let a mover go on: `blocked_by`.
    Blocked,
    /// No pair is too close at the times measured. Between them nothing is known: this is not a free
    /// way.
    Sampled,
    /// Nothing is known to fail, but not all of it is settled: `unsettled` says where and why. This
    /// is not a free way.
    Undecided,
    /// Of a schedule: it asks for something that is not allowed, such as a park position outside a
    /// joint's travel: `rejected` says what. Nothing of it was checked.
    Rejected,
    /// Of a stretch of time: it was not looked at, because the schedule fails or ends before it.
    NotPlayed,
}

/// What `inspect.motion_timing` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MotionTiming {
    /// What each schedule came to, in the order they were given. Empty with `basis`.
    pub schedules: Vec<ScheduleResult>,
    /// With `basis`: whether the earlier reply still holds. False: the design has changed in something it
    /// depends on, or the call is another. Check again then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holds: Option<bool>,
    /// The movers, and how they were followed.
    pub movers: Vec<MoverInfo>,
    /// The joints between a part that moves and one that does not, or between two that move, that
    /// `release` took apart. Absent when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub released_joints: Vec<NamedJoint>,
    /// The pairs declared intended, for the session or saved in the design: not checked. Absent when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub intended: Vec<DeclaredPair>,
    /// What the reply rests on, in words.
    pub checked: String,
    /// What the reply depends on, to give back as `basis`: the call, the shapes and places of the parts
    /// and the joints, and the parameters its studies follow. `null` where that cannot be told: check again
    /// then.
    pub basis: Option<String>,
    /// How many gaps were measured.
    pub measurements: usize,
    /// How long it took (ms).
    pub elapsed_ms: f64,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A mover, as it was read.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct MoverInfo {
    pub name: String,
    /// The parts it moves, each with everything inside it. `id` stays the same when the design is saved
    /// and opened again. Empty for a study.
    pub occurrences: Vec<MovedPart>,
    /// The joint it drives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joint: Option<NamedJoint>,
    /// The joints between its parts and the rest, which its route has to keep to. Absent when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_joints: Vec<NamedJoint>,
    /// Its way is known, along a line or about an axis. False: only the joint solver tells where its
    /// parts are, at the times it is asked for.
    pub followed: bool,
}

/// What one schedule came to.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ScheduleResult {
    pub name: String,
    /// Whether the schedule works. Only `free` says so.
    pub result: TimingOutcome,
    /// Why nothing of it was checked, with `rejected`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rejected: Option<String>,
    /// How long it is, in seconds, up to when the last mover is done.
    pub duration: f64,
    /// What fails first. `null` when nothing is known to.
    pub blocked_by: Option<Clash>,
    /// The stretches of time in which every mover goes on in one way or rests, in order, with what was
    /// checked of each: nothing outside those with a result but `not_played` was.
    pub intervals: Vec<Interval>,
    /// The least room measured before anything fails: the pair that comes nearest. `null` when there
    /// is none.
    pub min_clearance: Option<NearestInTime>,
    /// The stretches where it is not known whether a pair is too close, in order. At most 100.
    /// Those between two samples of a `sampled` interval are not listed. Empty when there is none.
    pub unsettled: Vec<UnsettledTime>,
    /// How many of those there are more than `unsettled` lists. Absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsettled_more: Option<usize>,
    /// Pairs that could not be measured somewhere in it, such as one with an open surface. They are not
    /// known to be clear. Absent when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unchecked: Vec<UncheckedPair>,
    /// What has to be so for the result to hold and the design does not see to, such as a guard that is
    /// locked where it is parked. The design is not changed. Absent when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<Condition>,
}

/// Something a result rests on that the design does not see to.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct Condition {
    /// The mover it is about.
    pub mover: String,
    /// The joint that has to be locked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joint: Option<NamedJoint>,
    /// The value to lock it at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// What `value` is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<LegUnit>,
    /// The condition, in words.
    pub reason: String,
}

/// What fails, and when.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct Clash {
    /// The first time at which it is known to fail, in seconds.
    pub at: f64,
    /// The last time before it that was measured and is clear: it fails first between the two, or
    /// from the start where they are one. For a sampled motion they are a sample apart, and it may have
    /// failed before between two others.
    pub clear_to: f64,
    /// The body that runs into `b`, or comes closer to it than `clearance`. Absent where a joint is in
    /// the way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub b: Option<String>,
    /// The movers it is about: one, or the two that meet.
    pub movers: Vec<String>,
    /// The joint that does not let a mover go on. Absent where a body does not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joint: Option<NamedJoint>,
    /// False where the pair was measured on the triangles of a mesh body. Absent where a joint is in the
    /// way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exact: Option<bool>,
    /// What fails, in words.
    pub reason: String,
    /// Where everything is at `at`; where a joint is in the way, at `clear_to`, for nothing is known past that.
    pub pose: TimedPose,
}

/// Where the movers are at one time, to be shown or played again.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct TimedPose {
    /// The time, in seconds.
    pub at: f64,
    /// The joints whose values are other than the design's or that are driven, as `joint.drive` takes
    /// them, and those a route has to keep to, but for one that the time ran out for.
    pub joints: Vec<JointAt>,
    /// The parts that are elsewhere than the design has them.
    pub occurrences: Vec<PartAt>,
}

/// A joint at one time.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct JointAt {
    pub id: u64,
    pub name: String,
    /// Its values, in degrees or mm.
    pub values: Vec<f64>,
}

/// A part at one time.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct PartAt {
    pub id: u64,
    pub name: String,
    /// How it has been moved in the world from where the design has it: what `occurrence.move` takes as
    /// `matrix` with `space` `world`.
    pub moved: PlacementPose,
}

/// A stretch of a schedule's time.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct Interval {
    /// When it starts and ends, in seconds.
    pub from: f64,
    pub to: f64,
    /// The movers that move in it. The others rest or are parked.
    pub moving: Vec<MovingLeg>,
    pub result: TimingOutcome,
    /// The most time between two of the times measured, in seconds, where a mover in it is only
    /// sampled. Absent where every pair was followed all the way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_step: Option<f64>,
    /// The least gap measured in it, in mm, of a pair that moves against each other. Absent when it was not
    /// looked at, when something fails in it, or when there is no such pair.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_clearance: Option<f64>,
}

/// A mover on one of its legs.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct MovingLeg {
    pub mover: String,
    /// The leg, 1 for its first.
    pub leg: usize,
}

/// Where and when a pair comes nearest.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct NearestInTime {
    /// The least gap measured, in mm.
    pub distance: f64,
    /// No pair that was checked comes nearer than this in the intervals that nothing fails in, in mm. 0
    /// where that is not known, as between two samples or with a pair that could not be measured.
    pub at_least: f64,
    pub a: String,
    pub b: String,
    /// When, in seconds.
    pub at: f64,
    /// The nearest points then, on `a` and on `b`, in world coordinates. Absent when not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<[f64; 3]>,
    /// False where it was measured on the triangles of a mesh body.
    pub exact: bool,
}

/// A stretch of time in which something is not known.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct UnsettledTime {
    pub from: f64,
    pub to: f64,
    /// The pair it is about. Absent where it is about a joint, or about all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub b: Option<String>,
    /// The joint it is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joint: Option<NamedJoint>,
    pub reason: String,
}

/// Looks for when one of several movers may start so that nothing fails: each delay from `from` to `to`
/// is checked as `inspect.motion_timing` checks a schedule. On a copy: the design, its undo steps and
/// its placements stay as they are.
///
/// Only the delays tried are known. When none of them is free, that is not a proof that there is none:
/// `result` is `undecided`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct FindMotionDelayParams {
    /// What moves, each by itself, as `inspect.motion_timing` takes them: 1 to 8.
    #[schemars(length(min = 1, max = MAX_MOVERS))]
    pub movers: Vec<Mover>,
    /// The `name` of the mover whose `start` is looked for.
    pub delayed: String,
    /// The first delay tried, in seconds. Default: 0.
    #[serde(default)]
    #[schemars(range(min = 0.0, max = MAX_SECONDS))]
    pub from: Option<f64>,
    /// The last delay tried, in seconds, not below `from`.
    #[schemars(range(min = 0.0, max = MAX_SECONDS))]
    pub to: f64,
    /// From one delay to the next, in seconds: at most 1000 are tried.
    #[schemars(extend("exclusiveMinimum" = 0))]
    pub step: f64,
    /// When the movers move, as in a schedule of `inspect.motion_timing`; the `start` of `delayed` is
    /// left to the search. Default: the others start at 0.
    #[serde(default)]
    #[schemars(length(max = MAX_MOVERS))]
    pub timing: Option<Vec<Timing>>,
    /// The most time between two solves of the joints, as in `inspect.motion_timing`.
    #[serde(default)]
    #[schemars(extend("exclusiveMinimum" = 0))]
    pub sample_step: Option<f64>,
    /// What the movers are checked against besides each other. Default: every other body.
    #[serde(default)]
    pub against: Option<StringList>,
    /// Pairs that are not checked. Default: none.
    #[serde(default)]
    #[schemars(length(max = MAX_LISTED))]
    pub exclude_pairs: Option<Vec<[ExcludeRef; 2]>>,
    /// Joints that are taken apart first: ids or names. Default: none.
    #[serde(default)]
    #[schemars(length(max = MAX_LISTED))]
    pub release: Option<Vec<JointRef>>,
    /// How much room the parts need, in mm. With 0, the default, only an overlap fails.
    #[serde(default)]
    #[schemars(range(min = 0.0, max = MAX_CLEARANCE))]
    pub clearance: Option<f64>,
    /// How exactly the ways are followed, in mm. From 0.00001; default: 0.01.
    #[serde(default)]
    #[schemars(range(min = MIN_GAP_TOLERANCE, max = MAX_GAP_TOLERANCE))]
    pub gap_tolerance: Option<f64>,
    /// How long the search may take, in seconds, above 0 and at most 3600; one delay takes a tenth of it
    /// at most. Default: 60 (10 in a browser).
    #[serde(default)]
    #[schemars(extend("exclusiveMinimum" = 0), range(max = MAX_BUDGET_S))]
    pub budget_s: Option<f64>,
}

/// What a search came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DelayOutcome {
    /// With `earliest` the schedule is free.
    Found,
    /// None of the delays tried is known to be free. There may be one all the same.
    Undecided,
}

/// What `inspect.find_motion_delay` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FoundMotionDelay {
    pub result: DelayOutcome,
    /// The least delay tried that is free, in seconds. `null` when none was found.
    pub earliest: Option<f64>,
    /// The runs of delays tried one after the other that are all free, as `[first, last]`, in seconds.
    /// Each was checked; what lies between two of them was not.
    pub free: Vec<[f64; 2]>,
    /// The delays tried, in order.
    pub tried: Vec<DelayTried>,
    /// How many more there were that the time did not reach. Absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_tried: Option<usize>,
    /// The schedule with `earliest`, as `inspect.motion_timing` tells it. `null` when none was found.
    pub schedule: Option<ScheduleResult>,
    /// The movers, and how they were followed.
    pub movers: Vec<MoverInfo>,
    /// The joints that `release` took apart. Absent when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub released_joints: Vec<NamedJoint>,
    /// The pairs declared intended that `schedule` was not checked for. Absent when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub intended: Vec<super::motion_analysis::DeclaredPair>,
    /// How the search ended, in words.
    pub checked: String,
    /// How many gaps were measured.
    pub measurements: usize,
    /// How long it took (ms).
    pub elapsed_ms: f64,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One delay that was tried.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct DelayTried {
    /// The delay, in seconds.
    pub start: f64,
    pub result: TimingOutcome,
    /// When something fails with it, in seconds of the schedule's clock, and which pair. Absent when
    /// nothing is known to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub b: Option<String>,
}
