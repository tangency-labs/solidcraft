//! Contract and reply types for `inspect.removal_path` in `cmd/removal_path.rs` (#44138), and the
//! waypoints of a route ([`Waypoint`]).

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::clearance::MAX_CLEARANCE;
use super::component::PlacementPose;
use super::motion::{ExcludeRef, JointRef, PartRef};
use super::sweep_clearance::{MAX_GAP_TOLERANCE, MIN_GAP_TOLERANCE, UncheckedPair};
use super::types::{Direction3, Move3, Point3, StringList};
use crate::params;

/// Most waypoints of one route.
pub const MAX_WAYPOINTS: usize = 100;
/// Most occurrences one route moves.
pub const MAX_MOVED: usize = 1000;
/// Most pairs `exclude_pairs`, and most joints `release`, lists.
pub const MAX_LISTED: usize = 10_000;
/// The largest turn of one waypoint, in degrees: any more comes by the same places again.
pub const MAX_TURN: f64 = 360.0;
/// `gap_tolerance` when it is left out (mm).
pub const DEFAULT_GAP_TOLERANCE: f64 = 0.01;
/// The longest a check may take (s).
pub const MAX_BUDGET_S: f64 = 3600.0;
/// Most waypoints a search puts a route together from.
pub const MAX_CHOICES: usize = 24;
/// Most legs of a route a search tries.
pub const MAX_LEGS: usize = 10;
/// `max_legs` when it is left out.
pub const DEFAULT_LEGS: usize = 4;
/// The longest `basis` that is read.
pub const MAX_BASIS: usize = 200;

/// The frame a waypoint is given in.
#[derive(Clone, Debug, PartialEq)]
pub enum WaypointFrame {
    World,
    /// An occurrence, by its id or name.
    Occurrence(Value),
}

impl<'de> Deserialize<'de> for WaypointFrame {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) if s == "world" => Ok(WaypointFrame::World),
            v @ (Value::String(_) | Value::Number(_)) => Ok(WaypointFrame::Occurrence(v)),
            _ => Err(D::Error::custom("must be `world`, or an occurrence's id or name")),
        }
    }
}

impl JsonSchema for WaypointFrame {
    fn schema_name() -> Cow<'static, str> {
        "WaypointFrame".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "`world`, or an occurrence's id (a number) or name.", "type": ["number", "string"]})
    }
}

/// `turn`: degrees, not 0 and at most [`MAX_TURN`] either way (`null` as left out).
fn turn<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        v => v
            .as_f64()
            .filter(|a| *a != 0.0 && a.abs() <= MAX_TURN)
            .map(Some)
            .ok_or_else(|| D::Error::custom(format!("`turn` must be a number of degrees, not 0, from -{MAX_TURN} to {MAX_TURN}"))),
    }
}

fn turn_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["number", "null"], "minimum": -MAX_TURN, "maximum": MAX_TURN, "not": {"enum": [0]}})
}

/// One leg of a route: a straight move (`move`), or a turn (`turn`) about the line through `pivot`
/// along `axis`. Give one of the two. The parts keep their places to each other.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Waypoint {
    /// A straight move from where the leg before it ends, `[x, y, z]` in mm along the axes of
    /// `frame`. Not zero.
    #[serde(default, rename = "move", skip_serializing_if = "Option::is_none")]
    pub slide: Option<Move3>,
    /// A turn from where the leg before it ends, in degrees, right-handed about `axis`: 90 about
    /// `[0, 0, 1]` takes X to Y, -90 takes Y to X. Not 0, and at most 360 either way.
    #[serde(default, deserialize_with = "turn", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "turn_schema")]
    pub turn: Option<f64>,
    /// With `turn`, and required then: the direction of the axis, in the axes of `frame`. Any
    /// length but 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis: Option<Direction3>,
    /// With `turn`: a point on the axis, in mm in `frame`. Default: the origin of `frame`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot: Option<Point3>,
    /// The frame `move`, `axis` and `pivot` are given in: `world`, or an occurrence, whose frame is
    /// taken where the occurrence is when the leg starts, so that of a part that moves goes with
    /// it. Default: `world`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<WaypointFrame>,
}

/// `route`: 1 to [`MAX_WAYPOINTS`] waypoints.
#[derive(Clone, Debug, PartialEq)]
pub struct Route(pub Vec<Waypoint>);

