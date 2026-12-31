//! Contracts and result types for the surface analyses, the commands in
//! `cmd/surface_analysis.rs`; the handlers validate domain ranges.
use super::check::whole;
use super::types::LengthExpr;
use super::{AxisDir, Point3, present};
use cad_values::Vec3;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `true`, `false` or null, with the handler's message for anything else.
fn flag<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(b)),
        _ => Err(serde::de::Error::custom("must be true or false")),
    }
}

/// Say which view analysis is on (zebra, draft, overhang, curvature map, environment map,
/// accessibility, continuity, isocurves or curvature combs: one at a time), or turn it off.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct AnalysisParams {
    /// Turn the view analysis on now off.
    #[serde(default, deserialize_with = "flag")]
    pub off: Option<bool>,
}

/// What `inspect.analysis` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AnalysisState {
    /// The command id of the view analysis on (after `off`), or null when none is.
    pub active: Option<String>,
}

/// What Zebra's stripes follow.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ZebraPattern {
    /// Light bars reflected to the viewer: the stripes move over the model as the view turns.
    #[default]
    Reflection,
    /// Equal angles between the surface and the `light`: the stripes stay where they are on the
    /// model as the view turns.
    Isophote,
}

impl ZebraPattern {
    /// Whether this is the default, which replies leave out.
    pub(crate) fn is_reflection(&self) -> bool {
        *self == ZebraPattern::Reflection
    }
}

/// The light of Zebra's isophotes.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ZebraLight {
    /// The way to the light: X, Y, Z or a nonzero direction. A reply gives it normalised.
    #[serde(deserialize_with = "light_direction")]
    #[schemars(with = "AxisDir")]
    pub direction: [f64; 3],
}

impl ZebraLight {
    /// The pattern and light a Zebra Analysis shows, as replies give them.
    pub(crate) fn shown(light: Option<Vec3>) -> (ZebraPattern, Option<ZebraLight>) {
        let pattern = if light.is_some() { ZebraPattern::Isophote } else { ZebraPattern::Reflection };
        (pattern, light.map(|direction| ZebraLight { direction: direction.into() }))
    }
}

/// A light's direction, normalised.
fn light_direction<'de, D: serde::Deserializer<'de>>(d: D) -> Result<[f64; 3], D::Error> {
    let direction = crate::cmd::axis_dir_form(&Value::deserialize(d)?);
    direction.map(Into::into).map_err(|_| serde::de::Error::custom(whole("`light.direction` must be X, Y, Z or a non-zero [x, y, z]")))
}

