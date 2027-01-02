//! Contracts and result types for the commands in `cmd/inspect.rs`.
//!
//! The handlers read their parameters from the raw JSON, so each key here reads as its handler
//! reads it and fails with the handler's message. Whether a body, a sketch or a material exists
//! stays the handler's to check. A key the handler refuses when it is left out (`material.assign`'s
//! `bodies` and `material`) is optional in the type and required in the schema, so that the
//! handler's message, not the check's "is required", is what a caller sees (#12498).

use std::borrow::Cow;
use std::collections::BTreeMap;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};

use super::check::{located, whole};
use super::materials::MaterialReply;
use crate::params;

/// Which command to describe.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DescribeParams {
    /// The command's id, such as `solid.extrude`.
    #[serde(deserialize_with = "command_id")]
    pub command: String,
}

/// A command id, with the `engine.describe` handler's message for anything else.
fn command_id<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    match Value::deserialize(d)? {
        Value::String(s) => Ok(s),
        _ => Err(serde::de::Error::custom("must be a command id")),
    }
}

/// What `engine.describe` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DescribeResult {
    pub id: String,
    pub label: String,
    pub state: crate::cmd::state::CommandState,
    /// The command's parameter documentation, as prose.
    pub params: String,
    /// The parameters' JSON Schema, or `null` when the command has no contract yet.
    pub input: Option<Value>,
    /// The successful result's JSON Schema, or `null` when not described yet.
    pub output: Option<Value>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Which commands' TypeScript declarations to write.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ScriptTypesParams {
    /// Command ids or families (`solid.box`, `sketch`); the declarations of these only, with the
    /// runtime's own. Left out: every command a script can call (large: over a megabyte).
    #[serde(default)]
    pub commands: Option<Vec<String>>,
}

/// What `engine.script_types` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ScriptTypesResult {
    /// The `.d.ts` text: the globals of a TypeScript code-mode script.
    pub declarations: String,
    /// How many commands it declares.
    pub commands: usize,
}

/// List a body's edges or faces, with what picks each one.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct BodyListParams {
    /// The body, by name.
    pub body: String,
    /// A feature, by id or name: list the body as it was right after that feature, from the
    /// state the history holds, without moving the history marker. Not past the history marker.
    /// Default: the body at the history marker.
    #[serde(default)]
    pub at: Option<super::types::IdOrName>,
}

/// Maximum points in one exact classification or distance request.
pub const MAX_CLASSIFY_POINTS: usize = 256;

/// Classify world-space points against an exact body. In the interior of a face the gap may
/// reach the sum of the body and face tolerances (0.00002 mm if each is 0.00001 mm).
/// At a vertex the combined body and vertex tolerances apply separately along each axis.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ClassifyPointsParams {
    /// The body's name (1–512 UTF-8 bytes), including a placed copy's name for an occurrence.
    #[schemars(length(min = 1, max = 512))]
    pub body: String,
    /// One to 256 world-space points in mm. Coordinates must be finite and below 1e9 in size.
    #[serde(deserialize_with = "body_points")]
    #[schemars(length(min = 1, max = 256))]
    pub points: Vec<super::types::Point3>,
    /// A face name from model.faces or a point on the face, in world coordinates.
    /// Default: the first face in model.faces order containing each boundary point.
    /// Selects the normal's face for every `on` point; inside/outside classes remain body-wide.
    #[serde(default, deserialize_with = "super::types::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "super::types::FaceRef")]
    pub face: Option<super::types::FaceRef>,
    /// Gives each point's class alone, with no face and no normal. A boundary point without a
    /// single outward normal, such as the tip of a drilled hole, has an answer only this way.
    /// Not with `face`, which picks a normal. Default: false.
    #[serde(default)]
    pub classes_only: bool,
}

fn body_points<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<super::types::Point3>, D::Error> {
    let value = Value::deserialize(d)?;
    let points = value.as_array().ok_or_else(|| D::Error::custom("must be a list of points"))?;
    if points.is_empty() || points.len() > MAX_CLASSIFY_POINTS {
        return Err(D::Error::custom("must contain 1 to 256 points"));
    }
    points.iter().map(|p| serde_json::from_value(p.clone()).map_err(D::Error::custom)).collect()
}

/// Measure signed distances from world-space points to a closed, exact body.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DistanceToBodyParams {
    /// The body's name (1–512 UTF-8 bytes), including a placed copy's name for an occurrence.
    #[schemars(length(min = 1, max = 512))]
    pub body: String,
    /// One to 256 world-space points in mm. Coordinates must be finite and below 1e9 in size.
    #[serde(deserialize_with = "body_points")]
    #[schemars(length(min = 1, max = 256))]
    pub points: Vec<super::types::Point3>,
}

/// Exact distances to the body's trimmed faces, in input order.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DistanceToBodyResult {
    /// The body's world-space name.
    pub body: String,
    /// One answer per input point.
    pub results: Vec<BodyDistance>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Signed distance to the material boundary and a point attaining it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BodyDistance {
    /// Negative in material, positive outside (including cavities), zero on the boundary at modelling tolerance.
    pub distance_mm: f64,
    /// Closest point on the trimmed surface, in world-space mm.
    pub closest: [f64; 3],
    /// Persistent name from model.faces of a face containing the closest point.
    pub face: String,
}

/// Read selected measurements on a body's surface at one point.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ValueAtParams {
    /// The body's name (1–512 UTF-8 bytes), including a placed copy's name for an occurrence.
    #[schemars(length(min = 1, max = 512))]
    pub body: String,
    /// A world-space point on the body, in mm. It may lie on the display mesh: it is moved to the
    /// nearest point of the exact faces first. A point farther from them than 1 mm, or than the
    /// coarsest display mesh of a large body (0.3 % of its size), is refused.
    pub at: super::types::Point3,
    /// The values to read, at least one.
    #[schemars(length(min = 1))]
    pub values: Vec<SurfaceValue>,
    /// The pull direction `draft` is measured to. Default +Z.
    #[serde(default, deserialize_with = "super::features_more::rib_pull")]
    #[schemars(with = "Option<super::types::AxisDir>")]
    pub pull: Option<super::types::AxisDir>,
    /// Wall measurement method. Defaults to the active Thickness method, otherwise ray.
    pub method: Option<crate::ThicknessMethod>,
    /// Exclude points this close to sharp convex edges, in design units or as a length expression.
    /// From 0 to less than 1e6 mm. Defaults to the active Thickness margin, otherwise 0.
    pub edge_margin: Option<super::types::LengthExpr>,
    /// Build direction for overhang. Defaults to the active Overhang direction, otherwise +Z.
    #[serde(default, deserialize_with = "super::present")]
    #[schemars(with = "super::types::AxisDir")]
    pub direction: Option<super::types::AxisDir>,
    /// Overhang limit from vertical in degrees. Defaults to the active limit, otherwise 45.
    #[schemars(range(min = 0.0, max = 90.0))]
    pub angle: Option<f64>,
    /// Extra degrees allowed above the limit. Defaults to the active allowance, otherwise 0.
    #[schemars(range(min = 0.0, max = 90.0))]
    pub angle_tolerance_deg: Option<f64>,
}

/// A value `inspect.value_at` reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SurfaceValue {
    Draft,
    Curvature,
    Thickness,
    Overhang,
}

/// The exact values at one point of a body's surface.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ValueAtResult {
    /// The body's world-space name.
    pub body: String,
    /// The face's index in model.faces. On an edge or a corner, one of the faces that meet there.
    pub face: usize,
    /// The point of the exact face the values are read at, in world-space mm.
    pub at: [f64; 3],
    /// Outward unit normal in world coordinates, away from material (on a surface body, to the
    /// side the face looks to). Null where the face has none, such as the tip of a cone.
    pub normal: Option<[f64; 3]>,
    /// 90° less the angle between the normal and the pull direction, as Draft Analysis shades it:
    /// positive where the face looks along the pull, negative where it looks against it. Left out
    /// when not asked for, and where the face has no normal (`note` says so).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_deg: Option<f64>,
    /// Left out when not asked for, and where the face has no curvature (`note` says so).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curvature: Option<SurfaceCurvature>,
    /// Wall thickness in mm. Zero is a measurement. Omitted if unavailable or not requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness_mm: Option<f64>,
    /// Signed angle from vertical in degrees. A downward face reads +90, an upward one −90.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overhang_deg: Option<f64>,
    /// Whether this point is beyond the effective overhang limit and off the build plate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overhang: Option<bool>,
    /// Contact with the build plate defined by the visible scene along the build direction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_build_plate: Option<bool>,
    /// Whether the values are the exact face's. Always true: a mesh body is refused.
    pub exact: bool,
    /// Why a value asked for is left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// The principal curvatures of a face at a point: positive where it bends round the material (a
/// shaft), negative where it bends round the space outside (a bore).
#[derive(Debug, Serialize, JsonSchema)]
pub struct SurfaceCurvature {
    /// The larger of the two, in 1/mm.
    pub max_per_mm: f64,
    /// The smaller of the two, in 1/mm.
    pub min_per_mm: f64,
    /// The radius of the tighter bend, whichever way it goes. Null where the face is flat.
    pub min_radius_mm: Option<f64>,
}

/// The reply of `inspect.classify_points`: with faces and normals, or with `classes_only` without.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ClassifyPointsReply {
    /// Each boundary point with its face and outward normal.
    Detailed(ClassifyPointsResult),
    /// With `classes_only`.
    Classes(PointClassesResult),
}

/// Exact point classes alone, in input order.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PointClassesResult {
    /// The body's world-space name.
    pub body: String,
    /// Always true: no point has a face or a normal.
    pub classes_only: bool,
    /// One answer per input point.
    pub results: Vec<PointClassRow>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One point's class.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PointClassRow {
    /// The point's relation to material.
    pub class: PointClassName,
}

/// A point's relation to material.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PointClassName {
    /// In the body's material.
    Inside,
    /// Outside the body or in a hole or cavity.
    Outside,
    /// On a face, edge or vertex, with or without a normal there.
    On,
    /// In a region of which the kernel cannot tell whether it is material. Not outside.
    Undecided,
}

impl From<solidcraft_kernel::points::PointLocation> for PointClassName {
    fn from(location: solidcraft_kernel::points::PointLocation) -> Self {
        use solidcraft_kernel::points::PointLocation;
        match location {
            PointLocation::Inside => Self::Inside,
            PointLocation::Outside => Self::Outside,
            PointLocation::On => Self::On,
            PointLocation::Undecided => Self::Undecided,
        }
    }
}