impl<'de> Deserialize<'de> for Route {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let wrong = || D::Error::custom(format!("must be a list of 1 to {MAX_WAYPOINTS} waypoints"));
        let Value::Array(list) = Value::deserialize(d)? else { return Err(wrong()) };
        if list.is_empty() || list.len() > MAX_WAYPOINTS {
            return Err(wrong());
        }
        let read = |(k, v): (usize, Value)| {
            let point = serde_json::from_value::<Waypoint>(v).map_err(|e| D::Error::custom(format!("waypoint {}: {e}", k + 1)))?;
            let wrong = |message: &str| Err(D::Error::custom(format!("waypoint {}: {message}", k + 1)));
            match (&point.slide, point.turn) {
                (Some(_), None) if point.axis.is_some() || point.pivot.is_some() => wrong("`axis` and `pivot` go with `turn`, not with `move`"),
                (None, Some(_)) if point.axis.is_none() => wrong("`turn` needs an `axis`"),
                (Some(_), None) | (None, Some(_)) => Ok(point),
                _ => wrong("give one of `move` and `turn`"),
            }
        };
        list.into_iter().enumerate().map(read).collect::<Result<_, _>>().map(Route)
    }
}

impl JsonSchema for Route {
    fn schema_name() -> Cow<'static, str> {
        "Route".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        json_schema!({"type": "array", "items": generator.subschema_for::<Waypoint>(), "minItems": 1, "maxItems": MAX_WAYPOINTS})
    }
}

/// An optional number (`null` as left out) from `min`, or above it where that is 0 and `above` is
/// set, to `max`.
macro_rules! optional_in {
    ($read:ident, $schema:ident, $key:literal, $min:expr, $max:expr, $above:expr) => {
        fn $read<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
            match Value::deserialize(d)? {
                Value::Null => Ok(None),
                v => v.as_f64().and_then(params::finite).filter(|x| ($min..=$max).contains(x) && (!$above || *x > 0.0)).map(Some).ok_or_else(|| {
                    let from = if $above { "above 0 and at most".to_string() } else { format!("from {} to", $min) };
                    D::Error::custom(format!("`{}` must be a number {from} {}", $key, $max))
                }),
            }
        }

        fn $schema(_: &mut SchemaGenerator) -> Schema {
            if $above {
                json_schema!({"type": ["number", "null"], "exclusiveMinimum": 0, "maximum": $max})
            } else {
                json_schema!({"type": ["number", "null"], "minimum": $min, "maximum": $max})
            }
        }
    };
}

optional_in!(clearance, clearance_schema, "clearance", 0.0, MAX_CLEARANCE, false);
optional_in!(gap_tolerance, gap_tolerance_schema, "gap_tolerance", MIN_GAP_TOLERANCE, MAX_GAP_TOLERANCE, false);
optional_in!(budget_s, budget_s_schema, "budget_s", 0.0, MAX_BUDGET_S, true);

