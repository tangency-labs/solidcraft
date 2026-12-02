//! Contracts and reply types for Route Check in `cmd/route_check.rs` (part of #24253). A route is
//! the ordered anchors a cable, hose or wire runs between; the check reports what the motion asks
//! of it: the length the route needs at every pose, and the turn at each anchor the route bends
//! through.
//!
//! The anchors and the motion read as Motion Trace's point and motion, and whether an occurrence,
//! study or joint exists stays the handler's to check, as `motion_trace.rs` explains.

use schemars::{JsonSchema, Schema};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::motion::require;
use super::motion_play::{ContactStop, LoopStop};
use super::motion_trace::{TraceMotionParams, occurrence_schema, point_schema, some_occurrence, some_point};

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

/// The pose where the route is longest.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteWorst {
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
    /// The largest turn the route makes at the anchor over the motion, in degrees.
    pub max_deg: f64,
    /// The sample where that largest turn is.
    pub at_sample: usize,
    /// The bend radius the anchor allows, in mm, or `null`: none was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius_mm: Option<f64>,
    /// The length of the bend's arc at `radius_mm`, in mm, or `null` with it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arc_mm: Option<f64>,
    /// How far the bend's arc reaches from the corner it rounds, in mm, or `null` with it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bulge_mm: Option<f64>,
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
    pub worst: RouteWorst,
    /// The turn at each anchor the route bends through: every anchor but the first and last.
    pub turns: Vec<RouteTurn>,
    /// The sample where the motion stopped short, or `null`: the check ends there.
    pub stopped_at: Option<usize>,
    /// Where a loop stopped the joints, or `null`.
    pub stopped_by_loop: Option<LoopStop>,
    /// Where contact stopped the joints, or `null`.
    pub stopped_by_contact: Option<ContactStop>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[cfg(test)]
#[path = "route_check_tests.rs"]
mod tests;