/// Exact point classes, in input order.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ClassifyPointsResult {
    /// The body's world-space name.
    pub body: String,
    /// One answer per input point. A cavity is outside the material.
    pub results: Vec<ClassifiedPoint>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A point's relation to material, with the named face and outward unit normal on its boundary.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "class", rename_all = "snake_case")]
pub enum ClassifiedPoint {
    /// In the body's material.
    Inside,
    /// Outside the body or in a hole or cavity.
    Outside,
    /// On a face, edge or vertex. At a vertex the per-axis test can accept a point farther
    /// from the reported face than the combined body and face tolerances.
    On {
        /// Persistent face name, as model.faces lists it.
        face: String,
        /// Outward unit normal in world coordinates, away from material (into a hole).
        normal: [f64; 3],
    },
}

/// List the design's cosmetic threads.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ModelThreadsParams {}

/// List the timeline features that built each body (#11945).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct BodyFeaturesParams {
    /// One body, by name (a placed copy's name means the body it shows); every body when left out.
    #[serde(default)]
    pub body: Option<String>,
}

/// Show or hide the temporary component colours (`inspect.colored_components`): the one flag
/// the command reads, as its handler reads it (`cmd/inspect.rs`'s `colored_components`).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ColoredComponentsParams {
    /// True shows the colours, false hides them; left out, the command toggles them.
    #[serde(default, deserialize_with = "enabled_flag", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub enabled: Option<bool>,
}

/// `true` or `false`; anything else, `null` included, is the handler's own message.
fn enabled_flag<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    match Value::deserialize(d)? {
        Value::Bool(b) => Ok(Some(b)),
        _ => Err(D::Error::custom(whole("enabled must be a boolean"))),
    }
}

/// What `inspect.colored_components` returns: whether the colours are shown now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ColoredComponentsResult {
    /// Whether the temporary component colours are shown. They are a view setting: never saved
    /// with the design, and no appearance is changed.
    pub enabled: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Show or hide the Surface Types colours (`inspect.surface_types`), the Inspect panel's toggle.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SurfaceTypesParams {
    /// True colours every face by how the kernel holds it, false shows the model's own looks;
    /// left out, the command toggles them.
    #[serde(default, deserialize_with = "enabled_flag", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub enabled: Option<bool>,
}

/// What `inspect.surface_types` returns: whether the Surface Types colours are shown now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SurfaceTypesResult {
    /// Whether every face is coloured by how the kernel holds it. A view setting: never saved
    /// with the design, and no appearance is changed.
    pub enabled: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What the kernel holds for one face (`inspect.face_kernel_info`).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct FaceKernelInfoParams {
    /// The body, by name.
    pub body: String,
    /// The face's zero-based index, in `model.faces` order.
    pub face: usize,
}

/// The surface label the kernel stores a face on. A flat face held as a B-spline is a `spline`:
/// the label is read, not the face's shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KernelFaceKind {
    /// A plane given by a frame.
    Plane,
    /// A plane given by three points, as its producer held it.
    PlaneThrough,
    Cylinder,
    Cone,
    Sphere,
    /// The rational patch on a sphere where three equal rounds meet.
    BallPatch,
    Torus,
    /// A non-rational B-spline surface.
    Spline,
    /// A rational B-spline (NURBS) surface.
    Nurbs,
    /// A profile revolved about an axis and placed.
    Revolution,
    /// A blend held by its definition (`blend` says which).
    Blend,
    /// A screw-swept wall (a thread flank, a coil) held by its definition.
    Sweep,
    /// The one face of a mesh body.
    Mesh,
    /// Anything else the kernel holds.
    Other,
}

/// The definition a `blend` face is held by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KernelBlendKind {
    Procedural,
    ExactRound,
    Offset,
    BlendOffset,
}

/// The curve label the kernel stores an edge (or a revolved profile) on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KernelCurveKind {
    Line,
    Circle,
    Ellipse,
    Polyline,
    Spline,
    Nurbs,
    /// The intersection of two surfaces, traced.
    Intersection,
}

/// How many of a face's edges lie on one kind of curve.
#[derive(Debug, Serialize, JsonSchema)]
pub struct KernelEdgeCurves {
    pub curve: KernelCurveKind,
    pub count: usize,
}

/// The spline net a face's (u, v) are on.
#[derive(Debug, Serialize, JsonSchema)]
pub struct KernelSplineNet {
    /// The degree along u and along v.
    pub degree: [usize; 2],
    /// Control points along u and along v.
    pub points: [usize; 2],
    /// Knots along u and along v, each counted as often as it is repeated.
    pub knots: [usize; 2],
    /// Whether it is rational (NURBS).
    pub rational: bool,
}

/// A feature of the timeline and how long its last build took.
#[derive(Debug, Serialize, JsonSchema)]
pub struct KernelFeatureTime {
    /// The feature's id.
    pub id: u64,
    /// Its name in the timeline.
    pub name: String,
    /// How long its last build took (ms); `null` when that is not known: the feature has no result,
    /// or the design was opened from a file that keeps no times (all but a model cache too large
    /// to hold every state) and the feature was not built since.
    pub ms: Option<f64>,
}

/// What `inspect.face_kernel_info` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FaceKernelInfo {
    pub body: String,
    /// The face's index.
    pub face: usize,
    /// Its persistent name; `null` when it has none.
    pub name: Option<String>,
    /// Whether the name follows the face's exact history.
    pub exact: bool,
    /// The surface label the kernel stores it on.
    pub kind: KernelFaceKind,
    /// For a `blend` face: the definition it is held by.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blend: Option<KernelBlendKind>,
    /// For a `revolution` face: its profile's curve.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<KernelCurveKind>,
    /// Whether the face is parameterised on a NURBS form kept beside its label.
    pub nurbs_form: bool,
    /// The spline net its (u, v) are on, when that is a spline.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub net: Option<KernelSplineNet>,
    /// Whether its normal in its shell runs with the surface's natural normal; `null` when no
    /// shell uses it or the kernel does not say.
    pub forward: Option<bool>,
    /// Its loops: one outer, the rest inner.
    pub loops: usize,
    /// Distinct edges of its loops.
    pub edges: usize,
    /// Edges its loops run along twice (seams).
    pub seam_edges: usize,
    /// Distinct vertices of its loops.
    pub vertices: usize,
    /// How many of its edges lie on each kind of curve.
    pub edge_curves: Vec<KernelEdgeCurves>,
    /// The modelled rectangle in its (u, v): `[[u0, u1], [v0, v1]]`.
    pub domain: Option<[[f64; 2]; 2]>,
    /// The largest tolerance of its edges and vertices (mm).
    pub tolerance: Option<f64>,
    /// Its area (mm²); `null` when it could not be measured.
    pub area: Option<f64>,
    /// For a cylindrical face: its axis and radius.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cylinder: Option<FaceCylinder>,
    /// For a conical face: its apex, axis and half-angle.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cone: Option<FaceCone>,
    /// For a spherical face: its centre and radius.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sphere: Option<FaceSphere>,
    /// For a toroidal face: its centre, axis and radii.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub torus: Option<FaceTorus>,
    /// The feature that made the face, read from its name (`F<id>:…`); `null` when the name does
    /// not say. The kernel keeps no time per face: `ms` is the whole feature's.
    pub made_by: Option<KernelFeatureTime>,
    /// The feature that last built the body.
    pub body_built_by: Option<KernelFeatureTime>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `model.body_features` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ModelBodyFeatures {
    /// The bodies, in the model's order (the one asked for alone).
    pub bodies: Vec<BodyFeatures>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A body and the features that built it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BodyFeatures {
    /// The body's name.
    pub body: String,
    /// In timeline order: the feature that created it, every later one that changed its
    /// geometry, and those of the bodies consumed into it (a Combine's tools, a body joined in).
    pub features: Vec<BodyFeature>,
}

/// A timeline feature.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BodyFeature {
    /// The feature's id.
    pub id: u64,
    /// Its name in the timeline.
    pub name: String,
}

/// What `model.edges` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ModelEdges {
    /// The body's name.
    pub body: String,
    /// Its edges, in the kernel's order.
    pub edges: Vec<ModelEdge>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One edge of a body.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ModelEdge {
    /// Its index, which changes when the body is rebuilt differently.
    pub index: usize,
    /// Its name, `<face A>|<face B>` from the faces it joins (numbered when repeated); `null`
    /// when it has none.
    pub name: Option<String>,
    /// The point halfway along it, which picks it.
    pub mid: [f64; 3],
    /// Its length (mm).
    pub length: f64,
    /// Where it starts; `null` for an edge with no points.
    pub start: Option<[f64; 3]>,
    /// Where it ends; `null` for an edge with no points.
    pub end: Option<[f64; 3]>,
}

/// What `model.faces` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ModelFaces {
    /// The body's name.
    pub body: String,
    /// Its faces, in the kernel's order.
    pub faces: Vec<ModelFace>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One face of a body.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ModelFace {
    /// Its index, which changes when the body is rebuilt differently.
    pub index: usize,
    /// Its name: what `face.delete`, `sheet.convert`'s `face`, `solid.shell` and others take in
    /// place of a point. `null` when it has none.
    pub name: Option<String>,
    /// Whether the name follows the face's exact history; `false` when it was worked out from
    /// the geometry, which an edit earlier in the timeline can fool.
    pub exact: bool,
    /// Its area (mm²).
    pub area: f64,
    /// Its centroid, which isn't always on the face.
    pub centroid: [f64; 3],
    /// Its outward unit normal if it is planar (measured on its display triangles; see
    /// `surface_type`), else `null`.
    pub plane_normal: Option<[f64; 3]>,
    /// A point on the face that picks it; `null` when none was found.
    pub point: Option<[f64; 3]>,
    /// For a cylindrical face: its axis and radius.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cylinder: Option<FaceCylinder>,
    /// The kind of surface the face lies on, as the kernel recognises it. The analytic kinds
    /// carry their data in a field of their own: `cylinder` in `cylinder`, `cone` in `cone`,
    /// `sphere` in `sphere`, `torus` in `torus`; each of these is always present on a face of
    /// its kind and absent on every other face. A rounded edge or corner reports the surface it
    /// is (a constant round between two planes is a `cylinder`, the corner where three equal
    /// rounds meet a `sphere`, a round along a circular edge a `torus`). `surface_type` and
    /// `plane_normal` come from different sources: `plane_normal` is measured on the face's
    /// display triangles, so a flat face held as a B-spline (`spline`) or a flat mesh body
    /// (`other`; a mesh body is listed as one face) can have one, and a `plane` face with no
    /// display triangles has `null`.
    /// To find flat faces, read `plane_normal`; to find what the kernel holds, read
    /// `surface_type`.
    pub surface_type: SurfaceType,
    /// For a conical face: its apex, axis and half-angle.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cone: Option<FaceCone>,
    /// For a spherical face (a whole sphere, a part of one, or the corner patch where three
    /// equal rounds meet): its centre and radius.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sphere: Option<FaceSphere>,
    /// For a toroidal face (a torus, or a constant round along a circular edge): its centre,
    /// axis and radii.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub torus: Option<FaceTorus>,
}