/// Whether one part, or several held together as one, can be taken out of the design, or put in,
/// along a route of straight moves and turns. The route is played on a copy: the design, its undo
/// steps and its placements stay as they are. Every pair of a moving and a standing body is
/// followed over the whole of each leg, not only at its ends, on exact faces.
///
/// Everything not in `occurrences` stands still, and joints are kept: one between a part that
/// moves and one that does not stops the route where it does not allow it, unless `release` names
/// it. A grounded part is never moved.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RemovalPathParams {
    /// The occurrences that move, held together as one: ids or names, at least one. What is inside
    /// them moves with them. One that is grounded, or held by a rigid group or a linked subassembly,
    /// is refused.
    #[schemars(length(min = 1, max = MAX_MOVED))]
    pub occurrences: Vec<PartRef>,
    /// The legs of the way, in order, from where the parts are in the design.
    pub route: Route,
    /// Play the route backwards, from its end to where the parts are in the design: the way a part
    /// is put in along the route that takes it out. The waypoints are still given forwards.
    /// Default: false.
    #[serde(default)]
    pub reverse: Option<bool>,
    /// What the parts are checked against: bodies, or occurrences (each means the bodies under it),
    /// by name. Default: every other body.
    #[serde(default)]
    pub against: Option<StringList>,
    /// Pairs that are not checked: `[a, b]`, each an occurrence id or name (all bodies under it) or
    /// a placed body name, such as a pin pressed into its hole, which overlaps it from the start.
    /// Default: none.
    #[serde(default)]
    #[schemars(length(max = MAX_LISTED))]
    pub exclude_pairs: Option<Vec<[ExcludeRef; 2]>>,
    /// Joints that are taken apart first: ids or names. Default: none, every joint is kept.
    #[serde(default)]
    #[schemars(length(max = MAX_LISTED))]
    pub release: Option<Vec<JointRef>>,
    /// How much room the parts need, in mm: a pair that comes closer than this stops them. With 0,
    /// the default, only an overlap does: a part may slide along another.
    #[serde(default, deserialize_with = "clearance")]
    #[schemars(schema_with = "clearance_schema")]
    pub clearance: Option<f64>,
    /// How exactly the way is followed, in mm: where the parts are stopped is known to this, and a
    /// pass that goes below `clearance` by less than half of it on a stretch no longer than it may
    /// be missed. A smaller one takes longer. From 0.00001; default: 0.01.
    #[serde(default, deserialize_with = "gap_tolerance")]
    #[schemars(schema_with = "gap_tolerance_schema")]
    pub gap_tolerance: Option<f64>,
    /// How long the check may take, in seconds, above 0 and at most 3600. What it did not come to by
    /// then is told in `unsettled`. Default: 60 (10 in a browser).
    #[serde(default, deserialize_with = "budget_s")]
    #[schemars(schema_with = "budget_s_schema")]
    pub budget_s: Option<f64>,
    /// The `basis` of an earlier reply to the same call. Nothing is checked then: `result` says
    /// whether that reply still holds (`unchanged`) or the design has changed since in something it
    /// depends on (`outdated`).
    #[serde(default)]
    pub basis: Option<String>,
}

/// What a route, or one leg of it, came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Nothing stops the parts, from one end to the other and everywhere between, to
    /// `gap_tolerance`.
    Free,
    /// Something stops them: `blocked_by`.
    Blocked,
    /// Nothing is known to stop them, but not all of the way is settled: `unsettled` says where
    /// and why. This is not a free way.
    Undecided,
    /// Of a leg: it was not looked at, because the parts are stopped before it.
    NotPlayed,
    /// With `basis`: the earlier reply still holds.
    Unchanged,
    /// With `basis`: the design has changed in something the earlier reply depends on.
    Outdated,
}

/// What a position on a leg is given in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LegUnit {
    /// The way along a straight move, in mm from its start.
    Mm,
    /// The angle of a turn, in degrees from its start, below 0 for a turn that is.
    Degrees,
}

/// What `inspect.removal_path` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RemovalPath {
    /// Whether the way is free. Only `free` says so.
    pub result: Outcome,
    /// The parts that move. `id` is the occurrence's own and stays the same when the design is
    /// saved and opened again.
    pub occurrences: Vec<MovedPart>,
    /// The route was played backwards.
    pub reversed: bool,
    /// What stops the parts first, in the order the route is played. `null` when nothing is known
    /// to.
    pub blocked_by: Option<Block>,
    /// The stretches where it is not known whether the parts pass, in the order they are played, up
    /// to where the parts are stopped. At most 100. Empty when there is none.
    pub unsettled: Vec<Unsettled>,
    /// How many of those there are more than `unsettled` lists. Absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsettled_more: Option<usize>,
    /// The pairs the way can bring together that could not be measured somewhere on it, such as one
    /// with an open surface. They are not known to be clear, and their stretches are in `unsettled`.
    /// One that the way stays clear of is not listed. Absent when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unchecked: Vec<UncheckedPair>,
    /// The least room the parts have on the legs they get through: the pair that comes nearest.
    /// `null` when there is no such leg or no pair.
    pub min_clearance: Option<Nearest>,
    /// The legs, in the order of `route`. Absent with `basis`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub legs: Vec<LegResult>,
    /// The joints between a part that moves and one that does not, which the route has to keep to.
    /// Absent when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_joints: Vec<NamedJoint>,
    /// Those that `release` took apart. Absent when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub released_joints: Vec<NamedJoint>,
    /// The pairs declared intended, for the session (`inspect.interference`'s `exclude_pairs` with a
    /// reason) or saved in the design (`assembly.intended_contact.add`): not checked, as those of
    /// `exclude_pairs`. Absent when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub intended: Vec<super::motion_analysis::DeclaredPair>,
    /// What the reply rests on, in words: how exactly the way was followed, and what was left out.
    pub checked: String,
    /// What the reply depends on, to give back as `basis`: the parts and the bodies they are checked
    /// against, with their shapes and places, the joints, and the call itself. It changes with any of
    /// them. `null` where that cannot be told: check again then.
    pub basis: Option<String>,
    /// How many gaps were measured.
    pub measurements: usize,
    /// How long it took (ms).
    pub elapsed_ms: f64,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A part that moves.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct MovedPart {
    /// The occurrence's id.
    pub id: u64,
    /// Its name.
    pub name: String,
}

