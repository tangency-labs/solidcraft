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
use serde_json::{Value, json};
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
pub(crate) fn rebuild_face(v: &Value) -> Option<RebuildFace> {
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
    /// The spans along u and v (the knot intervals of non-zero length); null where the net is too
    /// large to read.
    pub spans: Option<Uv<usize>>,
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

pub(crate) const FACE: &str = "`face` must be a point [x,y,z] on the face or {\"name\": its name}";
pub(crate) const DIRECTION: &str = "`direction` must be \"u\" or \"v\" (the knot vector, as model.control_net reads them)";
pub(crate) const VALUE: &str = "`value` must be a finite number on the face's own parameters, strictly inside its knots";
pub(crate) const TIMES: &str = "`times` must be 1 to 16";
pub(crate) const KNOTS: &str = "`knots` must list 1 to 64 knots, each {\"direction\": \"u\"|\"v\", \"value\": number, \"times\"?: 1 to 16}";

/// The most knots one removal names.
pub const MAX_KNOTS: usize = 64;

/// The most times one knot is inserted or removed: a degree's most.
pub const MAX_TIMES: u32 = MAX_DEGREE;

/// A knot vector of a face's net.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KnotAlong {
    U,
    V,
}

/// `v` as a knot vector's name, as both the contract and the handler read it.
pub(crate) fn knot_along(v: Option<&Value>) -> Option<KnotAlong> {
    match v?.as_str()? {
        "u" => Some(KnotAlong::U),
        "v" => Some(KnotAlong::V),
        _ => None,
    }
}

/// `v` as a knot value: a finite number.
pub(crate) fn knot_value(v: Option<&Value>) -> Option<f64> {
    v?.as_f64().filter(|x| x.is_finite())
}

/// `v` as how many times (absent or null: once), 1 to [`MAX_TIMES`].
pub(crate) fn knot_times(v: Option<&Value>) -> Option<u32> {
    match v {
        None | Some(Value::Null) => Some(1),
        Some(v) => v.as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| (1..=MAX_TIMES).contains(n)),
    }
}

/// `v` as the knots of a removal (absent or null: every removable knot, `Some(empty)`), each
/// `{direction, value, times?}`, 1 to [`MAX_KNOTS`] of them.
pub(crate) fn net_knots(v: Option<&Value>) -> Option<Vec<(KnotAlong, f64, u32)>> {
    let Some(v) = v.filter(|v| !v.is_null()) else { return Some(Vec::new()) };
    let a = v.as_array().filter(|a| !a.is_empty() && a.len() <= MAX_KNOTS)?;
    a.iter()
        .map(|k| {
            let o = k.as_object().filter(|o| o.keys().all(|key| ["direction", "value", "times"].contains(&key.as_str())))?;
            Some((knot_along(o.get("direction"))?, knot_value(o.get("value"))?, knot_times(o.get("times"))?))
        })
        .collect()
}

/// The face of a knot edit, as the contract reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct KnotFace(pub RebuildFace);

impl<'de> Deserialize<'de> for KnotFace {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        rebuild_face(&v).map(KnotFace).ok_or_else(|| D::Error::custom(whole(FACE)))
    }
}

impl JsonSchema for KnotFace {
    fn schema_name() -> Cow<'static, str> {
        "KnotFace".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<super::types::Point3>();
        json_schema!({
            "description": "The face: a point on it, or {\"name\": face name} (model.faces).",
            "oneOf": [
                point,
                {"type": "object", "properties": {"name": {"type": "string", "minLength": 1, "maxLength": MAX_NAME}}, "required": ["name"], "additionalProperties": false}
            ]
        })
    }
}

fn times<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    let v = Value::deserialize(d)?;
    knot_times(Some(&v)).map(Some).ok_or_else(|| D::Error::custom(whole(TIMES)))
}

fn times_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["integer", "null"], "minimum": 1, "maximum": MAX_TIMES, "default": 1})
}

fn value<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let v = Value::deserialize(d)?;
    knot_value(Some(&v)).ok_or_else(|| D::Error::custom(whole(VALUE)))
}

/// Insert a knot into one B-spline face's net: the same surface on more control points, its
/// edges held. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct InsertKnotParams {
    /// The body the face is on; else the body the pick finds.
    #[serde(default, deserialize_with = "body")]
    #[schemars(schema_with = "body_schema")]
    pub body: Option<String>,
    pub face: KnotFace,
    /// The knot vector: `u` or `v`.
    pub direction: KnotAlong,
    /// The knot's value on the face's own parameters (model.control_net's `knots`), strictly
    /// inside them.
    #[serde(deserialize_with = "value")]
    pub value: f64,
    /// How many times (default 1); with the knot's multiplicity at most the degree that way.
    #[serde(default, deserialize_with = "times")]
    #[schemars(schema_with = "times_schema")]
    pub times: Option<u32>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// One knot to remove.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct KnotToRemove {
    pub direction: KnotAlong,
    #[serde(deserialize_with = "value")]
    pub value: f64,
    #[serde(default, deserialize_with = "times")]
    #[schemars(schema_with = "times_schema")]
    pub times: Option<u32>,
}