/// The kind of surface a face lies on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SurfaceType {
    /// A face on a plane; `plane_normal` is its outward normal (`null` when the face has no
    /// display triangles).
    Plane,
    /// A face on a cylinder; `cylinder` gives its axis and radius.
    Cylinder,
    /// A face on a cone; `cone` gives its apex, axis and half-angle.
    Cone,
    /// A face on a sphere; `sphere` gives its centre and radius.
    Sphere,
    /// A face on a torus; `torus` gives its centre, axis and radii.
    Torus,
    /// A face the kernel holds as a B-spline or NURBS surface (a loft, a fitted or imported
    /// surface) and does not recognise as one of the kinds above; no data of its own. The
    /// kernel's label is read, not the face's shape: a flat face held as a B-spline is a
    /// `spline` (its `plane_normal` says it is flat).
    Spline,
    /// Anything else, with no data of its own: a variable or curvature-continuous round or a
    /// sweep held by its definition; a face held as a revolved profile, even one whose profile
    /// is a line or an arc (such a face, as a STEP file's surface of revolution often is, is
    /// not read as a cone, cylinder, sphere or torus); a plane, cylinder, cone, sphere or torus
    /// face whose outward side or numbers the kernel could not read; a face of a mesh body.
    Other,
}

/// A conical face's apex, axis and half-angle, in the design's world coordinates.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FaceCone {
    /// The apex, where the cone narrows to a point (mm, world coordinates). It may lie off the
    /// face, as a frustum's does.
    pub apex: [f64; 3],
    /// The axis direction, a unit vector from the apex into the cone (towards its wide end).
    /// Its sign is defined: two cones that open the same way have the same axis.
    pub axis: [f64; 3],
    /// The half-angle between the axis and the cone's side (degrees, more than 0 and less
    /// than 90).
    pub half_angle_deg: f64,
}

/// A spherical face's centre and radius, in the design's world coordinates.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FaceSphere {
    /// The sphere's centre (mm, world coordinates).
    pub center: [f64; 3],
    /// The radius (mm, more than 0).
    pub radius: f64,
}

/// A toroidal face's centre, axis and radii, in the design's world coordinates.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FaceTorus {
    /// The centre of the ring (mm, world coordinates).
    pub center: [f64; 3],
    /// The axis the ring turns about, a unit vector. Its sign is not defined: compare two
    /// tori's axes up to sign (`|a · b|` near 1).
    pub axis: [f64; 3],
    /// The major radius: from the axis to the centre of the tube (mm, more than 0).
    pub major: f64,
    /// The minor radius: the tube's (mm, more than 0). Usually less than `major`; a face held
    /// as a tube that reaches the axis can have it larger.
    pub minor: f64,
}

/// A cylindrical face's axis and radius.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FaceCylinder {
    /// A point on the axis.
    pub origin: [f64; 3],
    /// The axis direction, a unit vector.
    pub axis: [f64; 3],
    /// The radius (mm).
    pub radius: f64,
}

/// What `model.threads` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ModelThreads {
    /// The threads, cosmetic and modelled, in timeline order.
    pub threads: Vec<ModelThread>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A thread: on which cylinder, its size, and the threaded part of the axis.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ModelThread {
    /// The id of the thread feature.
    pub feature: u64,
    /// The body it is on.
    pub body: String,
    /// Its size and any tolerance class, such as `M6x1`, `M8-6g` or `1/4-20 UNC-2A`.
    pub designation: String,
    /// Its major diameter (mm).
    pub major_diameter: f64,
    /// The radius of the cylindrical face it is on (mm).
    pub radius: f64,
    /// Its pitch (mm).
    pub pitch: f64,
    /// Whether it is cut into a hole rather than on a shaft.
    pub internal: bool,
    /// Its series in the thread catalogue, by its key.
    pub series: ThreadSeries,
    /// Its tolerance class as written (a Thread's `class`, a tapped hole's `thread_class`), such as
    /// `6g` or `2B`. Left out when none was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    /// Which way it turns.
    pub hand: ThreadHand,
    /// How many starts it has.
    pub starts: u32,
    /// A point on the axis, which `start` and `end` are measured from.
    pub axis_point: [f64; 3],
    /// The axis direction, a unit vector.
    pub axis: [f64; 3],
    /// Where the threaded part starts along the axis from `axis_point` (mm).
    pub start: f64,
    /// Where it ends (mm).
    pub end: f64,
}

/// Which way a thread turns.
#[derive(Clone, Copy, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ThreadHand {
    Right,
    Left,
    /// A right- and a left-handed groove crossing on one face (a reversing screw).
    Both,
}

/// A series of the thread catalogue, by its key (`iso_metric_coarse`, `unc`): an item of the
/// thread service's catalogue (`solidcraft_kernel::threads::ThreadItem`). Its schema is the
/// service's own list ([`solidcraft_kernel::threads::items`]): every item's key, in the
/// catalogue's order, under the catalogue's name for it, the last a custom thread off the
/// standards' lists.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(transparent)]
pub struct ThreadSeries(pub solidcraft_kernel::threads::ThreadItem);

impl From<solidcraft_kernel::threads::ThreadItem> for ThreadSeries {
    fn from(item: solidcraft_kernel::threads::ThreadItem) -> Self {
        ThreadSeries(item)
    }
}

impl JsonSchema for ThreadSeries {
    fn schema_name() -> Cow<'static, str> {
        "ThreadSeries".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        // Each item as its key, as a design saves it, and the catalogue's name for it.
        let items: Vec<Value> = solidcraft_kernel::threads::items()
            .into_iter()
            .filter_map(|i| Some(json!({"type": "string", "const": serde_json::to_value(i.item).ok()?, "description": format!("{}.", i.name)})))
            .collect();
        json_schema!({
            "description": "A series of the thread catalogue, by its key: the items of the thread service's catalogue, in its order, each under the catalogue's name for it; the last, custom, a thread off the standards' lists, made from its designation (`Custom 10x1.5x60` for a 60 degree V, `Custom Tr20x2.5`).",
            "oneOf": items
        })
    }
}

impl From<&solidcraft_doc::ThreadInfo> for ModelThread {
    fn from(t: &solidcraft_doc::ThreadInfo) -> Self {
        use solidcraft_doc::thread_forms::ThreadHand as Hand;
        ModelThread {
            feature: t.feature,
            body: t.body.clone(),
            designation: t.designation.clone(),
            major_diameter: t.major_diameter,
            radius: t.radius,
            pitch: t.pitch,
            internal: t.internal,
            series: t.series.into(),
            class: t.class.clone(),
            hand: match t.hand {
                Hand::Right => ThreadHand::Right,
                Hand::Left => ThreadHand::Left,
                Hand::Both => ThreadHand::Both,
            },
            starts: t.starts,
            axis_point: t.axis_point.into(),
            axis: cad_values::Vec3::from(t.axis).into(),
            start: t.start,
            end: t.end,
        }
    }
}

/// Adds `keys` to the schema's `required` list: for a key the type has optional so that the
/// handler, not the check, refuses it when it's left out.
fn require_keys(schema: &mut Schema, keys: &[&str]) {
    let mut required = match schema.get("required") {
        Some(Value::Array(required)) => required.clone(),
        _ => Vec::new(),
    };
    for key in keys {
        if !required.iter().any(|k| k == key) {
            required.push((*key).into());
        }
    }
    schema.insert("required".into(), Value::Array(required));
}

/// `material.assign` takes its bodies and one of `material`, `entry` and `follow: true`.
fn bodies_and_material_required(schema: &mut Schema) {
    require_keys(schema, &["bodies"]);
    let follow = json!({"required": ["follow"], "properties": {"follow": {"enum": [true]}}});
    let both = |key: &str| json!({"allOf": [follow, {"required": [key]}]});
    schema.insert("anyOf".into(), json!([{"required": ["material"]}, {"required": ["entry"]}, follow]));
    schema.insert("not".into(), json!({"anyOf": [{"required": ["material", "entry"]}, both("material"), both("entry")]}));
}

/// The message of a handler's parameter error, for a reader the contract shares.
fn message(e: crate::EngineError) -> String {
    match e {
        crate::EngineError::BadParams { msg, .. } => msg,
        other => other.to_string(),
    }
}

/// `bodies`: a name or a list of names, read by `params::string_list` itself, with its messages
/// (`null` is no names).
fn body_names<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    let v = Value::deserialize(d)?;
    params::string_list("inspect", &json!({ "bodies": v }), "bodies").map(Some).map_err(|e| D::Error::custom(whole(message(e))))
}

fn body_names_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}, "maxItems": params::MAX_STRING_LIST}, {"type": "null"}]})
}

/// `inspect.measure`'s `body`: one name, with the handler's message for anything else.
fn body_name<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::String(name) => Ok(Some(name)),
        v => Err(D::Error::custom(whole(measure_body_not_a_name(&v)))),
    }
}

/// What `inspect.measure` says of a `body` that is not a name.
pub(crate) fn measure_body_not_a_name(v: &Value) -> String {
    format!("`body` must be a body's name; it is {}", params::json_brief(v))
}

/// What `inspect.measure` says of `body` and `bodies` together.
pub(crate) const MEASURE_BODY_AND_BODIES: &str = "give `body` or `bodies`, not both";

/// `inspect.measure` counts and pages bodies, not `items`.
pub(crate) const MEASURE_ITEMS_NO_PAGING: &str = "`count_only`, `limit` and `offset` cannot be combined with `items`";

/// `limit`: a positive whole number (at least 1); absent or `null` means all entries.
pub(crate) fn read_limit(v: Option<&Value>) -> std::result::Result<Option<usize>, &'static str> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => {
            n.as_u64().filter(|&k| k >= 1).and_then(|k| usize::try_from(k).ok()).map(Some).ok_or("`limit` must be a whole number of at least 1")
        }
        Some(_) => Err("`limit` must be a whole number of at least 1"),
    }
}

/// `offset`: a non-negative whole number (at least 0); absent or `null` means 0.
pub(crate) fn read_offset(v: Option<&Value>) -> std::result::Result<Option<usize>, &'static str> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n.as_u64().and_then(|k| usize::try_from(k).ok()).map(Some).ok_or("`offset` must be a whole number of at least 0"),
        Some(_) => Err("`offset` must be a whole number of at least 0"),
    }
}