/// A joint of the design.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct NamedJoint {
    /// The joint's id.
    pub id: u64,
    /// Its name.
    pub name: String,
}

/// What stops the parts, and where.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct Block {
    /// The leg, 1 for the first of `route`.
    pub leg: usize,
    /// The first position on the leg that they cannot take, to `gap_tolerance`.
    pub at: f64,
    /// The last one before it that they can: `at` itself where they cannot even start the leg.
    pub clear_to: f64,
    /// How much of the leg they get through, however it is played: 0 or more.
    pub travelled: f64,
    /// What `at`, `clear_to` and `travelled` are in.
    pub unit: LegUnit,
    /// The body of a moving part that runs into `b`, or comes closer to it than `clearance`. Absent
    /// where a joint stops the parts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a: Option<String>,
    /// The body that stands in the way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub b: Option<String>,
    /// The joint that does not let them go on. Absent where a body stops them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joint: Option<NamedJoint>,
    /// False where the pair was measured on the triangles of a mesh body. Absent where a joint stops
    /// them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exact: Option<bool>,
    /// What stops them, in words.
    pub reason: String,
}

/// A stretch of a leg where it is not known whether the parts pass.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct Unsettled {
    /// The leg, 1 for the first of `route`.
    pub leg: usize,
    /// Where the stretch starts and ends on the leg, in the order it is played.
    pub from: f64,
    pub to: f64,
    /// What `from` and `to` are in.
    pub unit: LegUnit,
    /// The pair it is about. Absent where it is about a joint, or about all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub b: Option<String>,
    /// The joint it is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joint: Option<NamedJoint>,
    /// Why it is not known.
    pub reason: String,
}

/// Where a pair comes nearest.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct Nearest {
    /// The least gap measured, in mm.
    pub distance: f64,
    /// No pair that was checked comes nearer than this on these legs, in mm: within `gap_tolerance` of
    /// `distance` where the search came to an end, and 0 with a pair that could not be measured.
    pub at_least: f64,
    /// The body that moves, and the one it comes near to.
    pub a: String,
    pub b: String,
    /// The leg, 1 for the first of `route`, and the position on it.
    pub leg: usize,
    pub at: f64,
    /// What `at` is in.
    pub unit: LegUnit,
    /// The nearest points there, on `a` and on `b`, in world coordinates. Absent when not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<[f64; 3]>,
    /// False where it was measured on the triangles of a mesh body.
    pub exact: bool,
}

/// What one leg came to.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct LegResult {
    /// The leg, 1 for the first of `route`.
    pub leg: usize,
    /// How long it is: mm of a straight move, or the degrees of a turn, below 0 for one that is.
    pub length: f64,
    /// What `length` is in.
    pub unit: LegUnit,
    pub result: Outcome,
    /// The least gap on it, in mm. Absent when it was not looked at, when the parts are stopped on
    /// it, or when there is no pair.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_clearance: Option<f64>,
    /// How the parts have been moved, in the world, at the end of the leg as `route` gives it, from
    /// where the design has them: what `occurrence.move` takes as `matrix` with `space` `world`. For
    /// showing the way; it proves nothing of it.
    pub moved: PlacementPose,
}

/// `legs` of a search: 1 to [`MAX_CHOICES`] waypoints.
#[derive(Clone, Debug, PartialEq)]
pub struct Choices(pub Vec<Waypoint>);

impl<'de> Deserialize<'de> for Choices {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let Route(legs) = Route::deserialize(d)?;
        if legs.len() > MAX_CHOICES { Err(D::Error::custom(format!("must be a list of 1 to {MAX_CHOICES} waypoints"))) } else { Ok(Choices(legs)) }
    }
}

impl JsonSchema for Choices {
    fn schema_name() -> Cow<'static, str> {
        "Choices".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        json_schema!({"type": "array", "items": generator.subschema_for::<Waypoint>(), "minItems": 1, "maxItems": MAX_CHOICES})
    }
}