/// Remove knots from one B-spline face's net within a tolerance: every knot the kernel removes
/// within it (inspect.control_net_check's removable_knots; none leaves the body as it is, with a
/// warning) or the knots named, refused unless the kernel certifies the face within the tolerance.
/// One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RemoveKnotsParams {
    #[serde(default, deserialize_with = "body")]
    #[schemars(schema_with = "body_schema")]
    pub body: Option<String>,
    pub face: KnotFace,
    /// The knots to remove; absent: every knot removable within the tolerance.
    #[serde(default)]
    #[schemars(length(min = 1, max = 64))]
    pub knots: Option<Vec<KnotToRemove>>,
    /// How far the face may move at any point: a length, a bare number in the design's unit,
    /// greater than 0 and at most 100 mm.
    pub tolerance: LengthExpr,
    #[serde(default, deserialize_with = "continuity")]
    #[schemars(schema_with = "continuity_schema")]
    pub continuity: Option<RebuildContinuity>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Convert faces of one body to their exact NURBS forms (`surface.convert_to_nurbs`): a plane,
/// cylinder, cone, sphere or torus face put on the B-spline surface it is, its edges and names
/// kept: on the net a freeform surface.edit_face moves where the face can be all of that net, else
/// trimmed on its box (`trimmed` in the reply says which). One undo step.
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
    /// Always true: the surface is the face's own, written as a B-spline, not a fit of it, so no
    /// point of the face moved.
    pub exact: bool,
    /// Whether the face is trimmed on its surface now: a flat face on the rectangle around it (a
    /// hole, five edges, two edges that run on smoothly at a corner), a round one that is part of
    /// its surface. The net edits refuse a trimmed face, and so
    /// does a `surface.edit_face` of it later in the timeline; null where its net is too large to
    /// read.
    pub trimmed: Option<bool>,
    /// The degree along u and v of the surface it is on now; null where its net is too large to
    /// read.
    pub degree: Option<Uv<usize>>,
    /// The spans along u and v of that surface (the knot intervals of non-zero length); null
    /// where its net is too large to read.
    pub spans: Option<Uv<usize>>,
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

// ---- Surface from Net (`surface.from_net`) ---------------------------------------------------

/// The most control points a given net has in all: the most `model.control_net` reads back.
pub const MAX_NET_POINTS: usize = crate::kernel::nets::MAX_NET_POINTS;

/// The most control points a given net has along u or v.
pub const MAX_NET_LINE_POINTS: usize = crate::kernel::nets::MAX_NET_LINE_POINTS;

/// The most knots a given knot vector has: the most points along a direction plus the highest
/// degree plus one.
const MAX_NET_KNOTS: usize = MAX_NET_LINE_POINTS + MAX_DEGREE as usize + 1;

pub(crate) const NET: &str = "`net` must be a control net: {control_points: [[[x,y,z], …], …], degree: {u, v}, knots?: {u: […], v: […]}, \
     distinct_knots?: {u: [{value, multiplicity}], v: […]}, weights?: [[w, …], …], frame?: world | component}, as model.control_net prints it";

/// The fields of `model.control_net`'s reply that describe the face a net came from: a net given
/// back reads them and leaves them (`trimmed` and `same_sense` add a warning).
const DESCRIBING: &[&str] = &["version", "body", "face", "face_name", "clamped", "periodic", "domain", "ties", "editable", "param_warnings"];

/// Why a given net is refused before the kernel sees it: a stable code and a sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetProblem {
    pub code: &'static str,
    pub why: String,
}

impl NetProblem {
    fn new(code: &'static str, why: impl Into<String>) -> Self {
        NetProblem { code, why: why.into() }
    }
}

impl std::fmt::Display for NetProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "`net`: {} ({})", self.why, self.code)
    }
}