/// The light, given as an object: a bare direction is refused by name, not read as the fields of
/// a light in their order.
fn light<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<ZebraLight>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        light @ Value::Object(_) => serde_json::from_value(light).map(Some).map_err(serde::de::Error::custom),
        _ => Err(serde::de::Error::custom("must be an object, such as {\"direction\": [0, 0, 1]}")),
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ZebraParams {
    /// Stripe frequency across the view, including fractional values. Default 12; 1…200.
    /// Isophotes: from facing the light to facing away from it.
    #[schemars(range(min = 1.0, max = 200.0))]
    pub stripes: Option<f64>,
    /// What the stripes follow. Default `reflection`.
    pub pattern: Option<ZebraPattern>,
    /// The light, for `pattern: isophote` only. Default +Z.
    #[serde(default, deserialize_with = "light")]
    pub light: Option<ZebraLight>,
    pub clear: Option<bool>,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DraftParams {
    /// Nonzero pull direction. Default +Z; normalised by the handler.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "AxisDir")]
    pub pull: Option<AxisDir>,
    /// Threshold in degrees, 0 inclusive to 90 exclusive. Default 1.
    pub angle: Option<f64>,
    pub clear: Option<bool>,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct OverhangParams {
    /// Build axis or nonzero build direction. Default +Z.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "AxisDir")]
    pub direction: Option<AxisDir>,
    /// Overhang limit in degrees from vertical, 0…90 inclusive. Default 45.
    #[schemars(range(min = 0.0, max = 90.0))]
    pub angle: Option<f64>,
    /// Additional angle a region may reach above the limit before being highlighted. Default 0.
    #[schemars(range(min = 0.0, max = 90.0))]
    pub angle_tolerance_deg: Option<f64>,
    /// Turn Overhang Analysis off.
    pub clear: Option<bool>,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct OverhangReportParams {
    /// Placed body name. Omit to measure all visible bodies together on one build plate.
    pub body: Option<String>,
    /// Build axis or nonzero build direction. Default +Z.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "AxisDir")]
    pub direction: Option<AxisDir>,
    /// Overhang limit in degrees from vertical, 0…90 inclusive. Default 45.
    #[schemars(range(min = 0.0, max = 90.0))]
    pub angle: Option<f64>,
    /// Additional angle a region may reach above the limit before being measured. Default 0.
    #[schemars(range(min = 0.0, max = 90.0))]
    pub angle_tolerance_deg: Option<f64>,
}
/// The overhanging regions of the measured bodies, estimated from their trimmed B-rep faces.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OverhangReport {
    /// The unit build direction in world coordinates.
    pub direction: [f64; 3],
    pub angle_deg: f64,
    pub angle_tolerance_deg: f64,
    /// The limit plus the tolerance, capped at 90°. A face exactly at this angle passes.
    pub effective_angle_deg: f64,
    /// The lowest body point projected along the build direction from the world origin.
    pub plate_level_mm: Option<f64>,
    /// Sum of the measured face areas. When incomplete, it describes only the measured faces.
    pub total_area_mm2: f64,
    /// Number of measured faces with a positive overhanging area.
    pub face_count: usize,
    pub steepest_angle_deg: Option<f64>,
    /// Estimated point of the steepest overhang, in world mm.
    pub steepest_point_mm: Option<[f64; 3]>,
    /// Estimated lowest point along the build direction, in world mm.
    pub lowest_point_mm: Option<[f64; 3]>,
    pub faces: Vec<OverhangFace>,
    /// Bodies or faces that could not be measured, with the reason.
    pub unchecked: Vec<UncheckedOverhang>,
    /// Whether all requested geometry was checked.
    pub complete: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
#[derive(Debug, Serialize, JsonSchema)]
pub struct OverhangFace {
    /// The placed body name.
    pub body: String,
    /// Zero-based B-rep face index of this revision, as in `model.faces`.
    pub face: usize,
    /// Area of this face past the angle limit, in mm².
    pub area_mm2: f64,
    /// The steepest angle measured on this overhang in degrees from vertical.
    pub steepest_angle_deg: f64,
    /// Estimated point of the steepest overhang, in world mm.
    pub steepest_point_mm: [f64; 3],
    /// Estimated lowest point along the build direction, in world mm.
    pub lowest_point_mm: [f64; 3],
}
#[derive(Debug, Serialize, JsonSchema)]
pub struct UncheckedOverhang {
    pub body: String,
    /// The face index, or null if the whole body could not be measured.
    pub face: Option<usize>,
    pub reason: String,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct EnvironmentParams {
    pub clear: Option<bool>,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct AccessibilityParams {
    /// Nonzero direction the tool comes from. Default +Z.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "AxisDir")]
    pub direction: Option<AxisDir>,
    pub clear: Option<bool>,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct CurvatureParams {
    /// Radius in mm shown red, greater than 1e-6 and less than 1e9.
    /// Default a tenth of the largest model diagonal, or 10 mm for an empty model.
    pub radius: Option<f64>,
    pub clear: Option<bool>,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ThicknessParams {
    /// The thinnest wall wanted: a number in the design's length unit, or an expression. More
    /// than 0 and less than 1e6 mm. Default 1 mm.
    #[serde(default)]
    pub min: Option<LengthExpr>,
    /// The thickest wall wanted: a number in the design's length unit, or an expression. More than
    /// `min` and less than 1e6 mm. Default none.
    #[serde(default)]
    pub max: Option<LengthExpr>,
    /// Measurement method: `ray` (inward normal to opposite face, default) or `ball` (largest
    /// inscribed sphere diameter).
    #[serde(default)]
    pub method: Option<crate::ThicknessMethod>,
    /// When true, draw in-range points in the body's own shading and highlight only out-of-range
    /// clipped regions. Default false.
    #[serde(default)]
    pub focus: Option<bool>,
    /// Exclude points within this distance of a sharp convex edge (a number in the design's
    /// length unit, or an expression; 0 or more and less than 1e6 mm). Default 0.
    #[serde(default)]
    pub edge_margin: Option<LengthExpr>,
    /// List the thin places: at most this many per body (1 to 256), one for each face that has
    /// points thinner than `min`, the thinnest first, in `thin_places`. Default: none listed
    /// (only the thinnest place and the counts).
    #[serde(default)]
    #[schemars(range(min = 1, max = 256))]
    pub places: Option<u64>,
    pub clear: Option<bool>,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum EdgePick {
    Index { index: usize },
    Point(Point3),
}
/// One of the two bodies of `between`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum BetweenPick {
    /// A surface body's name: all of its open edges.
    Body(String),
    /// Some of a surface body's open edges: at most 512 edge indices or points.
    Edges { body: String, edges: Vec<EdgePick> },
}
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ContinuityParams {
    /// Body name; otherwise visible bodies. At most 64 bodies in one call.
    pub body: Option<String>,
    /// Two surface bodies that are not joined: measure the seams between them, where an open edge
    /// of one runs along an open edge of the other within `search_mm`. Not with `body` or `edges`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<BetweenPick>", length(min = 2, max = 2))]
    pub between: Option<Vec<BetweenPick>>,
    /// With `between`: how far apart two edges may lie and still be one seam, in mm, above 0 and
    /// below 1e9. Default .5. An edge named in `edges` with no partner this near is open over its
    /// whole length; of a body given by name alone it counts as outline (`summary.skipped`).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub search_mm: Option<f64>,
    /// At most 512 edge indices or points. Empty/absent measures all seams.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<EdgePick>")]
    pub edges: Option<Vec<EdgePick>>,
    /// Integer stations per edge, 3…257. Default 33.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub samples: Option<f64>,
    /// Positional tolerance in mm, 0…1e9 exclusive. Default .001.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub gap_tolerance_mm: Option<f64>,
    /// Normal angle tolerance in degrees. Default 1.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub angle_tolerance_deg: Option<f64>,
    /// Curvature tolerance in inverse mm. Default .01.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub curvature_tolerance_per_mm: Option<f64>,
    /// Tolerance on the jump of the curvature's change across the seam (G3) in inverse mm². Default
    /// .001.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub curvature_change_tolerance_per_mm2: Option<f64>,
    /// Tolerance on the jump of that change's rate (G4) in inverse mm³. Default .0001.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub curvature_change_rate_tolerance_per_mm3: Option<f64>,
    /// Preserve other measured seams, replacing only matching body/edge records.
    pub add: Option<bool>,
    pub clear: Option<bool>,
}

#[derive(Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Analysis {
    Zebra {
        stripes: f64,
        /// Left out for the reflection.
        #[serde(default, skip_serializing_if = "ZebraPattern::is_reflection")]
        pattern: ZebraPattern,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        light: Option<ZebraLight>,
    },
    Draft {
        pull: [f64; 3],
        angle: f64,
    },
    Overhang {
        direction: [f64; 3],
        angle: f64,
        angle_tolerance_deg: f64,
    },
    Curvature {
        radius: f64,
    },
    Environment,
    Access {
        dir: [f64; 3],
    },
    /// The thinnest and thickest wall wanted (mm), measurement method, focus mode and sharp-edge
    /// margin (mm).
    Thickness {
        min: f64,
        max: Option<f64>,
        method: crate::ThicknessMethod,
        focus: bool,
        edge_margin: f64,
    },
}
#[derive(Serialize, JsonSchema)]
pub struct AnalysisResult {
    pub analysis: Option<Analysis>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// A point a Thickness analysis measured at.
#[derive(Serialize, JsonSchema)]
pub struct ThicknessPlace {
    /// The thickness there (mm).
    pub thickness: f64,
    /// The point on the body's surface, in world coordinates (mm).
    pub point: [f64; 3],
    /// The body face the point is on.
    pub face: usize,
    /// Centre of the largest inscribed sphere in world coordinates (mm), for `method: "ball"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 3]>,
}
/// The thinnest point of one face that has points thinner than `min`.
#[derive(Serialize, JsonSchema)]
pub struct ThinPlace {
    /// The face's name, as `body_topology` gives it (it starts with the feature that made the
    /// face). Absent when the body names no such face.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face_name: Option<String>,
    /// The body face the point is on.
    pub face: usize,
    /// The thickness there (mm).
    pub thickness: f64,
    /// The point on the body's surface, in world coordinates (mm).
    pub point: [f64; 3],
    /// How many points measured on this face are thinner than `min`.
    pub points: usize,
}
/// An extreme thickness place across all measured bodies.
#[derive(Serialize, JsonSchema)]
pub struct BodyPlace {
    pub body: String,
    /// The thickness there (mm).
    pub thickness: f64,
    /// The point on the body's surface, in world coordinates (mm).
    pub point: [f64; 3],
    /// The body face the point is on.
    pub face: usize,
    /// Centre of the largest inscribed sphere in world coordinates (mm), for `method: "ball"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 3]>,
}
/// What a Thickness analysis measured on one body.
#[derive(Serialize, JsonSchema)]
pub struct BodyThickness {
    pub body: String,
    /// Points measured: positions of the body's display mesh, spread over its faces.
    pub measured: usize,
    /// Points that could not be measured.
    pub unmeasured: usize,
    /// Points left out because they lie within `edge_margin` of a sharp convex edge (not counted
    /// in `below_min`).
    pub near_edge: usize,
    /// Why nothing was measured on the body, if nothing was (a surface body, a mesh body, too
    /// many points).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
    /// Why some points were not measured, when it is not for want of a normal or a hit: the
    /// analysis's work for the body was spent (a large or blended body), or it was stopped.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_measured: Option<String>,
    /// The thinnest of the points measured.
    pub thinnest: Option<ThicknessPlace>,
    /// The thickest of the points measured.
    pub thickest: Option<ThicknessPlace>,
    /// How many of the points measured are thinner than `min`, or `null` when none were measured.
    pub below_min: Option<usize>,
    /// With `places`: where they are, one entry for each face that has such points, thinnest
    /// first (cut at `places`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thin_places: Vec<ThinPlace>,
    /// How many of the points measured are thicker than `max`, when there is one, or `null` when
    /// `max` is set and none were measured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub above_max: Option<Option<usize>>,
}
/// What `inspect.thickness` returns.
#[derive(Serialize, JsonSchema)]
pub struct ThicknessResult {
    /// Whether every shown body was checked at every point the analysis has on it. False: a wall
    /// thinner than `min` may be there with `below_min` 0, so the reply is no pass (#36377);
    /// `incomplete` says what was not checked. Left out when the analysis is turned off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub complete: Option<bool>,
    /// What was not checked, one sentence for each reason with its bodies' names, when `complete`
    /// is false.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub incomplete: Vec<String>,
    pub analysis: Option<Analysis>,
    /// Which measurement method produced these numbers (`ray` or `ball`).
    pub method: crate::ThicknessMethod,
    /// Each shown body, as measured.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bodies: Vec<BodyThickness>,
    /// The shown bodies past the 64 one call measures, by name: not in `bodies` or `thinnest`
    /// (the viewport still shades them).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<String>,
    /// In the desktop app, the shown bodies still being measured beside the window, by name: not
    /// in `bodies` or `thinnest` yet. The view colours each as it is done; run the command again
    /// for their numbers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub measuring: Vec<String>,
    /// The thinnest place of all the bodies measured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinnest: Option<BodyPlace>,
    /// The thickest place of all the bodies measured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thickest: Option<BodyPlace>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
#[derive(Serialize, JsonSchema)]
pub struct Metric {
    pub value: f64,
    pub at: [f64; 3],
    pub edge_fraction: f64,
}
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Smooth,
    CurvatureJump,
    Sharp,
    Gap,
}
/// What keeps a seam from the next continuity order: that order's measure, where it is worst.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct SeamLimit {
    /// The lowest order the seam does not meet (`g0`…`g4`).
    pub order: String,
    /// The measure of that order, as the seam names it (`gap_mm` … `curvature_change_rate_jump_per_mm3`).
    pub measure: String,
    /// Its worst value, above `tolerance`.
    pub value: f64,
    /// The tolerance the order was judged with, in the same unit.
    pub tolerance: f64,
    /// The station with the worst value.
    pub at: [f64; 3],
    /// How far along the edge that station is: 0 at its start, 1 at its end.
    pub edge_fraction: f64,
}
#[derive(Serialize, JsonSchema)]
pub struct EdgeReport {
    pub edge: usize,
    /// The two faces the edge lies between.
    pub faces: Vec<usize>,
    pub length_mm: f64,
    /// Stations measured.
    pub samples: usize,
    /// Stations asked for that gave no values: a face has no derivatives there (a cone's tip, a
    /// pole). They fail no tolerance, and `order` says nothing of them.
    pub unmeasured_samples: usize,
    pub gap_mm: Metric,
    pub normal_angle_deg: Metric,
    pub curvature_jump_per_mm: Metric,
    pub curvature_change_jump_per_mm2: Metric,
    pub curvature_change_rate_jump_per_mm3: Metric,
    /// The highest continuity order met along the whole edge (`g0`…`g4`), null where the faces do
    /// not meet.
    pub order: Option<String>,
    /// The measure that keeps the edge from the next order; absent at `g4`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<SeamLimit>,
    pub verdict: Verdict,
}
#[derive(Serialize, JsonSchema)]
pub struct BodyReport {
    pub body: String,
    pub edges: Vec<EdgeReport>,
    pub skipped: usize,
    pub unmeasured: usize,
    /// Which edges are unmeasured: a face has no derivatives anywhere along them. Not failures.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unmeasured_edges: Vec<usize>,
}
#[derive(Serialize, JsonSchema)]
pub struct Tolerances {
    pub gap_mm: f64,
    pub angle_deg: f64,
    pub curvature_per_mm: f64,
    pub curvature_change_per_mm2: f64,
    pub curvature_change_rate_per_mm3: f64,
}
#[derive(Serialize, JsonSchema)]
pub struct Summary {
    pub edges: usize,
    pub smooth: usize,
    pub curvature_jump: usize,
    pub sharp: usize,
    pub gap: usize,
    pub skipped: usize,
    pub unmeasured: usize,
    /// How many edges meet each order.
    pub orders: serde_json::Map<String, Value>,
    pub worst: Option<Verdict>,
}
/// A seam between two bodies, measured along the first body's edge.
#[derive(Serialize, JsonSchema)]
pub struct BetweenSeam {
    /// The two bodies, in the order of `between` in the reply.
    pub bodies: [String; 2],
    /// Each body's edge along the seam.
    pub edges: [usize; 2],
    /// Each body's face at the seam.
    pub faces: Vec<usize>,
    /// The part of each edge the seam runs over, as fractions of it.
    pub edge_fractions: [[f64; 2]; 2],
    pub length_mm: f64,
    /// Stations measured.
    pub samples: usize,
    /// Stations asked for that gave no values, as a body's own edges count them.
    pub unmeasured_samples: usize,
    pub gap_mm: Metric,
    pub normal_angle_deg: Metric,
    pub curvature_jump_per_mm: Metric,
    pub curvature_change_jump_per_mm2: Metric,
    pub curvature_change_rate_jump_per_mm3: Metric,
    /// The highest continuity order met along the whole seam (`g0`…`g4`), null where the bodies do
    /// not meet.
    pub order: Option<String>,
    /// The measure that keeps the seam from the next order; absent at `g4`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<SeamLimit>,
    pub verdict: Verdict,
}
/// Where an open edge of each body runs along the other and no station could be measured: a face has
/// no derivatives all along it. Not a failure.
#[derive(Serialize, JsonSchema)]
pub struct UnmeasuredSeam {
    pub bodies: [String; 2],
    /// Each body's edge there.
    pub edges: [usize; 2],
    /// Each body's face there.
    pub faces: Vec<usize>,
    /// The part of each edge, as fractions of it.
    pub edge_fractions: [[f64; 2]; 2],
}
/// A part of an open edge no edge of the other body runs along: not a seam, and never a pass.
#[derive(Serialize, JsonSchema)]
pub struct OpenEdge {
    pub body: String,
    pub edge: usize,
    /// The part, as fractions of the edge.
    pub edge_fractions: [f64; 2],
    pub length_mm: f64,
    /// Where it starts and ends.
    pub ends: [[f64; 3]; 2],
}
/// The worst of a measurement between two bodies: a seam's verdict, or `open` where a part of an
/// edge has no partner or could not be measured, or no seam was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BetweenVerdict {
    Smooth,
    CurvatureJump,
    Sharp,
    Gap,
    Open,
}
#[derive(Serialize, JsonSchema)]
pub struct BetweenSummary {
    /// Seams measured.
    pub edges: usize,
    pub smooth: usize,
    pub curvature_jump: usize,
    pub sharp: usize,
    pub gap: usize,
    /// Open pieces, and their lengths together.
    pub open: usize,
    pub open_length_mm: f64,
    /// Free edges not named in `edges` that run along no edge of the other body within
    /// `search_mm`: the two bodies' outline, and edges farther apart, not told apart.
    pub skipped: usize,
    /// Pairs of edges without a measurement: those in `unmeasured_seams`, and those that meet at
    /// both ends but part by more than `search_mm` between them, whose edges are open. Edges farther
    /// apart at their ends too are no pair and not counted here.
    pub unmeasured: usize,
    /// How many seams meet each order.
    pub orders: serde_json::Map<String, Value>,
    /// The worst seam's verdict; `open` while a piece is open, a pair is unmeasured or no seam was
    /// found.
    pub worst: BetweenVerdict,
}
#[derive(Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ContinuityResult {
    Cleared {
        analysis: String,
        cleared: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        param_warnings: Vec<String>,
    },
    Measured {
        analysis: String,
        samples: usize,
        tolerances: Tolerances,
        bodies: Vec<BodyReport>,
        summary: Summary,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        param_warnings: Vec<String>,
    },
    /// Between two bodies (`between`).
    Between {
        analysis: String,
        samples: usize,
        search_mm: f64,
        tolerances: Tolerances,
        /// The two bodies, in the design's order whichever was given first.
        between: [String; 2],
        seams: Vec<BetweenSeam>,
        /// What the seams leave open of their edges, and the edges named in `edges` with no
        /// partner within `search_mm`, whole.
        open: Vec<OpenEdge>,
        /// Where the edges run along each other and nothing could be measured: neither open nor a
        /// failure.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        unmeasured_seams: Vec<UnmeasuredSeam>,
        summary: BetweenSummary,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        param_warnings: Vec<String>,
    },
}
