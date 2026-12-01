//! Contracts and result types for the command in `cmd/assembly_stability.rs`.
//!
//! Units at the command surface are the design's own: mm and kg, angles in degrees.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::schema::types::IdOrName;

/// What `assembly.stability` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct StabilityParams {
    /// Where the assembly touches the ground, 2 to 16 contacts: {occurrence: id|name, point:
    /// [x,y,z]} (a point of that occurrence's own frame, moving with it) or {point: [x,y,z]}
    /// (world, mm). A wheel's contact is its own frame's [0, 0, −r].
    pub contacts: Vec<ContactParam>,
    /// A motion study: the margin at every sample of it (default: the pose now).
    #[serde(default)]
    pub study: Option<IdOrName>,
    /// Samples along the study (3…1000, default the study's steps + 1).
    #[serde(default)]
    pub samples: Option<f64>,
    /// A payload mass that joins the answer: {mass_kg, occurrence?, point} (the point in that
    /// occurrence's own frame when `occurrence` is given, else world, mm).
    #[serde(default)]
    pub payload: Option<PayloadParam>,
}

/// One place the assembly touches the ground.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ContactParam {
    /// The occurrence the contact belongs to: its `point` moves with it.
    #[serde(default)]
    pub occurrence: Option<IdOrName>,
    /// The contact point, mm: in the occurrence's own frame with `occurrence`, world without.
    pub point: [f64; 3],
}

/// A payload mass at a point.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct PayloadParam {
    /// Mass in kg (> 0).
    pub mass_kg: f64,
    /// The occurrence the payload sits on: its `point` moves with it.
    #[serde(default)]
    pub occurrence: Option<IdOrName>,
    /// Where the payload sits, mm: in the occurrence's own frame with `occurrence`, world
    /// without.
    #[serde(default)]
    pub point: Option<[f64; 3]>,
}

/// The tilt about an edge that tips the assembly.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, JsonSchema)]
pub struct TipInfo {
    /// The edge it tips about, ground mm.
    pub about: [[f64; 2]; 2],
    /// The tilt from vertical that puts the centre of mass over the edge, degrees.
    pub angle_deg: f64,
}

/// The margin at one sample of a study.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, JsonSchema)]
pub struct StabilitySample {
    /// The study step.
    pub step: f64,
    /// The centre of mass at the step, world mm.
    pub com: [f64; 3],
    /// The margin at the step, mm.
    pub margin_mm: f64,
    /// The centre of mass is inside the polygon at the step.
    pub stable: bool,
}

/// What `assembly.stability` returns.
#[derive(Clone, Debug, Default, PartialEq, Serialize, JsonSchema)]
pub struct StabilityResult {
    /// The assembly's mass, payload included, kg.
    pub mass_kg: f64,
    /// Its centre of mass, payload included, world mm.
    pub com: [f64; 3],
    /// The support polygon: the contacts' convex hull, counter-clockwise, ground mm.
    pub polygon: Vec<[f64; 2]>,
    /// The shortest distance from the centre of mass to an edge of the polygon, mm: negative
    /// when it lies outside.
    pub margin_mm: f64,
    /// The centre of mass lies inside the polygon.
    pub stable: bool,
    /// The tilt about the nearest edge that tips the assembly. Omitted when it is already
    /// outside, or its centre of mass is not above the contacts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tip: Option<TipInfo>,
    /// With a study: the margin at every sample.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub samples: Vec<StabilitySample>,
    /// Approximations made (two contacts standing on a line, contacts not level).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[cfg(test)]
#[path = "assembly_stability_tests.rs"]
mod tests;