/// A net as `surface.from_net` takes it, read and cross-checked: nothing in it is computed.
#[derive(Clone, Debug, PartialEq)]
pub struct GivenNet {
    pub degree: Uv<u32>,
    /// The full knot vectors along u and v (from `knots`, or `distinct_knots` written out); `None`:
    /// clamped uniform.
    pub knots: Option<[Vec<f64>; 2]>,
    /// `control_points[i][j]`: u index `i`, v index `j`, in mm.
    pub control_points: Vec<Vec<[f64; 3]>>,
    pub weights: Option<Vec<Vec<f64>>>,
    pub frame: super::control_net::NetFrame,
    /// What the reply's description of its face says to tell the user (a trimmed face, a face
    /// that faced the other way).
    pub warnings: Vec<String>,
}

/// `v` as a grid of rows, each row's entries read by `entry`: at most [`MAX_NET_POINTS`] entries
/// in all and [`MAX_NET_LINE_POINTS`] along either way, counted before any is read.
fn grid<T>(v: &Value, what: &str, code: &'static str, entry: impl Fn(&Value) -> Option<T>) -> Result<Vec<Vec<T>>, NetProblem> {
    let rows = v.as_array().ok_or_else(|| NetProblem::new("ragged", format!("`{what}` must be a list of rows")))?;
    let mut total = 0usize;
    for r in rows {
        let n = r.as_array().ok_or_else(|| NetProblem::new("ragged", format!("each row of `{what}` must be a list")))?.len();
        total = total.saturating_add(n);
        if n > MAX_NET_LINE_POINTS {
            return Err(NetProblem::new("too_many_points", format!("a row of `{what}` has {n} entries, more than {MAX_NET_LINE_POINTS}")));
        }
    }
    if rows.len() > MAX_NET_LINE_POINTS || total > MAX_NET_POINTS {
        return Err(NetProblem::new(
            "too_many_points",
            format!("`{what}` has {} rows and {total} entries, at most {MAX_NET_LINE_POINTS} rows and {MAX_NET_POINTS} in all", rows.len()),
        ));
    }
    let mut out = Vec::with_capacity(rows.len());
    for (i, r) in rows.iter().enumerate() {
        let r = r.as_array().map(Vec::as_slice).unwrap_or_default();
        let mut row = Vec::with_capacity(r.len());
        for (j, e) in r.iter().enumerate() {
            row.push(entry(e).ok_or_else(|| {
                NetProblem::new(code, format!("`{what}[{i}][{j}]` must be {}", if code == "point" { "[x, y, z], three numbers" } else { "a number" }))
            })?);
        }
        out.push(row);
    }
    Ok(out)
}

/// `v` as a list of at most [`MAX_NET_KNOTS`] numbers.
fn knot_list(v: Option<&Value>, what: &str) -> Result<Vec<f64>, NetProblem> {
    let a = v.and_then(Value::as_array).ok_or_else(|| NetProblem::new("knots", format!("`{what}` must be a list of numbers")))?;
    if a.len() > MAX_NET_KNOTS {
        return Err(NetProblem::new("knot_count", format!("`{what}` has {} knots, more than {MAX_NET_KNOTS}", a.len())));
    }
    a.iter().map(Value::as_f64).collect::<Option<Vec<f64>>>().ok_or_else(|| NetProblem::new("knots", format!("`{what}` must be a list of numbers")))
}

/// `v` (`{u: [{value, multiplicity}], v: …}`) written out as full knot vectors, at most
/// [`MAX_NET_KNOTS`] knots each.
fn distinct(v: &Value) -> Result<[Vec<f64>; 2], NetProblem> {
    let o = v
        .as_object()
        .filter(|o| o.len() == 2)
        .ok_or_else(|| NetProblem::new("knots", "`distinct_knots` must be {u: [{value, multiplicity}, …], v: […]}"))?;
    let one = |k: &str| -> Result<Vec<f64>, NetProblem> {
        let bad = || NetProblem::new("knots", format!("`distinct_knots.{k}` must be a list of {{value, multiplicity}}"));
        let list = o.get(k).and_then(Value::as_array).ok_or_else(bad)?;
        let mut out = Vec::new();
        for e in list {
            let e = e.as_object().filter(|e| e.len() == 2).ok_or_else(bad)?;
            let value = e.get("value").and_then(Value::as_f64).ok_or_else(bad)?;
            let m = e.get("multiplicity").and_then(Value::as_u64).and_then(|m| usize::try_from(m).ok()).filter(|m| *m >= 1).ok_or_else(bad)?;
            if out.len().saturating_add(m) > MAX_NET_KNOTS {
                return Err(NetProblem::new("knot_count", format!("`distinct_knots.{k}` writes out to more than {MAX_NET_KNOTS} knots")));
            }
            out.extend(std::iter::repeat_n(value, m));
        }
        Ok(out)
    };
    Ok([one("u")?, one("v")?])
}