/// Looks for a route that takes a part, or several held together as one, out of the design: the legs
/// given are put one after the other in every order, the shortest routes first, and each is checked as
/// `inspect.removal_path` checks it. On a copy: the design, its undo steps and its placements stay as
/// they are.
///
/// The search is bounded by the legs, their number and the time. When it ends without a route, that is
/// not a proof that there is none: `result` is `undecided`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct FindRemovalPathParams {
    /// The occurrences that move, held together as one: ids or names, at least one. What is inside
    /// them moves with them. One that is grounded, or held by a rigid group or a linked subassembly,
    /// is refused.
    #[schemars(length(min = 1, max = MAX_MOVED))]
    pub occurrences: Vec<PartRef>,
    /// The legs a route may be put together from: 1 to 24, each as often as it is needed, such as a
    /// move of 10 mm each way along an axis and a quarter turn each way about it.
    pub legs: Choices,
    /// The direction the parts are to come out in, in world coordinates. They are out where all of
    /// them is past everything they are checked against, that way, told by the boxes around the
    /// bodies.
    pub out: Direction3,
    /// Most legs of a route, 1 to 10. Default: 4. Each more takes many times as long.
    #[serde(default)]
    #[schemars(range(min = 1, max = MAX_LEGS))]
    pub max_legs: Option<usize>,
    /// What the parts are checked against: bodies, or occurrences (each means the bodies under it),
    /// by name. Default: every other body.
    #[serde(default)]
    pub against: Option<StringList>,
    /// Pairs that are not checked: `[a, b]`, each an occurrence id or name (all bodies under it) or
    /// a placed body name. Default: none.
    #[serde(default)]
    #[schemars(length(max = MAX_LISTED))]
    pub exclude_pairs: Option<Vec<[ExcludeRef; 2]>>,
    /// Joints that are taken apart first: ids or names. Default: none, every joint is kept.
    #[serde(default)]
    #[schemars(length(max = MAX_LISTED))]
    pub release: Option<Vec<JointRef>>,
    /// How much room the parts need, in mm. With 0, the default, only an overlap stops them.
    #[serde(default, deserialize_with = "clearance")]
    #[schemars(schema_with = "clearance_schema")]
    pub clearance: Option<f64>,
    /// How exactly each leg is followed, in mm. From 0.00001; default: 0.01.
    #[serde(default, deserialize_with = "gap_tolerance")]
    #[schemars(schema_with = "gap_tolerance_schema")]
    pub gap_tolerance: Option<f64>,
    /// How long the search may take, in seconds, above 0 and at most 3600; one leg takes a tenth of
    /// it at most. Default: 60 (10 in a browser).
    #[serde(default, deserialize_with = "budget_s")]
    #[schemars(schema_with = "budget_s_schema")]
    pub budget_s: Option<f64>,
}

/// What a search came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SearchOutcome {
    /// `route` takes the parts out, and every leg of it is free.
    Found,
    /// No route was found. There may be one all the same.
    Undecided,
}

/// What `inspect.find_removal_path` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FoundRemovalPath {
    /// Whether a route was found.
    pub result: SearchOutcome,
    /// The parts that move.
    pub occurrences: Vec<MovedPart>,
    /// The route, as `inspect.removal_path` takes it: none with fewer legs was found free. `null` when
    /// none was found. Empty where the parts are out as the design has them.
    #[schemars(with = "Option<Vec<Waypoint>>")]
    pub route: Option<Vec<Value>>,
    /// The least room the parts have on it. `null` without a route, or when there is no pair.
    pub min_clearance: Option<Nearest>,
    /// How many legs were checked.
    pub legs_checked: usize,
    /// How many of them stop the parts.
    pub legs_blocked: usize,
    /// How many of them were not settled. No route goes over one of these.
    pub legs_unsettled: usize,
    /// How the search ended, in words.
    pub checked: String,
    /// The joints between a part that moves and one that does not, which the route has to keep to.
    /// Absent when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_joints: Vec<NamedJoint>,
    /// Those that `release` took apart. Absent when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub released_joints: Vec<NamedJoint>,
    /// The pairs declared intended that `route` was not checked for, as `inspect.removal_path` gives them.
    /// Absent when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub intended: Vec<super::motion_analysis::DeclaredPair>,
    /// How many gaps were measured.
    pub measurements: usize,
    /// How long it took (ms).
    pub elapsed_ms: f64,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
