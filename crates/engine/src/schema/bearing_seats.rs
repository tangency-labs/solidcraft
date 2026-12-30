//! Commands for comparing sections of bearing seats in a point cloud.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// All axes are normal to the selected datum. Only their positions differ.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Relation {
    /// One projected centre.
    #[default]
    Shared,
    /// Separate projected centres.
    Parallel,
    /// Two centres, opposite about the projected midpoint.
    Symmetric,
}

/// Source indices are zero-based, before any display filtering.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Fit {
    /// Number returned by pointcloud.insert.
    pub cloud: u64,
    /// Indices on the mounting face.
    pub plane: Vec<usize>,
    /// One circular cross section per seat, in user order.
    pub seats: Vec<Vec<usize>>,
    /// Explicit omissions from the above regions.
    #[serde(default)]
    pub exclude: Vec<usize>,
    /// Lock the fitted datum. Default to one axis normal to it.
    #[serde(default)]
    pub relation: Relation,
    /// Required for symmetry only, in design coordinates (mm).
    pub midpoint: Option<[f64; 3]>,
    /// Fit a common radius across all seat samples.
    #[serde(default)]
    pub equal_size: bool,
    /// Explicit trial diameter for all seats. Holds the constrained axes fixed.
    pub nominal_diameter_mm: Option<f64>,
    /// Inclusive band on absolute residuals.
    #[schemars(range(min = 0.0001, max = 1000.0))]
    pub tolerance_mm: f64,
}

/// Apply one exact preview or replace the earlier fit of a sketch in place.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Apply {
    pub fit: Fit,
    /// Token from scan.fit. Changes to the request or scan invalidate it.
    pub preview: String,
    /// Existing fit sketch. Omit to create geometry.
    pub refit: Option<u64>,
    /// Acknowledge the reasons in the report before applying weak evidence.
    #[serde(default)]
    pub accept_weak: bool,
}

/// The fitted sketch's timeline id.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReportParams {
    pub sketch: u64,
}

/// One original sample, with its signed error.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Worst {
    pub index: usize,
    pub point_mm: [f64; 3],
    pub error_mm: f64,
}

/// Plane offsets or radial errors. Positive radial errors are outside.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Errors {
    pub samples: usize,
    pub within_tolerance: usize,
    pub rms_mm: f64,
    pub max_abs_mm: f64,
    pub worst: Vec<Worst>,
}

/// An infinite cylinder and its fit on one section.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Cylinder {
    pub origin_mm: [f64; 3],
    pub axis: [f64; 3],
    pub diameter_mm: f64,
    pub errors: Errors,
}

/// Compare the independent section, datum normal, joint fit and requested size.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Comparison {
    pub excluded: Vec<usize>,
    /// Weak measurement support, independent of the chosen tolerance outcome.
    pub weak: bool,
    pub tilt_deg: f64,
    pub span_deg: f64,
    pub arc_depth_mm: f64,
    pub radius_noise_factor: f64,
    pub section_plane_rms_mm: f64,
    pub warnings: Vec<String>,
    pub measured: Cylinder,
    pub perpendicular: Cylinder,
    pub constrained: Cylinder,
    pub nominal: Option<Cylinder>,
}

/// Totals include each datum point once.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Total {
    pub samples: usize,
    pub within_tolerance: usize,
    pub max_abs_mm: f64,
}

/// A snapshot of the evidence. It is never a source of inputs to a rebuild.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Report {
    /// Parameter diagnostics when the caller uses warning mode.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
    pub fit: Fit,
    pub source: String,
    pub preview: String,
    /// Placement in the design, stored column-major like the source point cloud.
    pub placement: [[f64; 4]; 4],
    pub source_origin_mm: [f64; 3],
    pub source_units: String,
    pub source_up: String,
    pub source_points: u64,
    pub retained_points: usize,
    pub datum_origin_mm: [f64; 3],
    pub datum_normal: [f64; 3],
    pub datum_errors: Errors,
    pub datum_excluded: Vec<usize>,
    pub seats: Vec<Comparison>,
    pub constrained: Total,
    pub nominal: Option<Total>,
    /// Two different radii at different stations could also be a taper.
    pub possible_taper_half_angle_deg: Option<f64>,
    pub weak: bool,
    pub warnings: Vec<String>,
}

/// Accepted values and the ordinary timeline features they created.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Applied {
    /// Parameter diagnostics when the caller uses warning mode.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
    pub datum: u64,
    pub sketch: u64,
    pub axes: Vec<u64>,
    pub diameter_parameters: Vec<String>,
    pub stale_source: bool,
    pub geometry_changed: bool,
    pub report: Report,
}