/// `v` as a net `surface.from_net` takes: `model.control_net`'s reply as it is printed, or any
/// part of it that holds `control_points` and `degree`. Every field is read and cross-checked
/// here, before any is used: `knots` and `distinct_knots` must be the same vectors, `count` the
/// grid's, `surface` must agree with `weights` (`knots_disagree` otherwise); the fields that
/// describe the face it came from are read and left, `trimmed: true` and `same_sense: false`
/// each with a warning; any other field is refused.
pub(crate) fn given_net(v: Option<&Value>) -> Result<GivenNet, NetProblem> {
    let o = v.and_then(Value::as_object).ok_or_else(|| NetProblem::new("net", NET))?;
    const OWN: &[&str] = &["control_points", "degree", "knots", "distinct_knots", "weights", "frame", "count", "surface", "trimmed", "same_sense"];
    if let Some(k) = o.keys().find(|k| !OWN.contains(&k.as_str()) && !DESCRIBING.contains(&k.as_str())) {
        return Err(NetProblem::new("net", format!("`{k}` is not a field of a control net")));
    }
    let degree =
        net_counts(o.get("degree"), 1..=MAX_DEGREE).ok_or_else(|| NetProblem::new("degree", "`degree` must be {\"u\": 1 to 16, \"v\": 1 to 16}"))?;
    let control_points = grid(o.get("control_points").unwrap_or(&Value::Null), "control_points", "point", |e| {
        let a = e.as_array().filter(|a| a.len() == 3)?;
        Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?])
    })?;
    let weights = match o.get("weights") {
        None | Some(Value::Null) => None,
        Some(w) => Some(grid(w, "weights", "weight", Value::as_f64)?),
    };
    let written = match o.get("knots") {
        None | Some(Value::Null) => None,
        Some(k) => {
            let k = k.as_object().filter(|k| k.len() == 2).ok_or_else(|| NetProblem::new("knots", "`knots` must be {u: […], v: […]}"))?;
            Some([knot_list(k.get("u"), "knots.u")?, knot_list(k.get("v"), "knots.v")?])
        }
    };
    let listed = match o.get("distinct_knots") {
        None | Some(Value::Null) => None,
        Some(d) => Some(distinct(d)?),
    };
    let bits = |k: &[f64]| k.iter().map(|x| x.to_bits()).collect::<Vec<u64>>();
    let knots = match (written, listed) {
        (Some(w), Some(l)) => {
            if w.iter().zip(&l).any(|(a, b)| bits(a) != bits(b)) {
                return Err(NetProblem::new("knots_disagree", "`knots` and `distinct_knots` are not the same knot vectors"));
            }
            Some(w)
        }
        (w, l) => w.or(l),
    };
    let rows = control_points.len();
    let cols = control_points.first().map_or(0, Vec::len);
    if let Some(c) = o.get("count").filter(|c| !c.is_null()) {
        let n = |c: &serde_json::Map<String, Value>, k: &str| c.get(k).and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok());
        let counted = c.as_object().filter(|c| c.len() == 2).and_then(|c| Some((n(c, "u")?, n(c, "v")?)));
        if counted != Some((rows, cols)) {
            return Err(NetProblem::new("knots_disagree", format!("`count` is not the grid of `control_points`, {rows} × {cols}")));
        }
    }
    match o.get("surface") {
        None | Some(Value::Null) => {}
        Some(Value::String(s)) if s == "spline" && weights.is_none() => {}
        Some(Value::String(s)) if s == "rational_spline" && weights.is_some() => {}
        Some(Value::String(s)) if s == "spline" || s == "rational_spline" => {
            return Err(NetProblem::new("knots_disagree", format!("`surface` {s:?} does not agree with `weights`")));
        }
        Some(_) => return Err(NetProblem::new("net", "`surface` must be \"spline\" or \"rational_spline\"")),
    }
    let flag = |k: &str| match o.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(NetProblem::new("net", format!("`{k}` must be true or false"))),
    };
    let (trimmed, same_sense) = (flag("trimmed")?, flag("same_sense")?);
    let frame = super::control_net::net_frame(o.get("frame")).ok_or_else(|| NetProblem::new("net", "`frame` must be \"world\" or \"component\""))?;
    let mut warnings = Vec::new();
    if trimmed == Some(true) {
        warnings.push("the net came from a trimmed face: the sheet is its surface's whole box, not the face".to_owned());
    }
    if same_sense == Some(false) {
        warnings.push("the face the net came from faced the other way: run surface.reverse_normal on the new sheet to face it the same".to_owned());
    }
    Ok(GivenNet { degree, knots, control_points, weights, frame, warnings })
}

/// The net of a Surface from Net, as the contract reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct GivenNetParam(pub GivenNet);

