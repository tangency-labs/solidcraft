//! Contracts and result types for the control-net edits in `cmd/net_edits.rs`: Rebuild Surface
//! (`surface.rebuild`), the B-spline faces of a body refitted to a degree and a number of spans
//! within a tolerance; and Convert to NURBS (`surface.convert_to_nurbs`), faces put on their exact
//! NURBS forms.
//!
//! The handler reads its parameters with the same functions as the contract ([`rebuild_faces`],
//! [`net_counts`], [`net_continuity`]), so a key fails with one message either way. Whether a face
//! is there, and whether the kernel can rebuild it within the tolerance, stay the handler's to say.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use solidcraft_kernel::api::record::Vec3;

use super::check::whole;
use super::control_net::Uv;
use super::features::FeatureResult;
use super::types::{FeatureCommon, LengthExpr, feature_common};
use crate::params;

/// The most faces one rebuild picks: as many picks as a command remembers where they were made
/// (`frames`), so each pick is mapped into the frame it was made in.
pub const MAX_REBUILD_FACES: usize = crate::frames::MAX_PICKS;

/// The longest face name a pick takes.
const MAX_NAME: usize = 512;

/// The highest degree a rebuild asks for along u or v.
pub const MAX_DEGREE: u32 = 16;

/// The most control points along u or v a rebuild asks for: spans plus degree.
pub const MAX_POINTS: u32 = 4096;

/// The largest tolerance a rebuild takes, in mm.
pub const MAX_TOLERANCE_MM: f64 = 100.0;

pub(crate) const FACES: &str = "`faces` must list 1 to 4096 faces, each a point [x,y,z] on it or {\"name\": its name}";
pub(crate) const DEGREE: &str = "`degree` must be {\"u\": 1 to 16, \"v\": 1 to 16}";
pub(crate) const SPANS: &str = "`spans` must be {\"u\": at least 1, \"v\": at least 1}, with spans plus degree at most 4096 each way";
pub(crate) const CONTINUITY: &str = "`continuity` must be \"keep\" or \"g0\"";
pub(crate) const BODY: &str = "`body` must be a body's name";
pub(crate) const TOLERANCE: &str = "`tolerance` is required: how far a rebuilt face may move, a length (a bare number is in the design's unit), greater than 0 and at most 100 mm (inspect.control_net_check's presets: print 0.2 mm, machine 0.05 mm)";

/// A face to rebuild: a point on it or its name (`model.faces`).
#[derive(Clone, Debug, PartialEq)]
pub enum RebuildFace {
    Point(Vec3),
    Name(String),
}

/// `v` as a face to rebuild, as both the contract and the handler read it.
fn rebuild_face(v: &Value) -> Option<RebuildFace> {
    if let Some(p) = params::vec3(v) {
        return Some(RebuildFace::Point(p));
    }
    let o = v.as_object().filter(|o| o.len() == 1)?;
    o.get("name").and_then(Value::as_str).filter(|n| !n.trim().is_empty() && n.len() <= MAX_NAME).map(|n| RebuildFace::Name(n.to_owned()))
}

/// `v` as the faces to rebuild: 1 to [`MAX_REBUILD_FACES`] of them.
pub(crate) fn rebuild_faces(v: Option<&Value>) -> Option<Vec<RebuildFace>> {
    let a = v?.as_array().filter(|a| !a.is_empty() && a.len() <= MAX_REBUILD_FACES)?;
    a.iter().map(rebuild_face).collect()
}

/// `v` as a count along u and v (`{"u": n, "v": n}`), each in `range`.
pub(crate) fn net_counts(v: Option<&Value>, range: std::ops::RangeInclusive<u32>) -> Option<Uv<u32>> {
    let o = v?.as_object().filter(|o| o.len() == 2)?;
    let one = |k: &str| o.get(k).and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()).filter(|n| range.contains(n));
    Some(Uv { u: one("u")?, v: one("v")? })
}

/// Whether `spans` and `degree` make nets of at most [`MAX_POINTS`] control points each way.
pub(crate) fn counts_fit(spans: &Uv<u32>, degree: &Uv<u32>) -> bool {
    let fits = |s: u32, d: u32| s.checked_add(d).is_some_and(|n| n <= MAX_POINTS);
    fits(spans.u, degree.u) && fits(spans.v, degree.v)
}

/// What the faces beside a rebuilt face keep with it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RebuildContinuity {
    /// The continuity each edge had: tangent stays tangent, curvature continuous stays so.
    #[default]
    Keep,
    /// Position only.
    G0,
}

