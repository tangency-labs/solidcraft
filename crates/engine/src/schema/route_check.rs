//! Contracts and reply types for Route Check in `cmd/route_check.rs` (part of #24253). A route is
//! the ordered anchors a cable, hose or wire runs between; the check reports what the motion asks
//! of it: the length the route needs at every pose, the turn at each anchor the route bends
//! through, the slack loop a fixed cut length leaves, and the tube around the route's clearance
//! to chosen parts.
//!
//! The anchors and the motion read as Motion Trace's point and motion, and whether an occurrence,
//! study or joint exists stays the handler's to check, as `motion_trace.rs` explains.

use schemars::{JsonSchema, Schema};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::motion::PartRef;
use super::motion::require;
use super::motion_play::{ContactStop, LoopStop};
use super::motion_trace::{TraceMotionParams, occurrence_schema, point_schema, some_occurrence, some_point};
use super::types::present;

/// The most anchors a route lists, as `cmd/route_check.rs` checks.
pub const MAX_ANCHORS: usize = 64;

fn occurrence_and_point_required(schema: &mut Schema) {
    require(schema, "occurrence");
    require(schema, "point");
}

/// One anchor of a route: a point on a part, as Motion Trace's `occurrence` and `point`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = occurrence_and_point_required)]
pub struct RouteAnchorParam {
    // `occurrence` and `point` are optional in the type and required in the schema, as Motion
    // Trace's: left out, the handler refuses the call with its own message.
    #[serde(default, deserialize_with = "some_occurrence", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "occurrence_schema")]
    pub occurrence: Option<Value>,
    #[serde(default, deserialize_with = "some_point", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "point_schema")]
    pub point: Option<Value>,
    /// The smallest bend radius this anchor's bend allows, in mm (above 0). Default: `radius`.
    #[serde(default)]
    pub radius: Option<f64>,
}

/// Check a cable, hose or wire route along a motion, on a copy: the design is not changed.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RouteCheckParams {
    /// The route's anchors, in order along it: 2 to 64.
    pub anchors: Vec<RouteAnchorParam>,
    /// The smallest bend radius every anchor without its own allows, in mm (above 0).
    #[serde(default)]
    pub radius: Option<f64>,
    /// The cable's outside diameter, in mm (above 0). With it, the tube around the route is
    /// checked against the parts `against` lists. The parts the route's anchors sit on usually
    /// stay out of that list: the cable passes through their glands.
    #[serde(default)]
    pub od: Option<f64>,
    /// With `od`: the parts the tube is checked against, each with everything below it. Give it
    /// with `od`, or leave both out.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<PartRef>")]
    pub against: Option<Vec<PartRef>>,
    /// The length the cable is cut to, in mm (above 0). With it, the spare length at every pose
    /// is reported, and the deepest slack loop a span forms with it.
    #[serde(default)]
    pub cut_length: Option<f64>,
    /// With `od`: seconds the clearance check runs for, at most a day. Past them it stops with
    /// what it found, and the reply says where. Default: a work budget.
    #[serde(default)]
    pub budget_s: Option<f64>,
    #[serde(flatten)]
    pub motion: TraceMotionParams,
}

/// The route's length over the motion.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteLength {
    /// The smallest length the route needs, in mm.
    pub min_mm: f64,
    /// The largest length the route needs, in mm.
    pub max_mm: f64,
    /// How much the needed length changes over the motion, in mm: max − min, what every cycle
    /// flexes the cable by.
    pub swing_mm: f64,
}

/// A pose of the motion, by its sample, with the route's length there.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RoutePose {
    /// The sample, 0 first.
    pub sample: usize,
    /// The route's length there, in mm.
    pub length_mm: f64,
}

/// The turn at one anchor the route bends through.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteTurn {
    /// The anchor, by its place in `anchors` (0 first).
    pub anchor: usize,
    /// The largest turn the route makes at the anchor over the motion, in degrees: the change of
    /// travel direction, 0 for a route that runs straight through, 180 for one that folds back.
    pub max_deg: f64,
    /// The sample where that largest turn is.
    pub at_sample: usize,
    /// The bend radius the anchor allows, in mm, or `null`: none was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius_mm: Option<f64>,
    /// The length of the bend's arc at `radius_mm`, in mm, or `null` with it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arc_mm: Option<f64>,
    /// The bend's sagitta: how far the arc dips from the chord joining its ends, in mm — how
    /// much the bend cuts inside the polyline corner — or `null` with it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bulge_mm: Option<f64>,
}

/// The deepest slack loop the spare length of a `cut_length` cable can form.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteSlackLoop {
    /// The span the loop is deepest on: the anchors `span` and `span` + 1.
    pub span: usize,
    /// The pose the loop is deepest at.
    pub at_sample: usize,
    /// How far the loop reaches from the span's line, in mm.
    pub depth_mm: f64,
}

/// The tube around the route, nearest to the parts it was checked against. With `od` given it
/// is always present: a budget that stops the check before one measurement leaves the measured
/// fields `null` and says where it stopped.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteClearance {
    /// The smallest gap over the motion, in mm: the mesh distance less both chord tolerances, so
    /// it is never more than the real gap. `null`: the budget stopped before one measurement. A
    /// bend's outside is chorded across, short of the cable's real reach at a bend — the turn's
    /// `bulge_mm` gives the scale of that.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_mm: Option<f64>,
    /// The pose of the smallest gap, or `null` with `min_mm`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_sample: Option<usize>,
    /// The part the tube came nearest to, by name, or `null` with `min_mm`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    /// The nearest point on that part, world, in mm, or `null` with `min_mm`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
    /// The sample the check stopped at, or `null`: it ran to the end of the motion. Past the
    /// work or time budget it stops with what it found.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped_at: Option<usize>,
}

/// What `route.check` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteChecked {
    /// How many anchors the route lists.
    pub anchors: usize,
    /// How many samples were taken.
    pub samples: usize,
    /// The route's length at every sample, in mm.
    pub lengths_mm: Vec<f64>,
    /// The route's length envelope over the motion.
    pub length: RouteLength,
    /// The pose where the route is longest.
    pub worst: RoutePose,
    /// The pose where the route is shortest.
    pub shortest: RoutePose,
    /// The turn at each anchor the route bends through: every anchor but the first and last.
    pub turns: Vec<RouteTurn>,
    /// The sample where the motion stopped short, or `null`: the check ends there.
    pub stopped_at: Option<usize>,
    /// Where a loop stopped the joints, or `null`.
    pub stopped_by_loop: Option<LoopStop>,
    /// Where contact stopped the joints, or `null`.
    pub stopped_by_contact: Option<ContactStop>,
    /// With `cut_length`: the spare length at every sample, in mm (negative: the cable cannot
    /// reach that far).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub excess_mm: Option<Vec<f64>>,
    /// With `cut_length`: the deepest slack loop any span forms at any pose, every span checked
    /// as if it held all the spare length (the worst case), or `null`: no spare length anywhere.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slack_loop: Option<RouteSlackLoop>,
    /// With `od`: the tube's clearance to the parts `against` lists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clearance: Option<RouteClearance>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[cfg(test)]
#[path = "route_check_tests.rs"]
mod tests;
