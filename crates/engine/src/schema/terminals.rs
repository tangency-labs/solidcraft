//! Contract and reply types for `inspect.terminals` in `cmd/terminals.rs` (#32651).
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::types::StringList;
use crate::params;

/// The largest `max_area` a call takes (mm²).
pub const MAX_AREA: f64 = 1e6;
/// The default `max_area` (mm²): a pad, a pin's end or a small socket, not a part's own faces.
pub const DEFAULT_AREA: f64 = 25.0;
/// The largest `max_diameter` a call takes (mm).
pub const MAX_DIAMETER: f64 = 1000.0;
/// The default `max_diameter` (mm): pins and sockets up to M5 size.
pub const DEFAULT_DIAMETER: f64 = 5.0;

/// `max_area`: a number of mm² above 0, at most [`MAX_AREA`]; `null` is the default.
fn max_area<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        v => v
            .as_f64()
            .and_then(params::finite)
            .filter(|x| *x > 0.0 && *x <= MAX_AREA)
            .map(Some)
            .ok_or_else(|| D::Error::custom(format!("`max_area` must be a number of mm² above 0 and at most {MAX_AREA}"))),
    }
}

fn max_area_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["number", "null"], "exclusiveMinimum": 0, "maximum": MAX_AREA})
}

/// `max_diameter`: a number of mm above 0, at most [`MAX_DIAMETER`]; `null` is the default.
fn max_diameter<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        v => v
            .as_f64()
            .and_then(params::finite)
            .filter(|x| *x > 0.0 && *x <= MAX_DIAMETER)
            .map(Some)
            .ok_or_else(|| D::Error::custom(format!("`max_diameter` must be a number of mm above 0 and at most {MAX_DIAMETER}"))),
    }
}

fn max_diameter_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["number", "null"], "exclusiveMinimum": 0, "maximum": MAX_DIAMETER})
}

/// `inspect.terminals`: the pads, pins and sockets of bodies, found on their exact faces.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct TerminalsParams {
    /// The bodies to look at, by name (default: every solid body).
    #[serde(default)]
    pub bodies: Option<StringList>,
    /// The largest flat face that counts, in mm² (default 25): a terminal is small; a part's
    /// own faces are larger.
    #[serde(default, deserialize_with = "max_area")]
    #[schemars(schema_with = "max_area_schema")]
    pub max_area: Option<f64>,
    /// The widest round pin or socket that counts, in mm (default 5).
    #[serde(default, deserialize_with = "max_diameter")]
    #[schemars(schema_with = "max_diameter_schema")]
    pub max_diameter: Option<f64>,
}

/// A flat terminal face: a tip (bounded by convex edges only: a pad's top, a pin's end) or a
/// floor (concave edges only: a socket's or a pocket's floor).
#[derive(Debug, Serialize, JsonSchema)]
pub struct TerminalFace {
    /// The face, by its index on the body (`model.faces`).
    pub face: usize,
    /// The face's centre (the centroid of its area), world mm: where a wire or a probe goes. On an
    /// L-shaped or ring-shaped face it can lie outside the face; `point_inside` never does.
    pub center: [f64; 3],
    /// A point inside the face, world mm: anywhere in it, often near an edge.
    pub point_inside: [f64; 3],
    /// The face's outward unit normal: the way a wire or a plug comes to it.
    pub normal: [f64; 3],
    /// The face's area, mm².
    pub area_mm2: f64,
}

/// A whole round pin (a boss) or socket (a hole) of the body.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RoundTerminal {
    /// Its faces, by index on the body.
    pub faces: Vec<usize>,
    /// The point on its axis at its lower end along `axis`, world mm.
    pub origin: [f64; 3],
    /// Its unit axis.
    pub axis: [f64; 3],
    /// Its radius, mm.
    pub radius_mm: f64,
    /// Its length along the axis, mm.
    pub length_mm: f64,
}

/// One body's terminals.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BodyTerminals {
    pub body: String,
    /// Flat faces bounded by convex edges only, smallest first.
    pub tips: Vec<TerminalFace>,
    /// Flat faces bounded by concave edges only, smallest first.
    pub floors: Vec<TerminalFace>,
    /// Whole round bosses no wider than `max_diameter`.
    pub pins: Vec<RoundTerminal>,
    /// Whole round holes no wider than `max_diameter`.
    pub sockets: Vec<RoundTerminal>,
}

/// A body that was not read, and why.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TerminalsUnchecked {
    pub body: String,
    pub reason: String,
}

/// What `inspect.terminals` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Terminals {
    /// Each body read that has a terminal, in the design's body order.
    pub bodies: Vec<BodyTerminals>,
    /// The largest flat face that counted, mm².
    pub max_area_mm2: f64,
    /// The widest round pin or socket that counted, mm.
    pub max_diameter_mm: f64,
    /// Bodies not read: mesh bodies, which have no exact faces, and bodies the kernel refused.
    pub unchecked: Vec<TerminalsUnchecked>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
