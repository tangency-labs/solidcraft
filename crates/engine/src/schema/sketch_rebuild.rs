//! Contract and result type for Rebuild Spline, `cmd/sketch_rebuild.rs` (#34065).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::sketch_ends::SketchTarget;
use super::sketch_shapes::Created;

/// Rebuild a sketch spline in place with fewer control points.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RebuildParams {
    /// The sketch: its feature id or name. Default: the one being edited.
    #[serde(default)]
    pub sketch: Option<SketchTarget>,
    /// The spline to rebuild, by id.
    pub curve: String,
    /// The rebuilt spline's degree, a whole number from 1 to 9. Default: the spline's own (3 for
    /// a fit point spline).
    #[serde(default)]
    #[schemars(range(min = 1, max = 9))]
    pub degree: Option<u64>,
    /// How far the rebuilt spline may be from the old one at any point, in mm, from 0.0001 to
    /// 10. At least one of `tolerance` and `points` must be given.
    #[serde(default)]
    #[schemars(range(min = 0.0001, max = 10.0))]
    pub tolerance: Option<f64>,
    /// The most control points the rebuilt spline may have (with `tolerance`), or the number it
    /// has (without): a whole number from 2 to 500.
    #[serde(default)]
    #[schemars(range(min = 2, max = 500))]
    pub points: Option<u64>,
}

/// What `sketch.spline.rebuild` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RebuildResult {
    /// The spline's id (unchanged).
    pub curve: String,
    /// How many control points the rebuilt spline has.
    pub points: usize,
    /// Its degree.
    pub degree: u8,
    /// The certified bound, in mm, of how far the rebuilt spline is from the old one anywhere.
    pub bound: f64,
    /// Whether the spline is closed.
    pub closed: bool,
    /// The ids of the old points that were removed (fit or control points, tangent handles).
    pub removed_points: Vec<String>,
    /// The ids of the constraints and dimensions removed with them.
    pub removed_constraints: Vec<String>,
    /// The ids of the circular sketch patterns about one of those points, released: their copies are
    /// ordinary geometry now, and no longer follow the pattern. Left out when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub released_patterns: Vec<String>,
    /// The sketch's solve: `{solved, dof}`.
    pub sketch: Value,
    /// Everything the call added to the sketch: `{points, curves, constraints, dimensions}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<Created>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