/// `v` as a continuity (null: keep), as both the contract and the handler read it.
pub(crate) fn net_continuity(v: Option<&Value>) -> Option<RebuildContinuity> {
    match v {
        None | Some(Value::Null) => Some(RebuildContinuity::Keep),
        Some(v) => match v.as_str()? {
            "keep" => Some(RebuildContinuity::Keep),
            "g0" => Some(RebuildContinuity::G0),
            _ => None,
        },
    }
}

/// `v` as a tolerance in mm when it is a plain number: in range, or `None`. An expression is
/// evaluated by the handler.
pub(crate) fn tolerance_in_range(mm: f64) -> bool {
    mm.is_finite() && mm > 0.0 && mm <= MAX_TOLERANCE_MM
}

/// The faces of a rebuild, as the contract reads them.
#[derive(Clone, Debug, PartialEq)]
pub struct RebuildFaces(pub Vec<RebuildFace>);

impl<'de> Deserialize<'de> for RebuildFaces {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        rebuild_faces(Some(&v)).map(RebuildFaces).ok_or_else(|| D::Error::custom(whole(FACES)))
    }
}

impl JsonSchema for RebuildFaces {
    fn schema_name() -> Cow<'static, str> {
        "RebuildFaces".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<super::types::Point3>();
        json_schema!({
            "description": "The faces to rebuild: points on them, or {\"name\": face name} (model.faces).",
            "type": "array",
            "minItems": 1,
            "maxItems": MAX_REBUILD_FACES,
            "items": {
                "oneOf": [
                    point,
                    {"type": "object", "properties": {"name": {"type": "string", "minLength": 1, "maxLength": MAX_NAME}}, "required": ["name"], "additionalProperties": false}
                ]
            }
        })
    }
}

fn degree<'de, D: Deserializer<'de>>(d: D) -> Result<Uv<u32>, D::Error> {
    let v = Value::deserialize(d)?;
    net_counts(Some(&v), 1..=MAX_DEGREE).ok_or_else(|| D::Error::custom(whole(DEGREE)))
}

fn degree_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "The degree along u and along v: 1 (straight) to 16.",
        "type": "object",
        "properties": {"u": {"type": "integer", "minimum": 1, "maximum": MAX_DEGREE}, "v": {"type": "integer", "minimum": 1, "maximum": MAX_DEGREE}},
        "required": ["u", "v"],
        "additionalProperties": false
    })
}

fn spans<'de, D: Deserializer<'de>>(d: D) -> Result<Uv<u32>, D::Error> {
    let v = Value::deserialize(d)?;
    net_counts(Some(&v), 1..=MAX_POINTS).ok_or_else(|| D::Error::custom(whole(SPANS)))
}

fn spans_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "The spans along u and along v, each of one length over the face's parameter box: at least 1, and spans plus degree at most 4096 each way.",
        "type": "object",
        "properties": {"u": {"type": "integer", "minimum": 1, "maximum": MAX_POINTS}, "v": {"type": "integer", "minimum": 1, "maximum": MAX_POINTS}},
        "required": ["u", "v"],
        "additionalProperties": false
    })
}

fn continuity<'de, D: Deserializer<'de>>(d: D) -> Result<Option<RebuildContinuity>, D::Error> {
    let v = Value::deserialize(d)?;
    net_continuity(Some(&v)).map(Some).ok_or_else(|| D::Error::custom(whole(CONTINUITY)))
}

fn continuity_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"enum": ["keep", "g0", null], "default": "keep"})
}

fn body<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let v = Value::deserialize(d)?;
    super::control_net::body_name(Some(&v)).map(|n| n.map(str::to_owned)).ok_or_else(|| D::Error::custom(whole(BODY)))
}

fn body_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["string", "null"], "minLength": 1})
}