fn page_limit<'de, D: Deserializer<'de>>(d: D) -> Result<Option<usize>, D::Error> {
    let v = Value::deserialize(d)?;
    read_limit(Some(&v)).map_err(|e| D::Error::custom(whole(e)))
}

fn page_offset<'de, D: Deserializer<'de>>(d: D) -> Result<Option<usize>, D::Error> {
    let v = Value::deserialize(d)?;
    read_offset(Some(&v)).map_err(|e| D::Error::custom(whole(e)))
}

/// Read the design: its name, units, properties, parameters, timeline, bodies and sketches, the
/// selection and the undo and redo depth. Read-only.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DocumentInspectParams {
    /// Measure each body too (volume, area, centre of mass, box, counts, as `inspect.measure`
    /// does), in place of its feature. Default: false.
    #[serde(default)]
    pub measure: Option<bool>,
    /// Give each sketch also its plane and its number of points and constraints. Default: false.
    #[serde(default)]
    pub sketch_counts: Option<bool>,
    /// Also name the undo and redo steps, as `undo_history` and `redo_history`: what `edit.undo`
    /// and `edit.redo` would take next, the next one first, without undoing anything. Only the
    /// steps of the part they act on are listed (the open drawing's, else the model's), while
    /// `undo` and `redo` count all parts. In a sketch opened and not yet changed, `edit.undo`
    /// closes the sketch instead of taking the first label. Default: false (only how many
    /// there are).
    #[serde(default)]
    pub history: Option<bool>,
    /// How much of the timeline to give: true (the default) each feature with its state and
    /// timing; `"summary"` each as its id, name and type, with `error`, `warning`, `suppressed`
    /// and `rolled_back` only when it has them (a reply a large design keeps small). Both include
    /// `timeline_folders`; false leaves out `timeline` and `timeline_folders`.
    #[serde(default)]
    pub timeline: Option<TimelineDetail>,
    /// How much of each body to give: true (the default) as `measure` says; `"names"` only their
    /// names, nothing measured; false leaves `bodies` out.
    #[serde(default)]
    pub bodies: Option<BodiesDetail>,
    /// At most this many entries in `bodies` and in `timeline`. Default: all.
    #[serde(default, deserialize_with = "page_limit")]
    #[schemars(range(min = 1))]
    pub limit: Option<usize>,
    /// Skip this many entries first in `bodies` and in `timeline` (default 0). With `limit` or
    /// `offset`, the reply adds totals and truncation flags for the included lists.
    #[serde(default, deserialize_with = "page_offset")]
    pub offset: Option<usize>,
}

/// `document.inspect`'s `timeline`: the whole timeline, a summary of it, or none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimelineDetail {
    Full,
    Summary,
    Left,
}

const TIMELINE_FORMS: &str = "`timeline` must be true, false or \"summary\"";

impl TimelineDetail {
    /// `timeline` as the handler reads it: absent or `null` is the whole timeline.
    pub fn read(v: Option<&Value>) -> Result<Self, &'static str> {
        match v {
            None | Some(Value::Null) | Some(Value::Bool(true)) => Ok(TimelineDetail::Full),
            Some(Value::Bool(false)) => Ok(TimelineDetail::Left),
            Some(Value::String(s)) if s == "summary" => Ok(TimelineDetail::Summary),
            Some(_) => Err(TIMELINE_FORMS),
        }
    }
}

impl<'de> Deserialize<'de> for TimelineDetail {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        TimelineDetail::read(Some(&v)).map_err(|e| D::Error::custom(whole(e)))
    }
}

impl JsonSchema for TimelineDetail {
    fn schema_name() -> Cow<'static, str> {
        "TimelineDetail".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "true: every feature with its state and timing; \"summary\": id, name and type, with error, warning, suppressed and rolled_back only when set; false: no timeline.",
            "anyOf": [{"type": "boolean"}, {"type": "string", "enum": ["summary"]}]
        })
    }
}

/// `document.inspect`'s `bodies`: each body in full, only the names, or none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodiesDetail {
    Full,
    Names,
    Left,
}

const BODIES_FORMS: &str = "`bodies` must be true, false or \"names\"";

impl BodiesDetail {
    /// `bodies` as the handler reads it: absent or `null` is every body in full.
    pub fn read(v: Option<&Value>) -> Result<Self, &'static str> {
        match v {
            None | Some(Value::Null) | Some(Value::Bool(true)) => Ok(BodiesDetail::Full),
            Some(Value::Bool(false)) => Ok(BodiesDetail::Left),
            Some(Value::String(s)) if s == "names" => Ok(BodiesDetail::Names),
            Some(_) => Err(BODIES_FORMS),
        }
    }
}

impl<'de> Deserialize<'de> for BodiesDetail {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        BodiesDetail::read(Some(&v)).map_err(|e| D::Error::custom(whole(e)))
    }
}

impl JsonSchema for BodiesDetail {
    fn schema_name() -> Cow<'static, str> {
        "BodiesDetail".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "true: each body as `measure` says; \"names\": only the body names, nothing measured; false: no bodies.",
            "anyOf": [{"type": "boolean"}, {"type": "string", "enum": ["names"]}]
        })
    }
}

/// What `document.inspect` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DocumentInspectResult {
    /// The design's name.
    pub name: String,
    /// Its length unit.
    pub units: String,
    /// Its metadata object as saved, other tools' keys included.
    pub metadata: Map<String, Value>,
    /// The file it is saved in; `null` when it has none.
    pub path: Option<String>,
    /// Whether it has changes that are not saved.
    pub dirty: bool,
    /// How many times the session's design changed.
    pub revision: u64,
    /// The sketch being edited, by feature id; `null` when none.
    pub active_sketch: Option<u64>,
    /// The timeline marker: features from this index on are rolled back.
    pub marker: usize,
    /// The design's parameters.
    pub params: Vec<DocumentParam>,
    /// Its features, in timeline order (in short with `timeline: "summary"`); left out with
    /// `timeline: false`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeline: Option<Vec<TimelineRow>>,
    /// Total features in the timeline; present only when `limit` or `offset` is given and
    /// `timeline` is included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline_total: Option<usize>,
    /// Whether more timeline features follow this page; present only when `limit` or `offset` is
    /// given and `timeline` is included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline_truncated: Option<bool>,
    /// Its timeline folders, including empty folders. Left out with `timeline: false`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeline_folders: Option<Vec<TimelineFolder>>,
    /// Its bodies (only their names with `bodies: "names"`); left out with `bodies: false`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bodies: Option<DocumentBodies>,
    /// Total bodies in the design; present only when `limit` or `offset` is given and `bodies` is
    /// included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bodies_total: Option<usize>,
    /// Whether more bodies follow this page; present only when `limit` or `offset` is given and
    /// `bodies` is included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bodies_truncated: Option<bool>,
    /// Starting index applied to `bodies` and `timeline`; present only when `limit` or `offset`
    /// is given and at least one of those lists is included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<usize>,
    /// Whether either `bodies` or `timeline` has more entries after this page; present only when
    /// `limit` or `offset` is given and at least one of those lists is included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
    /// Its sketches.
    pub sketches: Vec<DocumentSketch>,
    /// What is selected, each as the selection commands take it.
    #[schemars(with = "Vec<Map<String, Value>>")]
    pub selection: Value,
    /// How many undo steps there are.
    pub undo: usize,
    /// How many redo steps there are.
    pub redo: usize,
    /// With `history`: the undo steps `edit.undo` would take, the next one first. Left out
    /// otherwise, and when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub undo_history: Vec<HistoryStep>,
    /// With `history`: the redo steps `edit.redo` would take, the next one first. Left out
    /// otherwise, and when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub redo_history: Vec<HistoryStep>,
    /// The parts of the origin that are hidden, by name.
    pub hidden_origin: Vec<String>,
    /// What imports found wrong with the geometry of the parts they brought in, as the Browser
    /// marks it; left out when nothing is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub defects: Vec<GeometryDefect>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One undo or redo step in `document.inspect`'s `history`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct HistoryStep {
    /// The step's label, as `edit.undo` answers it in `undone` (`Update Links`).
    pub label: String,
    /// How many commands the step takes back at once: 1, or more for a step that grouped several.
    pub steps: usize,
}

/// A folder in `document.inspect`'s timeline.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TimelineFolder {
    /// The folder id, as `timeline.inspect {group}` takes it.
    #[schemars(with = "u64")]
    pub id: solidcraft_doc::ids::ObjectId,
    pub name: String,
    /// The parent folder id, or `null` at the top level.
    #[schemars(with = "Option<u64>")]
    pub parent: Option<solidcraft_doc::ids::ObjectId>,
    /// The feature ids directly in this folder.
    pub features: Vec<u64>,
    /// The joint ids directly in this folder.
    pub joints: Vec<u64>,
}

/// What an import found wrong with a part's geometry: on the body made of the part, or, for a
/// part that was not imported, on the component that would have held it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GeometryDefect {
    /// The body made of the part; absent for a part that was not imported.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// The component (id) that holds a part that was not imported, or the nearest one above it
    /// that the import made.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub component: Option<u64>,
    /// What kind of problem: `imported_as_surfaces`, `face_left_out`, `open_body`,
    /// `faces_not_shown`, `needs_repair`, `repaired`, `not_imported` or `refused`.
    pub kind: String,
    /// The import's note, in its own words.
    pub detail: String,
}

/// A parameter of the design.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DocumentParam {
    pub name: String,
    /// What it is defined as.
    pub expression: String,
    /// `mm`, `deg` or empty (no unit).
    pub unit: String,
    /// What the expression comes to, in mm for a length and degrees for an angle; `null` when
    /// it doesn't evaluate.
    pub value: Option<f64>,
    /// Its value in its own unit, as the Parameters window shows it; `null` when it doesn't evaluate.
    pub display_value: Option<f64>,
    /// Whether a dimension or feature made it, not the user.
    pub model: bool,
    pub comment: String,
    /// Why the expression doesn't evaluate; `null` when it does.
    pub error: Option<String>,
}

/// A failed kernel call's stable code: equal for two failures of one kind at one place in the
/// kernel, whatever the design, its numbers or its names, so failures are grouped by it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ErrorCodeReply {
    /// The kernel call that failed, such as `blend`.
    pub call: String,
    /// The kernel's number for the kind of failure, never reused; 0 for one the kernel's
    /// operations library decided itself.
    pub kind: u16,
    /// The kernel routine that failed (a module path), or for kind 0 the library's name of the
    /// error.
    pub operation: String,
    /// The kernel's class of the error: `refusal` (a fact of the geometry: change the input),
    /// `defect` (the kernel's fault), `port_failure` (a part of the kernel not ported, or a
    /// preparation it needs), or `unclassed` (none of them, and every failure of kind 0).
    pub class: String,
}