impl<'de> Deserialize<'de> for GivenNetParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        given_net(Some(&v)).map(GivenNetParam).map_err(|p| D::Error::custom(whole(p)))
    }
}

impl JsonSchema for GivenNetParam {
    fn schema_name() -> Cow<'static, str> {
        "GivenNet".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let knots = json!({"type": "array", "items": {"type": "number"}, "maxItems": MAX_NET_KNOTS});
        let distinct = json!({"type": "array", "items": {"type": "object", "properties": {"value": {"type": "number"}, "multiplicity": {"type": "integer", "minimum": 1}}, "required": ["value", "multiplicity"], "additionalProperties": false}});
        json_schema!({
            "description": "A B-spline surface as data: model.control_net's reply as it prints, or its control_points and degree with any of knots, distinct_knots, weights and frame. Fields that describe the face it came from (version, body, face, face_name, clamped, periodic, domain, ties, editable, trimmed, same_sense) are read and left.",
            "type": "object",
            "properties": {
                "control_points": {"type": "array", "maxItems": MAX_NET_LINE_POINTS, "items": {"type": "array", "maxItems": MAX_NET_LINE_POINTS, "items": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3}}, "description": "control_points[i][j]: the point of u index i and v index j, in mm; at most 65536 in all."},
                "degree": {"type": "object", "properties": {"u": {"type": "integer", "minimum": 1, "maximum": MAX_DEGREE}, "v": {"type": "integer", "minimum": 1, "maximum": MAX_DEGREE}}, "required": ["u", "v"], "additionalProperties": false},
                "knots": {"type": ["object", "null"], "properties": {"u": knots.clone(), "v": knots}, "required": ["u", "v"], "additionalProperties": false, "description": "Full knot vectors, count + degree + 1 each; left out: clamped uniform."},
                "distinct_knots": {"type": ["object", "null"], "properties": {"u": distinct.clone(), "v": distinct}, "required": ["u", "v"], "additionalProperties": false},
                "weights": {"type": ["array", "null"], "items": {"type": "array", "items": {"type": "number"}}, "description": "Each point's weight, laid out as control_points, for a rational surface."},
                "frame": {"enum": ["world", "component", null], "default": "world"},
                "count": {"type": ["object", "null"]},
                "surface": {"enum": ["spline", "rational_spline", null]},
                "trimmed": {"type": ["boolean", "null"]},
                "same_sense": {"type": ["boolean", "null"]},
                "version": {}, "body": {}, "face": {}, "face_name": {}, "clamped": {}, "periodic": {}, "domain": {}, "ties": {}, "editable": {}, "param_warnings": {}
            },
            "required": ["control_points", "degree"],
            "additionalProperties": false
        })
    }
}

/// Make a sheet of one face on a B-spline surface given as data: its control points, degrees,
/// knots and weights. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct FromNetParams {
    pub net: GivenNetParam,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// An interior knot repeated `degree` times or more: the surface may be only
/// position-continuous across it (a crease).
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct NetCreaseReply {
    /// `u` or `v`.
    pub direction: String,
    pub value: f64,
    pub multiplicity: usize,
}

/// What `surface.from_net` returns: [`FeatureResult`]'s fields, plus what the sheet is, read back
/// from what was built.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FromNetResult {
    #[serde(flatten)]
    pub feature: FeatureResult,
    /// The new sheet body.
    pub body: String,
    /// Its face's persistent name (`model.faces`), when it has one.
    pub face_name: Option<String>,
    pub surface: super::control_net::NetSurface,
    /// The face's degrees, control-point counts and knots (after clamping).
    pub degree: Uv<usize>,
    pub count: Uv<usize>,
    pub knots: Uv<Vec<f64>>,
    /// Whether the knots given were not clamped at the domain's ends and were clamped by knot
    /// insertion (no refit): the face's net is then the clamped net of the same surface, up to
    /// the insertion's rounding.
    pub clamped_input: Uv<bool>,
    /// Whether the face closes on itself along u and along v (a seam edge used twice).
    pub closed: Uv<bool>,
    /// The sides of the face's box collapsed to a point (`u_min`, `u_max`, `v_min`, `v_max`).
    pub poles: Vec<String>,
    /// The face's creases.
    pub creases: Vec<NetCreaseReply>,
    /// How many of the body check's findings are kinks (allowed).
    pub kink_findings: usize,
    pub faces: usize,
    pub edges: usize,
    pub vertices: usize,
    /// The face's exact area, in mm²; null where the kernel gives none.
    pub area_mm2: Option<f64>,
    /// The frame the net was given in.
    pub frame: super::control_net::NetFrame,
}