/// Rebuild the B-spline faces of one body: each face's surface refitted to `degree` and `spans`
/// along u and v, its edges and trim kept, and refused unless the new face stays within
/// `tolerance` of the old one by the kernel's certified bound. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RebuildParams {
    /// The body the faces are on; else the body the picks find (all on one body).
    #[serde(default, deserialize_with = "body")]
    #[schemars(schema_with = "body_schema")]
    pub body: Option<String>,
    pub faces: RebuildFaces,
    #[serde(deserialize_with = "degree")]
    #[schemars(schema_with = "degree_schema")]
    pub degree: Uv<u32>,
    #[serde(deserialize_with = "spans")]
    #[schemars(schema_with = "spans_schema")]
    pub spans: Uv<u32>,
    /// How far a rebuilt face may move from the old one at any point: a length, a bare number in
    /// the design's unit, greater than 0 and at most 100 mm (inspect.control_net_check's presets:
    /// print 0.2 mm, machine 0.05 mm).
    pub tolerance: LengthExpr,
    /// What the faces beside a rebuilt face keep with it: `keep` (default) or `g0`.
    #[serde(default, deserialize_with = "continuity")]
    #[schemars(schema_with = "continuity_schema")]
    pub continuity: Option<RebuildContinuity>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// A net's degree and number of control points along u and v.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct RebuiltNet {
    pub degree: Uv<usize>,
    pub count: Uv<usize>,
}

/// One rebuilt face.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct RebuiltFace {
    /// The face's index in the body (the same before and after).
    pub face: usize,
    /// The face's persistent name (`model.faces`), when it has one.
    pub face_name: Option<String>,
    pub before: RebuiltNet,
    pub after: RebuiltNet,
    /// The kernel's certified bound of how far the face moved at any point, in mm.
    pub bound_mm: f64,
    /// The face's exact area before and after, in mm²; null where the kernel gives none.
    pub area_mm2_before: Option<f64>,
    pub area_mm2_after: Option<f64>,
}

/// One edge of a rebuilt face.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct RebuiltEdge {
    /// The edge's index in the body's record.
    pub edge: usize,
    /// How it went into the result: `free` (an open edge of a sheet), `seam` (a closed face's own
    /// seam), `inner` (between two rebuilt faces), `followed` (the face beside it took the new
    /// boundary) or `held` (the new net holds it where it was).
    pub kind: String,
    /// The farthest the faces' boundary along the edge can have moved, in mm (0 where it was
    /// held); the edge's stored curve moved at most that plus its tolerance before the rebuild.
    pub moved_at_most_mm: f64,
    /// The largest angle between the normals of its two uses after the rebuild, in degrees, at the
    /// stations measured along it, with either continuity: the two faces of an edge between two
    /// faces, or the two sides of a closed face's seam. Null for a free edge (one use), or one no
    /// station measured.
    pub angle_after_deg: Option<f64>,
}

/// What `surface.rebuild` returns: [`FeatureResult`]'s fields, plus each rebuilt face and each of
/// their edges.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RebuildResult {
    #[serde(flatten)]
    pub feature: FeatureResult,
    /// The body rebuilt.
    pub body: String,
    /// The tolerance the rebuild was held to, in mm.
    pub tolerance_mm: f64,
    pub faces: Vec<RebuiltFace>,
    pub edges: Vec<RebuiltEdge>,
}

/// Convert faces of one body to their exact NURBS forms (`surface.convert_to_nurbs`): a plane,
/// cylinder, cone, sphere or torus face put on the B-spline surface it is, on the same
/// parameters, its edges, trim and names kept. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ConvertParams {
    /// The body the faces are on; else the body the picks find (all on one body).
    #[serde(default, deserialize_with = "body")]
    #[schemars(schema_with = "body_schema")]
    pub body: Option<String>,
    pub faces: RebuildFaces,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// One converted face.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct ConvertedFace {
    /// The face's index in the body (the same before and after).
    pub face: usize,
    /// The face's persistent name (`model.faces`), when it has one.
    pub face_name: Option<String>,
    /// What its surface was: `plane`, `cylinder`, `cone`, `sphere`, `torus`, ..., or `spline` /
    /// `rational_spline` for a face that was on a B-spline surface already; null where its net
    /// is too large to read.
    pub was: Option<String>,
    /// What it is now: `spline` or `rational_spline` (`model.control_net` reads its net); null
    /// where its net is too large to read.
    pub now: Option<String>,
    /// Whether it was on a B-spline surface already and is left as it is.
    pub already: bool,
    /// The face's exact area before and after, in mm²; null where the kernel gives none.
    pub area_mm2_before: Option<f64>,
    pub area_mm2_after: Option<f64>,
}

/// What `surface.convert_to_nurbs` returns: [`FeatureResult`]'s fields, plus each picked face.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConvertResult {
    #[serde(flatten)]
    pub feature: FeatureResult,
    /// The body converted.
    pub body: String,
    pub faces: Vec<ConvertedFace>,
}