impl From<&solidcraft_kernel::ErrorCode> for ErrorCodeReply {
    fn from(c: &solidcraft_kernel::ErrorCode) -> Self {
        ErrorCodeReply { call: c.call.clone(), kind: c.kind, operation: c.operation.clone(), class: c.class.clone() }
    }
}

/// A feature of the timeline.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TimelineEntry {
    pub id: u64,
    pub name: String,
    /// The feature's kind, such as `Extrude`.
    #[serde(rename = "type")]
    pub kind: String,
    pub suppressed: bool,
    /// Whether the timeline marker has rolled it back.
    pub rolled_back: bool,
    /// Why it failed; `null` when it did not.
    pub error: Option<String>,
    /// The stable code of the kernel call it failed with; present only when it failed with one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<ErrorCodeReply>,
    pub warning: Option<String>,
    /// An informational message when a hole's start moved to the first face.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// A notice when a join kept touching bodies separate, with the edit to make one body.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice: Option<super::features::FeatureNotice>,
    /// How long it took to evaluate (ms); `null` when it has no result, or the design was opened
    /// from a file that keeps no times (all but a model cache too large to hold every state) and
    /// the feature was not evaluated since.
    pub ms: Option<f64>,
}

/// A feature of `document.inspect`'s timeline: in full, or in short with `timeline: "summary"`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum TimelineRow {
    Full(TimelineEntry),
    Summary(TimelineSummary),
}

/// A feature in short: what it is, and only the states it has.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TimelineSummary {
    pub id: u64,
    pub name: String,
    /// The feature's kind, such as `Extrude`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Why it failed; present only when it did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The stable code of the kernel call it failed with; present only when it failed with one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<ErrorCodeReply>,
    /// Present only when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// An informational message when a hole's start moved to the first face.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// A notice when a join kept touching bodies separate, with the edit to make one body.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice: Option<super::features::FeatureNotice>,
    /// Present, and true, only when it is suppressed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suppressed: Option<bool>,
    /// Present, and true, only when the timeline marker has rolled it back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rolled_back: Option<bool>,
}

/// `document.inspect`'s bodies: each in full, or only their names with `bodies: "names"`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum DocumentBodies {
    Full(Vec<DocumentBody>),
    Names(Vec<String>),
}

/// A body of the design: measured with `measure`, else with the feature that made it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DocumentBody {
    #[serde(flatten)]
    pub detail: DocumentBodyDetail,
    /// Whether it is shown: false when it is hidden itself, by a placement above it, by its
    /// Browser folder or by an Isolate.
    pub visible: bool,
    /// Present, and true, when the timeline is rolled back and the body is deleted further on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removed_later: Option<bool>,
}

/// What a body entry says of the body itself.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum DocumentBodyDetail {
    /// Without `measure`.
    Listed {
        name: String,
        /// The feature that made it, by id.
        feature: u64,
    },
    /// With `measure`.
    Measured(Box<BodyMeasurement>),
}

/// One body measured: its name and the measurement or why there is none.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BodyMeasurement {
    pub name: String,
    #[serde(flatten)]
    pub outcome: BodyOutcome,
}

/// A body's measurement.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum BodyOutcome {
    Measured(BodyFigures),
    Failed(BodyFailure),
}

/// The measurements of a body.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BodyFigures {
    /// Whether it encloses a volume.
    pub closed: bool,
    /// Its volume (mm³); `null` unless it is closed.
    pub volume_mm3: Option<f64>,
    /// Its surface area (mm²).
    pub area_mm2: f64,
    /// Its centre of mass at uniform density; `null` unless it is closed.
    pub center_of_mass: Option<[f64; 3]>,
    pub bbox: BoundingBox,
    /// Faces, with split pieces of one analytic surface counted once. These, the edges and the
    /// vertices count the body's stored B-rep: a sheet metal body's perforation holes, which its
    /// volume, area and centre of mass leave out, are not in it and are not counted.
    pub faces: i64,
    pub edges: i64,
    pub vertices: i64,
    /// The merged faces by kind of surface.
    pub face_types: BTreeMap<String, usize>,
    /// The kernel's own counts, which split closed curves and surfaces.
    pub kernel: KernelCounts,
    /// What volume, area and centre come from: `smlib` (exact) or `mesh` (a mesh body's own
    /// triangles).
    pub measured_by: String,
    /// Anything the measurement says about itself.
    pub notes: Vec<String>,
}

/// Why a body has no measurement.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BodyFailure {
    pub error: String,
    /// The counts known of a body that could not be measured, where a reply has them
    /// (`inspect.measure` has none).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub faces: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edges: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vertices: Option<i64>,
}

/// An axis-aligned box (mm).
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct BoundingBox {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

/// A body's topology counts as the kernel has them.
#[derive(Debug, Serialize, JsonSchema)]
pub struct KernelCounts {
    pub faces: usize,
    pub edges: usize,
    pub vertices: usize,
    pub shells: usize,
}

/// A sketch of the design, in short.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DocumentSketch {
    /// Its feature id.
    pub id: u64,
    pub name: String,
    /// Its remaining degrees of freedom (0: fully constrained), its drawn 3D curves' included.
    pub dof: usize,
    pub status: SketchStatus,
    /// Whether its 3D constraints hold (true when it has none, #10608).
    pub wires_ok: bool,
    /// How many curves it has.
    pub curves: usize,
    /// How many profiles it closes.
    pub profiles: usize,
    /// Whether it is shown.
    pub visible: bool,
    /// With `sketch_counts`: where it lies.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<Map<String, Value>>")]
    pub plane: Option<Value>,
    /// With `sketch_counts`: how many points it has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub points: Option<usize>,
    /// With `sketch_counts`: how many constraints it has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub constraints: Option<usize>,
}

/// Whether a sketch's constraints solved.
#[derive(Clone, Copy, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SketchStatus {
    Solved,
    Failed,
}

impl From<solidcraft_sketch::SolveStatus> for SketchStatus {
    fn from(s: solidcraft_sketch::SolveStatus) -> Self {
        match s {
            solidcraft_sketch::SolveStatus::Solved => SketchStatus::Solved,
            solidcraft_sketch::SolveStatus::Failed => SketchStatus::Failed,
        }
    }
}

/// The design's id and the revision its contents were last seen under (`document.revision`):
/// the command reads no keys.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DocumentRevisionParams {}

/// What `document.revision` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RevisionResult {
    /// The design's persistent identity, kept through saving and reopening.
    pub document_id: String,
    /// What the design was last seen under: a new number whenever the design, what is hidden or a
    /// component's uncaptured position changes, never on a selection or a view; from one counter
    /// for the whole run, so it never repeats.
    pub revision: u64,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// `doc.info` reads no keys.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DocInfoParams {}

/// A design file's size and time when the design was opened from it or last saved to it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct DiskStamp {
    /// The file's size in bytes.
    pub len: u64,
    /// Its modification time in nanoseconds since the Unix epoch, as a decimal string (larger than a
    /// JSON number holds exactly); null where the file system keeps no time.
    pub modified_ns: Option<String>,
}

/// What `doc.info` returns. In a plugin run: the design the run started on, as it was before the run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct DocInfoResult {
    /// The design's file; null until it is first saved.
    pub path: Option<String>,
    /// Opened read-only: a save to its own file is refused.
    pub read_only: bool,
    /// It has changes its file does not hold (as `document.inspect`'s `dirty`).
    pub unsaved: bool,
    /// The file's size and time when the design was opened or last saved; null without a file, in
    /// the browser, or when they could not be read then.
    pub disk: Option<DiskStamp>,
    /// This open design's id, as `document.revision` gives it.
    pub document_id: String,
    /// The SolidCraft version that answers this, from its running build. A plug-in records it with
    /// what it writes, to say which SolidCraft made it.
    pub version: String,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// The world-coordinate box used to filter measured bodies.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MeasureRegion {
    pub min: super::types::Point3,
    pub max: super::types::Point3,
}

/// How a body's bounding box must meet the query region.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MeasureRegionMode {
    Intersects,
    Inside,
}

/// How `inspect.measure` selects: bodies, or picked items (one or two, or three or more round
/// ones for their spacing). With `items`, `bodies` and
/// `names_only` are not read, so the check leaves them alone.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MeasureKeys {
    /// The bodies to measure, by name. Default: all. Not read with `items`.
    #[serde(default, deserialize_with = "body_names", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "body_names_schema")]
    pub bodies: Option<Vec<String>>,
    /// One body to measure, by name, instead of `bodies` (both together are refused). Not read
    /// with `items`.
    #[serde(default, deserialize_with = "body_name", skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// Give each body's name and its definition's and measure nothing. With `limit` and no body or
    /// box filter, pages can reach placements beyond the geometry walk. Default: false. Not read
    /// with `items`.
    #[serde(default)]
    pub names_only: Option<bool>,
    /// Keep only the stage-check fields per body (`name`, `volume_mm3`, `bbox`, `faces`, `closed`,
    /// or `name` and `error`) and `total` (`volume_mm3`, `bbox`). Default: false. Ignored with
    /// `items`, `count_only` or `names_only`.
    #[serde(default)]
    pub summary: Option<bool>,
    /// Return only `body_count` (matching `bodies` and `within`/`mode`), without listing or
    /// measuring bodies. Without a body or box filter this counts repeated placements beyond the
    /// geometry walk when the assembly depth and count fit. Default: false. Refused with `items`.
    #[serde(default)]
    pub count_only: Option<bool>,
    /// At most this many bodies in the reply; adds `offset` and `truncated`, while `body_count`
    /// keeps the total matching count and `total` sums the returned page. Large name pages may be
    /// shortened to limit memory use. When `truncated`, advance `offset` by the number of returned
    /// bodies. Default: all. Refused with `items`, not read with `count_only`.
    #[serde(default, deserialize_with = "page_limit")]
    #[schemars(range(min = 1))]
    pub limit: Option<usize>,
    /// Skip this many matching bodies first (default 0); adds `offset` and `truncated`. Refused
    /// with `items`, not read with `count_only`.
    #[serde(default, deserialize_with = "page_offset")]
    pub offset: Option<usize>,
    /// Limit the bodies to a world-coordinate box (mm), inclusive of its boundary.
    #[serde(default, deserialize_with = "super::types::present")]
    #[schemars(with = "MeasureRegion")]
    pub within: Option<MeasureRegion>,
    /// Intersects (default) includes touching boxes; inside requires full containment.
    #[serde(default, deserialize_with = "super::types::present")]
    #[schemars(with = "MeasureRegionMode")]
    pub mode: Option<MeasureRegionMode>,
    /// One or two selections to measure, instead of bodies: a face or edge `{type, body, point}`,
    /// `{type, body, index}` (as `model.faces` and `model.edges` list it) or both, or a body,
    /// vertex, sketch curve or profile as `Sel` has it. Or 3 to 64 round edges or cylinder faces
    /// with parallel axes (a row of holes, a bolt circle), for their `spacing`. Or 2 to 64 edges of
    /// one body that make one closed flat loop, in any order, for the area inside (`enclosed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "items_schema")]
    pub items: Option<Vec<Value>>,
}

