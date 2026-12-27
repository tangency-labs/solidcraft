//! Contracts and result types for crates/engine-cam (`solid.cam`): parametric multi-stage radial lift cams (#24700).

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::Deserialize;

/// Radial follower lift law for one angular stage.
#[derive(Clone, Copy, Debug, Deserialize, solidcraft_derive::SerializeJson, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CamLiftLaw {
    /// Constant lift (zero velocity and acceleration).
    Dwell,
    /// Constant radial velocity (Archimedean spiral).
    Linear,
    /// Simple harmonic motion.
    Harmonic,
    /// Cycloidal displacement (zero velocity and acceleration at stage boundaries).
    Cycloidal,
}

/// Origin plane on which the cam profile sketch is placed.
#[derive(Clone, Copy, Debug, Default, Deserialize, solidcraft_derive::SerializeJson, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub enum CamPlane {
    /// World XY plane (axis along +Z).
    #[default]
    XY,
    /// World XZ plane (axis along -Y).
    XZ,
    /// World YZ plane (axis along +X).
    YZ,
}

/// One ordered angular stage of a parametric radial lift cam.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct CamStageParam {
    /// Motion law for this stage (`dwell`, `linear`, `harmonic`, `cycloidal`).
    pub law: CamLiftLaw,
    /// Angular sweep in degrees (`> 0`, all stages must sum to 360).
    #[schemars(schema_with = "positive_sweep_schema")]
    pub sweep_deg: f64,
    /// Radial lift above the base circle at the end of this stage (mm).
    pub end_lift: f64,
    /// Optional radial lift at the start of this stage (mm). Defaults to the previous stage's
    /// `end_lift`, or `0.0` for the first stage.
    #[serde(default)]
    pub start_lift: Option<f64>,
}

/// Parameters for `solid.cam`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct CamParams {
    /// Base circle radius `R0` of the cam surface at zero lift (mm, `> 0`, `<= 10000`).
    #[schemars(schema_with = "positive_radius_schema")]
    pub base_radius: f64,
    /// Follower roller radius `r_f` in mm (`>= 0`, default `0` for knife-edge follower).
    #[serde(default)]
    #[schemars(schema_with = "roller_radius_schema")]
    pub roller_radius: Option<f64>,
    /// Ordered angular stages whose sweeps sum to 360 degrees (1..=64 stages).
    pub stages: Vec<CamStageParam>,
    /// Optional extrusion thickness in mm (`> 0`). When provided, extrudes the closed cam sketch
    /// into a solid body; when omitted, creates the closed cam profile sketch only.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub thickness: Option<f64>,
    /// Optional coaxial through-bore diameter in mm (`> 0`, requires `thickness`). Must leave at
    /// least 0.5 mm wall inside the minimum cam surface radius.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub bore_diameter: Option<f64>,
    /// Sketch plane (`XY`, `XZ`, or `YZ`; default `XY`).
    #[serde(default)]
    pub plane: Option<CamPlane>,
    /// Plane offset along the plane normal in mm (default `0`).
    #[serde(default)]
    pub offset: Option<f64>,
    /// Maximum spline fit deviation from the exact cam profile in mm (`0.0001..=10`, default `0.01`).
    #[serde(default)]
    #[schemars(schema_with = "fit_tolerance_schema")]
    pub fit_tolerance: Option<f64>,
    /// Number of exact profile samples generated per stage (`8..=360`, default `36`).
    #[serde(default)]
    #[schemars(range(min = 8, max = 360))]
    pub samples_per_stage: Option<usize>,
    /// Optional base name for the created sketch and solid body.
    #[serde(default)]
    pub name: Option<String>,
}

fn positive_radius_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Base circle radius R0 of the cam surface at zero lift in mm (> 0, <= 10000).",
        "type": "number",
        "exclusiveMinimum": 0,
        "maximum": 10000
    })
}

fn roller_radius_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Translating follower roller radius in mm (>= 0, default 0 for a knife-edge follower).",
        "type": ["number", "null"],
        "minimum": 0,
        "maximum": 10000
    })
}

fn positive_sweep_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Angular sweep of this stage in degrees (> 0, <= 360).",
        "type": "number",
        "exclusiveMinimum": 0,
        "maximum": 360
    })
}

fn optional_positive_mm_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "type": ["number", "null"],
        "exclusiveMinimum": 0,
        "maximum": 10000
    })
}

fn fit_tolerance_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Spline fitting tolerance in mm from 0.0001 to 10 (default 0.01).",
        "type": ["number", "null"],
        "minimum": 0.0001,
        "maximum": 10
    })
}

/// Analytical kinematic report for one stage of the generated cam.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct CamStageReport {
    /// Motion law of this stage.
    pub law: CamLiftLaw,
    /// Stage start angle in degrees.
    pub start_angle_deg: f64,
    /// Stage end angle in degrees.
    pub end_angle_deg: f64,
    /// Radial lift at stage start (mm).
    pub start_lift: f64,
    /// Radial lift at stage end (mm).
    pub end_lift: f64,
    /// Peak effective lever radius `max |dR/dtheta|` in this stage (mm/rad).
    pub max_lever_radius: f64,
    /// Peak pressure angle `max |atan(R'/R_p)|` in this stage (degrees).
    pub max_pressure_angle_deg: f64,
    /// Minimum convex pitch-curve radius of curvature in this stage (mm), if any point is convex.
    pub min_curvature_radius: Option<f64>,
    /// Whether `dR/dtheta` is C1-continuous across the entry boundary of this stage.
    pub c1_entry: bool,
}

/// Result returned by `solid.cam`.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct CamResult {
    /// Feature id of the created closed cam profile sketch.
    pub sketch: u64,
    /// Name of the extruded solid body when `thickness` was supplied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// Exact B-rep volume of the extruded cam body in mm^3, when extruded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_mm3: Option<f64>,
    /// Exact B-rep surface area of the extruded cam body in mm^2, when extruded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area_mm2: Option<f64>,
    /// Base circle radius `R0` (mm).
    pub base_radius: f64,
    /// Follower roller radius `r_f` (mm).
    pub roller_radius: f64,
    /// Maximum follower lift across the full 360-degree cycle (mm).
    pub max_lift: f64,
    /// Minimum follower lift across the full 360-degree cycle (mm).
    pub min_lift: f64,
    /// Overall peak effective lever radius `max |dR/dtheta|` (mm/rad).
    pub max_lever_radius: f64,
    /// Overall peak pressure angle (degrees).
    pub max_pressure_angle_deg: f64,
    /// Minimum convex pitch-curve radius of curvature over the full cycle (mm).
    pub min_curvature_radius: f64,
    /// Whether every stage boundary and the 360-degree seam are C0-continuous.
    pub c0_continuous: bool,
    /// Whether every stage boundary and the 360-degree seam are C1-continuous in `dR/dtheta`.
    pub c1_continuous: bool,
    /// Number of spline curves created in the profile sketch.
    pub profile_curves: usize,
    /// Maximum fitting deviation between the fitted spline(s) and exact sampled cam points (mm).
    pub fit_deviation_mm: f64,
    /// Per-stage kinematic reports in input order.
    pub stages: Vec<CamStageReport>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
