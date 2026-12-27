//! Contracts and result types for the commands in `cmd/pulleys.rs`: timing-belt pulleys (#20116).

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::Serialize;

/// The belt profile a pulley fits.
#[derive(Debug, solidcraft_derive::DeserializePath, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum BeltProfile {
    /// GT2, 2 mm pitch.
    Gt2,
    /// HTD 3M, 3 mm pitch.
    Htd3m,
    /// HTD 5M, 5 mm pitch.
    Htd5m,
}

/// Insert a timing-belt pulley as a new component at the origin, its axis along Z. One undo step.
#[derive(Debug, solidcraft_derive::DeserializePath, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PulleyInsertParams {
    pub profile: BeltProfile,
    /// The number of grooves.
    #[schemars(range(min = 10, max = 200))]
    pub teeth: u32,
    /// The belt's width in mm (default 6 for gt2, 9 for htd3m, 15 for htd5m). The toothed part is
    /// 1 mm wider so the belt runs free.
    #[serde(default)]
    #[schemars(range(min = 1.0, max = 100.0))]
    pub belt_width: Option<f64>,
    /// A flange at each end to keep the belt on (default true).
    #[serde(default)]
    pub flanges: Option<bool>,
    #[serde(default)]
    #[schemars(schema_with = "bore_diameter_schema")]
    pub bore_diameter: Option<f64>,
    #[serde(default)]
    #[schemars(schema_with = "bore_offset_schema")]
    pub bore_offset: Option<f64>,
    /// The component's name (default: the pulley's, such as `GT2 Pulley 20T 6mm`).
    #[serde(default)]
    pub name: Option<String>,
}

/// More than 0 mm, as `pulley.insert` takes it; left out or `null`: no hole.
fn bore_diameter_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "An axle hole's diameter in mm, more than 0 (default: no hole).",
        "type": ["number", "null"],
        "exclusiveMinimum": 0
    })
}

/// Within ±160 mm (the largest pulley's grooves); `pulley.insert` also keeps the hole inside them.
fn bore_offset_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "The axle hole's centre along +X, in mm (default 0: on the axis). The hole, offset and radius together, must stay at least 0.5 mm inside the grooves' bottoms.",
        "type": ["number", "null"],
        "minimum": -160,
        "maximum": 160
    })
}

/// What `pulley.insert` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InsertedPulley {
    /// The new component's id.
    pub component: u64,
    /// Its occurrence's id.
    pub occurrence: u64,
    /// The component's name.
    pub name: String,
    /// The belt's pitch line: teeth × pitch / π (mm).
    pub pitch_diameter: f64,
    /// Across the lands between the grooves (mm).
    pub outside_diameter: f64,
    /// Along Z, flanges included (mm).
    pub width: f64,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