/// The most items `inspect.measure` takes.
pub(crate) const MEASURE_MAX_ITEMS: usize = 64;
/// What `inspect.measure` says of a number of items it cannot measure together.
pub(crate) const MEASURE_ITEM_COUNT: &str = "measure one or two items, three or more round edges or holes, or the edges of one closed flat loop";
/// What `inspect.measure` says of more than [`MEASURE_MAX_ITEMS`] items.
pub(crate) const MEASURE_TOO_MANY: &str = "measure at most 64 items";

fn items_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "array", "items": {"type": "object"}, "minItems": 1, "maxItems": 64})
}

/// `inspect.measure`'s parameters: [`MeasureKeys`], read as the handler reads them: with `items`
/// given (even as `null`) only `items` is read; without it, `bodies` and `names_only`.
#[derive(Debug)]
pub struct MeasureParams(pub MeasureKeys);

impl<'de> Deserialize<'de> for MeasureParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        if let Some(items) = value.get("items") {
            let list = items.as_array().ok_or_else(|| D::Error::custom(whole("`items` must be a list of selections")))?;
            if list.is_empty() {
                return Err(D::Error::custom(whole(MEASURE_ITEM_COUNT)));
            }
            if list.len() > MEASURE_MAX_ITEMS {
                return Err(D::Error::custom(whole(MEASURE_TOO_MANY)));
            }
            if value.get("within").is_some() || value.get("mode").is_some() {
                return Err(D::Error::custom(whole("`within` and `mode` cannot be combined with `items`")));
            }
            if ["count_only", "limit", "offset"].iter().any(|k| value.get(k).is_some()) {
                return Err(D::Error::custom(whole(MEASURE_ITEMS_NO_PAGING)));
            }
            return Ok(MeasureParams(MeasureKeys {
                bodies: None,
                body: None,
                names_only: None,
                summary: None,
                count_only: None,
                limit: None,
                offset: None,
                within: None,
                mode: None,
                items: Some(list.clone()),
            }));
        }
        if ["body", "bodies"].iter().all(|k| value.get(k).is_some_and(|v| !v.is_null())) {
            return Err(D::Error::custom(whole(MEASURE_BODY_AND_BODIES)));
        }
        super::path_de::deserialize_value(&value).map(MeasureParams).map_err(|e| D::Error::custom(located(&e)))
    }
}

impl JsonSchema for MeasureParams {
    fn schema_name() -> Cow<'static, str> {
        "MeasureParams".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        MeasureKeys::json_schema(generator)
    }
}

/// What `inspect.measure` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeasureResult {
    #[serde(flatten)]
    pub measured: Measured,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// The shapes of `inspect.measure`'s reply.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Measured {
    /// With `items`.
    Items(Box<MeasuredItems>),
    /// With `count_only`.
    Count(BodyCount),
    /// With `names_only`.
    Names(BodyNames),
    /// With `summary`.
    Summary(MeasuredSummary),
    /// Bodies.
    Bodies(MeasuredBodies),
}

/// How many world bodies matched (`count_only: true`).
#[derive(Debug, Serialize, JsonSchema)]
pub struct BodyCount {
    pub body_count: usize,
    /// What the reply says of itself, such as bodies of an assembly too large to walk whole left
    /// out of the count. Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// Each world body's name and its definition's.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BodyNames {
    pub body_count: usize,
    pub bodies: Vec<BodyName>,
    /// Starting index applied to `bodies`; present only when `limit` or `offset` is given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<usize>,
    /// Whether more bodies follow this page; present only when `limit` or `offset` is given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
    /// What the reply says of itself, such as bodies of an assembly too large to walk whole left
    /// out of the list. Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// A body by its name and its definition's.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BodyName {
    pub name: String,
    pub definition: String,
}

/// The bodies measured, with their totals.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeasuredBodies {
    pub body_count: usize,
    pub bodies: Vec<MeasuredBody>,
    /// Starting index applied to `bodies`; present only when `limit` or `offset` is given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<usize>,
    /// Whether more bodies follow this page; present only when `limit` or `offset` is given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
    pub total: MeasureTotal,
    /// The bodies that could not be measured at all, with why. They are in none of the totals
    /// (not in `open_bodies_skipped` either, which counts bodies that enclose no volume).
    /// Omitted when every body measured.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unmeasured_bodies: Vec<UnmeasuredBody>,
    /// What the reply says of itself, such as bodies left out of the totals. Omitted when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// A body `inspect.measure` could not measure.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UnmeasuredBody {
    /// Its name.
    pub body: String,
    /// Why it has no measurement.
    pub reason: String,
}

/// A body measured, with its material and mass.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeasuredBody {
    #[serde(flatten)]
    pub measurement: BodyMeasurement,
    /// Its material's name.
    pub material: String,
    /// The material's density; only for a body with a volume.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub density_g_cm3: Option<f64>,
    /// Its mass (g); only for a body with a volume, and 0 for one left out of the mass
    /// (`body.mass`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mass_g: Option<f64>,
    /// True for a sheet metal body, whose counts are its own, with round holes as the design
    /// shows them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sheet_metal: Option<bool>,
}

/// The sum over the bodies measured.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeasureTotal {
    /// How many bodies are left out of the volume and mass because they enclose none.
    pub open_bodies_skipped: usize,
    pub volume_mm3: f64,
    pub area_mm2: f64,
    pub mass_g: f64,
    pub faces: u64,
    pub edges: u64,
    pub vertices: u64,
    /// Union of the measured bodies' bounding boxes in the returned page (mm). Omitted when no
    /// measured body has finite bounds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox: Option<BoundingBox>,
}

/// Summary of measured bodies (`summary: true`). Omits `unmeasured_bodies`; failed bodies carry
/// `{name, error}` in `bodies`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeasuredSummary {
    pub body_count: usize,
    pub bodies: Vec<SummaryBody>,
    /// Starting index applied to `bodies`; present only when `limit` or `offset` is given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<usize>,
    /// Whether more bodies follow this page; present only when `limit` or `offset` is given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
    pub total: SummaryTotal,
    /// What the reply says of itself, such as bodies left out of the totals. Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// One body in a `summary: true` reply.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SummaryBody {
    pub name: String,
    #[serde(flatten)]
    pub outcome: SummaryBodyOutcome,
}

/// The summary fields for a measured body, or the error when it could not be measured.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum SummaryBodyOutcome {
    Measured(SummaryBodyFigures),
    Failed(SummaryBodyFailure),
}

/// The stage-check figures of one measured body.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SummaryBodyFigures {
    pub closed: bool,
    pub volume_mm3: Option<f64>,
    pub bbox: BoundingBox,
    pub faces: i64,
}

/// Why a body could not be measured in a summary reply.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SummaryBodyFailure {
    pub error: String,
}

/// The summary totals over the returned page.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SummaryTotal {
    pub volume_mm3: f64,
    /// Union of the measured bodies' bounding boxes in the returned page (mm). Omitted when no
    /// measured body has finite bounds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox: Option<BoundingBox>,
}

/// Signed offsets in mm along a placed part's axes. Each offset uses the same
/// two points, in the same order, as the corresponding world offset.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PartOffsets {
    /// The complete occurrence path from the assembly root.
    pub path: Vec<u64>,
    /// The displayed name of the occurrence.
    pub name: String,
    /// Closest points.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delta: Option<[f64; 3]>,
    /// Farthest points.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_delta: Option<[f64; 3]>,
    /// Centres or axes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub center_delta: Option<[f64; 3]>,
}

/// The picked items measured: each item, then what its shape gives (for one item), what lies
/// between the two, the spacing of three or more round ones, or the area inside a loop of edges.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct MeasuredItems {
    /// Each item described: its kind, what it is and its own figures.
    pub items: Vec<Map<String, Value>>,
    /// One item that is round: its diameter (mm).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<f64>")]
    pub diameter: Option<Value>,
    /// Its radius (mm).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<f64>")]
    pub radius: Option<Value>,
    /// A full circle's circumference (mm).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<f64>")]
    pub circumference: Option<Value>,
    /// An arc's sweep in degrees; two items: the angle between them.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<f64>")]
    pub angle_deg: Option<Value>,
    /// An arc's length (mm).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<f64>")]
    pub arc_length: Option<Value>,
    /// One round item's centre.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<[f64; 3]>")]
    pub center: Option<Value>,
    /// One slot: its `width`, `center_distance`, `overall_length` and the two `centers`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<Map<String, Value>>")]
    pub slot: Option<Value>,
    /// One slot: where its first end is centred; two items: the first item's centre.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub center_from: Option<[f64; 3]>,
    /// One slot: its second end's centre; two items: the second's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub center_to: Option<[f64; 3]>,
    /// Two items: the closest distance between them (mm).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distance_mm: Option<f64>,
    /// Two items: where it starts on the first. A coordinate is `null` where it isn't a number: two planes that meet have no
    /// such point to name (their distance is 0).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<[Option<f64>; 3]>")]
    pub from: Option<[f64; 3]>,
    /// Two items: where it ends on the second. A coordinate is `null` where it isn't a number: two planes that meet have no
    /// such point to name (their distance is 0).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<[Option<f64>; 3]>")]
    pub to: Option<[f64; 3]>,
    /// Two items: `to` minus `from`. A coordinate is `null` where it isn't a number: two planes that meet have no
    /// such point to name (their distance is 0).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<[Option<f64>; 3]>")]
    pub delta: Option<[f64; 3]>,
    /// Two items: the closest distance, as `distance_mm`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    /// Two items: `false` when the closest distance is approximate: between edges, faces,
    /// vertices or whole bodies of a solid or surface body, measured on the display mesh because
    /// the kernel's exact solve gave no answer for them, or between two edges, on their exact
    /// curves but not proved the closest (`closest_note` says why, and how much less it could be).
    /// Absent where it is exact, and for mesh bodies, whose triangles are their geometry.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closest_exact: Option<bool>,
    /// Two items: why the closest distance is approximate (`closest_exact` false).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closest_note: Option<String>,
    /// Two items: the farthest distance (mm).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_from: Option<[f64; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_to: Option<[f64; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_delta: Option<[f64; 3]>,
    /// Two items: the distance between their centres (or from an axis) (mm).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub center_distance: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub center_delta: Option<[f64; 3]>,
    /// Only for two faces on the same occurrence, alongside their world offsets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part_offsets: Option<PartOffsets>,
    /// Two items: which distance is the one to read, `center` or `min`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measure: Option<MeasureKind>,
    /// Three or more round items: their spacing, centre to centre.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spacing: Option<Spacing>,
    /// Two or more edges of one body that make one closed flat loop: the area inside it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enclosed: Option<EnclosedArea>,
    /// One flat face of a solid or surface body, or such a face and a straight line that runs along
    /// it: the face's second moments of area.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub area_moments: Option<AreaMoments>,
}

