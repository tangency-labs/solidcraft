//! Contract and reply types for `inspect.fastener_checks` in `cmd/fastener_checks.rs` (#24216),
//! and the checks `parts.fastener` can add to its reply.

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::check::whole;
use super::socket_reach::{Blocker, Unchecked};
use super::types::StringList;
use crate::params;

/// Largest minimum edge distance asked for (mm).
pub const MAX_EDGE_DISTANCE: f64 = 10_000.0;

/// A minimum edge distance, as the handlers read it: `null` is left out, else a length in mm from
/// 0 to [`MAX_EDGE_DISTANCE`].
pub(super) fn min_edge_distance<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        v => v
            .as_f64()
            .and_then(params::finite)
            .filter(|x| *x >= 0.0 && *x <= MAX_EDGE_DISTANCE)
            .map(Some)
            .ok_or_else(|| D::Error::custom(whole(format!("`min_edge_distance_mm` must be a length in mm from 0 to {MAX_EDGE_DISTANCE}")))),
    }
}

pub(super) fn min_edge_distance_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Report a violation for a fastener whose hole lies nearer than this to the outside of the body it sits in, in mm (default: no limit, the distance is only reported).",
        "type": ["number", "null"],
        "minimum": 0,
        "maximum": MAX_EDGE_DISTANCE
    })
}

/// `inspect.fastener_checks`: for each placed standard fastener, the solid wall between its hole
/// and the outside of the body it sits in, and whether a tool can reach it.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct FastenerChecksParams {
    /// The fasteners to check, each a component or occurrence, by name or id (default: every
    /// placed standard part).
    #[serde(default)]
    pub fasteners: Option<StringList>,
    #[serde(default, deserialize_with = "min_edge_distance")]
    #[schemars(schema_with = "min_edge_distance_schema")]
    pub min_edge_distance_mm: Option<f64>,
    /// Also check that a socket or hex key can reach each fastener's head or drive along its axis
    /// (default false).
    #[serde(default)]
    pub check_tool_clearance: Option<bool>,
}

/// `inspect.fastener_checks`'s reply.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FastenerChecks {
    /// One entry per placed fastener, in the order of their occurrences.
    pub fasteners: Vec<FastenerCheck>,
    /// How many are in violation: a hole nearer the outside than `min_edge_distance_mm`, or a
    /// tool that is blocked.
    pub violations: usize,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One placed fastener's checks.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FastenerCheck {
    /// The fastener's name: its occurrence's, else its component's.
    pub fastener: String,
    pub component: u64,
    pub occurrence: u64,
    /// Where it is seated: the point of its axis on its seating plane (under a head, the bottom of
    /// a nut or washer; the top of a countersunk head), in world coordinates.
    pub position: [f64; 3],
    /// The unit direction of its axis, from the shank's tip toward the head.
    pub axis: [f64; 3],
    /// The body whose hole it sits in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// The diameter of the hole's narrowest bore, in mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hole_diameter_mm: Option<f64>,
    /// The thinnest solid wall around the hole: the shortest distance from the hole's faces to the
    /// host's nearest other face (its outer boundary or another hole), in mm. Not the floor under
    /// a blind hole.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edge_distance_mm: Option<f64>,
    /// Where the wall ends.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nearest_face: Option<NearestFace>,
    /// With `min_edge_distance_mm`: whether the wall is thinner than it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub violation: Option<bool>,
    /// Why no edge distance is given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unchecked: Option<String>,
    /// With `check_tool_clearance`: whether a tool reaches the fastener.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<ToolClearance>,
}

/// The face of the host the wall ends on.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct NearestFace {
    /// The host's name.
    pub body: String,
    /// The face's index in the host's face order, when it could be told.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face: Option<usize>,
    /// The nearest point on that face.
    pub point: [f64; 3],
    /// The nearest point on the hole.
    pub hole_point: [f64; 3],
}

/// Whether a tool can reach a fastener's head or drive.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToolClearance {
    /// The tool: `socket` (about a hex head or nut), `hex key` (into a socket in the head) or
    /// `none` (a part no tool turns, such as a washer or a pin: `clear` is then left out).
    pub tool: String,
    /// The tool's space is a cylinder about the fastener's axis this wide, in mm.
    pub diameter_mm: f64,
    /// And this long, in mm.
    pub length_mm: f64,
    /// Where the space starts, in world coordinates.
    pub origin: [f64; 3],
    /// The unit direction it runs: the way the head points.
    pub direction: [f64; 3],
    /// Whether nothing blocks the tool; left out when it could not be checked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clear: Option<bool>,
    /// Why, in words.
    pub reason: String,
    /// The bodies in the tool's space, the largest overlap first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked: Vec<Blocker>,
    /// Bodies not checked, with why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unchecked: Vec<Unchecked>,
}

#[cfg(test)]
#[path = "fastener_checks_tests.rs"]
mod tests;