/// What a closed flat loop of edges bounds, whether or not there is a face across it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, JsonSchema)]
pub struct EnclosedArea {
    /// The area inside the loop (mm²).
    pub area_mm2: f64,
    /// The length of its edges together (mm).
    pub perimeter_mm: f64,
}

/// A flat face's second moments of area about axes in the face through its centroid.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct AreaMoments {
    /// The face's centroid.
    pub centroid: [f64; 3],
    /// The direction of the X axis: along the picked line, else along the world's X as seen on the
    /// face, or its Y on a face square to X.
    pub x_axis: [f64; 3],
    /// The direction of the Y axis: a quarter turn to the left of X, seen from outside the body.
    pub y_axis: [f64; 3],
    /// ∫ y² dA (mm⁴): bending about the X axis.
    pub ixx_mm4: f64,
    /// ∫ x² dA (mm⁴): bending about the Y axis.
    pub iyy_mm4: f64,
    /// ∫ x·y dA (mm⁴).
    pub ixy_mm4: f64,
}

/// What the centres of three or more round items lie on, seen along their axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpacingPattern {
    /// One straight line: a row of holes.
    Line,
    /// One circle: a bolt circle.
    Circle,
    /// Neither: the gaps are in the order the items were given.
    None,
}

/// The spacing of three or more round items with parallel axes (holes along a row or round a
/// bolt circle): the centre-to-centre gaps of neighbours, measured in the plane through the
/// first item's centre square to its axis.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Spacing {
    pub pattern: SpacingPattern,
    /// The items (indices into `items`) in order along the row or round the circle (about the
    /// first item's axis, from the first item); for `none`, as given.
    pub order: Vec<usize>,
    /// The centre-to-centre distance (mm) of each neighbouring pair in `order`. A circle has
    /// one more: from the last item back to the first.
    pub gaps: Vec<f64>,
    /// The two centres each gap lies between.
    pub gap_points: Vec<[[f64; 3]; 2]>,
    /// The distance (mm) from the first centre in `order` to the last.
    pub span: f64,
    /// Whether every gap is the same.
    pub even: bool,
    /// The gap (mm) when they are even; otherwise the gap most of the others share, absent when
    /// no two gaps are the same.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pitch: Option<f64>,
    /// The gaps (indices into `gaps`) that differ from `pitch`.
    pub odd_gaps: Vec<usize>,
    /// A circle: the pitch-circle diameter (mm).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pcd: Option<f64>,
    /// A circle: the pitch circle's centre.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pcd_center: Option<[f64; 3]>,
    /// A circle: the angle at its centre between neighbours, in degrees, one for each gap.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub angle_deg: Option<Vec<f64>>,
    /// A circle with even gaps: the angle between neighbouring holes, in degrees.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub angle_pitch_deg: Option<f64>,
}

/// Which of two items' distances is the one to read.
#[derive(Clone, Copy, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MeasureKind {
    Center,
    Min,
}

/// List every command: its id, label, category, ribbon placements, icon, shortcut, parameter prose and
/// whether it can run now.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct CommandsParams {}

/// One command of `engine.commands`' list.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CommandEntry {
    /// The command's id, such as `solid.extrude`.
    pub id: String,
    /// The command’s own label, not its ribbon caption.
    pub label: String,
    /// The command’s legacy tab category, not its ribbon placement.
    pub tab: String,
    /// The command’s own category, not its ribbon placement.
    pub panel: String,
    /// Default built-in ribbon placements, in English; empty when absent.
    pub ribbon: Vec<crate::ribbon::Placement>,
    pub icon: String,
    pub shortcut: Option<String>,
    /// The parameter documentation, as prose (`engine.describe` has the schemas).
    pub params: String,
    /// Whether it can run in the session's state now.
    pub enabled: bool,
    pub state: crate::cmd::state::CommandState,
    /// Why it can't; `null` when it can.
    pub disabled_reason: Option<String>,
    /// For a command that is planned and not built yet: what is planned.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub planned: Option<String>,
}

impl From<crate::cmd::CommandInfo> for CommandEntry {
    fn from(c: crate::cmd::CommandInfo) -> Self {
        CommandEntry {
            id: c.id.into(),
            label: c.label.into(),
            tab: c.tab.into(),
            panel: c.panel.into(),
            ribbon: c.ribbon,
            icon: c.icon.into(),
            shortcut: c.shortcut.map(Into::into),
            params: c.params.into(),
            enabled: c.enabled,
            state: c.state,
            disabled_reason: c.disabled_reason,
            planned: c.planned.map(Into::into),
        }
    }
}

/// `material.list` takes no parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MaterialListParams {}

/// What `material.list` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MaterialListResult {
    /// The built-in materials, then the design's own.
    pub materials: Vec<ListedMaterial>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A material in the list.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ListedMaterial {
    /// A built-in material.
    BuiltIn {
        name: String,
        /// Its density (g/cm³).
        density_g_cm3: f64,
    },
    /// One this design defines, with `user` true, its look and its physical card when it has
    /// one.
    Design(Box<MaterialReply>),
}

/// A name as `material.assign` reads `material`: text, with the handler's message for anything
/// else, `null` included.
fn material_name<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::String(s) => Ok(Some(s)),
        _ => Err(D::Error::custom(whole("`material` must be a material name"))),
    }
}

/// Give bodies a physical material (a built-in one, or one made with `material.create`), which
/// their mass and density come from. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = bodies_and_material_required)]
pub struct MaterialAssignParams {
    // Optional in the type and required in the schema (`bodies_and_material_required`).
    /// The bodies, by name: one or a list, at least one, each an existing body.
    #[serde(default, deserialize_with = "body_names", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "material_bodies_schema")]
    pub bodies: Option<Vec<String>>,
    /// The material's name (Steel, Aluminum, ABS Plastic, …, or one made with `material.create`;
    /// `material.list` lists them). Letter case and spaces at either end don't matter.
    #[serde(default, deserialize_with = "material_name", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "material_schema")]
    pub material: Option<String>,
    /// A library material entry's id (`library.entry.list`), in place of `material`: it is copied
    /// into the design with a receipt (`library.entry.status`) and assigned in the same undo step.
    /// One of SolidCraft's old built-in materials (Steel, ...) is named, not copied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    /// `true`, in place of `material`: the bodies' own material is taken away, so each has the one
    /// of the Frame Member, Endplate Connector or copied body it comes from again. Refused when a
    /// body comes from none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow: Option<bool>,
}

fn material_bodies_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}, "minItems": 1, "maxItems": params::MAX_STRING_LIST}]})
}

fn material_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "string"})
}

/// What `material.assign` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MaterialAssignResult {
    /// The bodies that got the material.
    pub bodies: Vec<String>,
    /// The material's name as the design has it. With `follow`, the one the first body now has.
    pub material: String,
    /// The library entry given, when `entry` named the material.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    /// Whether an earlier copy of the entry was used; absent when nothing was copied (an old
    /// built-in material is named, not copied).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reused: Option<bool>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A sketch by its feature id (a number) or its name, as `sketch.inspect` reads `sketch`.
#[derive(Clone, Debug, PartialEq)]
pub enum SketchTarget {
    Id(u64),
    Name(String),
}

impl<'de> Deserialize<'de> for SketchTarget {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::Number(n) => n.as_u64().map(SketchTarget::Id),
            Value::String(s) => Some(SketchTarget::Name(s)),
            _ => None,
        }
        .ok_or_else(|| D::Error::custom(whole("`sketch` must be an id or a name")))
    }
}

impl JsonSchema for SketchTarget {
    fn schema_name() -> Cow<'static, str> {
        "SketchTarget".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A sketch's feature id (a number, never a name) or its name.",
            "anyOf": [{"type": "integer", "minimum": 0, "maximum": u64::MAX}, {"type": "string"}]
        })
    }
}

/// Read a sketch: its curves, points, constraints, profiles, links and 3D curves, with what is
/// determined and what is not. Read-only.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SketchInspectParams {
    /// The sketch. Default (also `null`): the one being edited.
    #[serde(default)]
    pub sketch: Option<SketchTarget>,
}

/// A sketch plane: its origin and orthonormal axes. Its normal is `x_dir` crossed with `y_dir`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SketchPlaneReply {
    /// The sketch origin, in mm.
    pub origin: [f64; 3],
    /// Sketch X, a unit direction.
    pub x_dir: [f64; 3],
    /// Sketch Y, a unit direction perpendicular to X.
    pub y_dir: [f64; 3],
}

impl From<cad_values::Plane> for SketchPlaneReply {
    fn from(plane: cad_values::Plane) -> Self {
        Self { origin: plane.origin.into(), x_dir: plane.x.into(), y_dir: plane.y.into() }
    }
}

/// What `sketch.inspect` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SketchInspected {
    /// The sketch's feature id.
    pub id: u64,
    pub name: String,
    /// The evaluated plane in its component's coordinates, including resolved face attachments.
    pub plane: SketchPlaneReply,
    /// The frame used by `points[].world`, including pending moves and the active authoring path.
    /// Without an explicit authoring path for the sketch's component, uses its first placement.
    /// If the placed model has no copy of the sketch, uses the component-local `plane`, as the points do.
    pub world_plane: SketchPlaneReply,
    pub status: SketchStatus,
    /// Its remaining degrees of freedom (0: fully constrained).
    pub dof: usize,
    pub fully_constrained: bool,
    /// The planar sketch's own degrees of freedom, its drawn 3D curves' left out (#10608) and
    /// its infinite lines' points sliding along them counted (#28843).
    pub planar_dof: usize,
    /// The constraints still violated after a failed solve.
    pub failing: Vec<String>,
    /// The 3D constraints' solve (#10608): `{ok, dof, failing, ...}`, or null for a sketch with
    /// no drawn 3D curves. Its freedoms are counted in `dof`.
    #[schemars(with = "Option<Map<String, Value>>")]
    pub wires_solve: Value,
    /// The 3D constraints and dimensions, as saved.
    #[schemars(with = "Vec<Map<String, Value>>")]
    pub wire_constraints: Value,
    pub curves: Vec<SketchCurve>,
    pub points: Vec<SketchPoint>,
    pub constraints: Vec<SketchConstraint>,
    pub profiles: Vec<SketchProfile>,
    /// Planar closed loops the 3D sketch curves take part in, in planes of their own (#741):
    /// each has `index`, `area_mm2`, `plane` (origin and unit normal), `centroid`, `curves`, `holes`;
    /// then the closed loops that lie in no plane (#34059), each `index`, `planar: false`, `curves`.
    #[schemars(with = "Vec<Map<String, Value>>")]
    pub profiles_3d: Vec<Value>,
    /// Links to geometry outside the sketch (projections, intersections, includes), as saved.
    #[schemars(with = "Vec<Map<String, Value>>")]
    pub links: Value,
    /// Its 3D curves.
    pub wires: Vec<SketchWire>,
    /// Whether it is shown.
    pub visible: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A curve of a sketch: its id, what it is and how it is held.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SketchCurve {
    pub id: String,
    #[serde(flatten)]
    pub shape: CurveShape,
    pub construction: bool,
    /// Whether it is locked (fixed, or linked).
    pub fixed: bool,
    /// Whether everything that defines it is determined by constraints.
    pub fully_constrained: bool,
    /// For a linked curve: the link that owns it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

/// A fit spline's tangent handle (#6502).
#[derive(Debug, Serialize, JsonSchema)]
pub struct SplineTangentHandle {
    /// The handle's end point.
    pub point: String,
    pub at: Option<[f64; 2]>,
    /// The construction line from its fit point to the handle's end.
    pub curve: Option<String>,
}

/// A curve's kind and its points, by id and (`_at`) by position `[x, y]` in the sketch's plane.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CurveShape {
    Line {
        start: String,
        end: String,
        start_at: Option<[f64; 2]>,
        end_at: Option<[f64; 2]>,
    },
    Circle {
        center: String,
        center_at: Option<[f64; 2]>,
        radius: f64,
    },
    Arc {
        center: String,
        start: String,
        end: String,
        center_at: Option<[f64; 2]>,
        start_at: Option<[f64; 2]>,
        end_at: Option<[f64; 2]>,
        radius: Option<f64>,
    },
    Ellipse {
        center: String,
        /// The end of the major axis.
        major: String,
        center_at: Option<[f64; 2]>,
        major_at: Option<[f64; 2]>,
        minor_radius: f64,
    },
    Spline {
        points: Vec<String>,
        points_at: Vec<Option<[f64; 2]>>,
        /// Whether `points` are control points of a B-spline, not fit points.
        control: bool,
        degree: u8,
        periodic: bool,
        /// A fit spline's tangent handles: the end of each handle and the construction line to it.
        tangent_handles: Vec<SplineTangentHandle>,
        /// A control spline with its own knots (a projected free-form edge).
        #[serde(skip_serializing_if = "Option::is_none")]
        knots: Option<Vec<f64>>,
        /// Its weights, when it has any.
        #[serde(skip_serializing_if = "Option::is_none")]
        weights: Option<Vec<f64>>,
    },
    Conic {
        start: String,
        end: String,
        apex: String,
        start_at: Option<[f64; 2]>,
        end_at: Option<[f64; 2]>,
        apex_at: Option<[f64; 2]>,
        rho: f64,
    },
}

/// A point of a sketch.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SketchPoint {
    pub id: String,
    /// Its position `[x, y]` in the sketch's plane (mm).
    pub at: [f64; 2],
    /// Where that is in the design (mm).
    pub world: [f64; 3],
    /// Whether it is locked (fixed, or linked).
    pub fixed: bool,
    /// For a linked point: the link that owns it; `null` otherwise.
    pub link: Option<String>,
    /// For a point placed by parameters: the expressions that place it (a coordinate without one
    /// is the number in `at`). Such a point is `fixed` and follows them; release it with
    /// `sketch.constraint.fix` and `fixed: false`. Absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixed_by: Option<PointFixedBy>,
    pub fully_constrained: bool,
}

/// The expressions that place a point, over the design's parameters.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PointFixedBy {
    /// The x coordinate's expression; absent when x is a plain number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<String>,
    /// The y coordinate's expression; absent when y is a plain number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<String>,
}

/// A constraint or dimension: its id, its kind's name and the kind's own fields (`type`, then
/// the points and curves it ties, a value…), as saved.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SketchConstraint {
    pub id: String,
    /// The kind in short, such as `Horizontal`.
    pub name: String,
    /// For a dimension: the parameter that drives it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub param: Option<String>,
    /// With `param`: the parameter's expression; `null` when the design has no such parameter.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub expression: Option<Option<String>>,
    #[serde(flatten)]
    pub kind: Map<String, Value>,
}

/// One trimmed boundary piece of a profile loop, in the loop's direction of travel.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ProfilePiece {
    /// The sketch curve this piece lies on.
    pub curve: String,
    /// Start point `[x, y]` in the sketch's plane (mm).
    pub start: [f64; 2],
    /// End point `[x, y]` in the sketch's plane (mm).
    pub end: [f64; 2],
    /// Normalized parameter range `[t_start, t_end]` on the curve:
    /// lines, arcs and conics run in `[0.0, 1.0]` along the curve's stored direction; circles start
    /// at angle `0` (`center + [radius, 0]`) and run counter-clockwise to `1.0`; ellipses and
    /// multi-span splines use `(segment + u) / segment_count`; free-form curves without exact spans
    /// use arc-length fraction in `[0.0, 1.0]`. A piece crossing the seam of a closed curve continues
    /// past `1.0`; `t_start > t_end` means the loop traverses the curve backwards.
    pub params: [f64; 2],
}

/// A region the sketch closes.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SketchProfile {
    pub index: usize,
    pub area_mm2: f64,
    /// Its centroid `[x, y]` in the sketch's plane.
    pub centroid_sketch: [f64; 2],
    /// The curves of its outer loop, each once, in loop order.
    pub curves: Vec<String>,
    /// The curves of each hole's loop.
    pub holes: Vec<Vec<String>>,
    /// The trimmed boundary pieces of its outer loop, in counter-clockwise loop order.
    pub outer_pieces: Vec<ProfilePiece>,
    /// The trimmed boundary pieces of each hole's loop, in clockwise loop order (aligned with `holes`).
    pub hole_pieces: Vec<Vec<ProfilePiece>>,
}

/// A 3D curve a sketch carries.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SketchWire {
    pub id: String,
    /// How many points its polyline has.
    pub points: usize,
    pub start: Option<[f64; 3]>,
    pub end: Option<[f64; 3]>,
    /// Brush stroke diameter in millimetres, when set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ink_diameter: Option<f64>,
    /// Custom brush stroke sRGB color, when set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ink_color: Option<[u8; 3]>,
    /// For a linked curve: the link that owns it; `null` otherwise.
    pub link: Option<String>,
    /// For an exact circular arc: its geometry; `null` otherwise.
    pub arc: Option<WireArcInfo>,
    /// For a control point spline: its degree and control points; left out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control: Option<WireControlInfo>,
}

/// A control point spline of a 3D sketch: the B-spline over its control points.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WireControlInfo {
    /// The degree of the curve (3: cubic). With fewer control points than the degree plus one,
    /// the curve has one less than their count.
    pub degree: u8,
    /// The control points, in order. The curve passes through the first and the last only.
    pub points: Vec<[f64; 3]>,
}

/// An exact circular arc of a 3D curve.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WireArcInfo {
    pub center: [f64; 3],
    pub radius: f64,
    pub start: [f64; 3],
    pub end: [f64; 3],
    /// Its sweep (degrees).
    pub sweep_deg: f64,
}

/// Check mirror symmetry of body pairs across a principal plane (`XY`, `XZ`, or `YZ`). Read-only.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct InspectSymmetryParams {
    /// Mirror plane: `"XY"`, `"XZ"`, or `"YZ"` (default `"XZ"`, mirroring across Y = `offset`).
    #[serde(default)]
    pub plane: Option<String>,
    /// Coordinate of the mirror plane along its normal axis in mm (default 0).
    #[serde(default)]
    pub offset: Option<f64>,
    /// Explicit `[left, right]` body name pairs to compare. Left out: pairs bodies automatically by
    /// nearest mirrored centroid (and checks straddling bodies for self-symmetry).
    #[serde(default)]
    pub pairs: Option<Vec<[String; 2]>>,
    /// Linear mirror tolerance in mm (default 0.01 mm).
    #[serde(default)]
    pub tolerance: Option<f64>,
}

/// Symmetry metrics for one body pair (or self-symmetric body).
#[derive(Debug, Serialize, JsonSchema)]
pub struct SymmetryPairResult {
    pub a: String,
    pub b: String,
    pub symmetric: bool,
    pub volume_diff_mm3: f64,
    pub volume_diff_pct: f64,
    pub centroid_offset_mm: f64,
    pub bbox_mirror_error_mm: f64,
}

/// What `inspect.symmetry` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InspectSymmetryResult {
    pub plane: String,
    pub offset_mm: f64,
    pub tolerance_mm: f64,
    pub symmetric: bool,
    pub max_volume_diff_mm3: f64,
    pub max_centroid_offset_mm: f64,
    pub max_bbox_mirror_error_mm: f64,
    pub pairs: Vec<SymmetryPairResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Check body clearances above the ground plane defined by two or more contact bodies. Read-only.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct InspectGroundClearanceParams {
    /// Names of 2 or more bodies resting on the ground (e.g. main landing gear and tailwheel, or
    /// three wheel contact bodies).
    pub contacts: Vec<String>,
    /// Names of 1 or more bodies to measure clearance for above the ground plane.
    pub check: Vec<String>,
    /// World up direction (default `[0, 0, 1]`).
    #[serde(default)]
    pub up: Option<[f64; 3]>,
    /// World forward direction used for signed `deck_angle_deg` (default `[1, 0, 0]`).
    #[serde(default)]
    pub forward: Option<[f64; 3]>,
}

/// Ground clearance measurement for one checked body.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GroundClearanceBody {
    pub body: String,
    pub clearance_mm: f64,
    pub clears: bool,
}

/// What `inspect.ground_clearance` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InspectGroundClearanceResult {
    pub plane_origin: [f64; 3],
    pub plane_normal: [f64; 3],
    pub deck_angle_deg: f64,
    pub all_clear: bool,
    pub min_clearance_mm: f64,
    pub bodies: Vec<GroundClearanceBody>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[cfg(test)]
#[path = "inspect_tests.rs"]
mod tests;
