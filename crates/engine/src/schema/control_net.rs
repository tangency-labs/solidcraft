//! Contracts and result types for the commands in `cmd/control_net.rs`: a face's control net,
//! read (`model.control_net`) and shown over the model (`inspect.control_net`).
//!
//! A net is `count.u` control points along u by `count.v` along v. `control_points[i][j]` is the
//! point of u index `i` and v index `j`: row `i` holds the points of u index `i`. A finding keyed
//! `u` (`knots.u`, `clamped.u`, ...) is about the u knot vector.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use solidcraft_kernel::api::record::Vec3;

use super::check::whole;
use super::sketch_inspect::IsoFaces;
use crate::params;

/// The version of `model.control_net`'s reply.
pub const NET_VERSION: u32 = 1;

/// The longest face name `face: {"name": ...}` takes.
const MAX_NAME: usize = 512;

pub(crate) const FACE: &str = "`face` must be a point [x,y,z] on the face, {\"name\": its name} or {\"index\": its index in the body}";
pub(crate) const BODY: &str = "`body` must be a body's name";
pub(crate) const FRAME: &str = "`frame` must be \"world\" or \"component\"";
pub(crate) const SHOW: &str = "`show` must be {\"points\": true or false, \"polygon\": true or false}";

/// A face: a point on it, its name (`model.faces`) or its index in the body's faces.
#[derive(Clone, Debug, PartialEq)]
pub enum NetFace {
    Point(Vec3),
    Name(String),
    Index(usize),
}

/// `v` as a face, as both the contract and the handler read it; `None` for anything else.
pub(crate) fn net_face(v: &Value) -> Option<NetFace> {
    if let Some(p) = params::vec3(v) {
        return Some(NetFace::Point(p));
    }
    let o = v.as_object().filter(|o| o.len() == 1)?;
    if let Some(name) = o.get("name") {
        return name.as_str().filter(|n| !n.trim().is_empty() && n.len() <= MAX_NAME).map(|n| NetFace::Name(n.to_owned()));
    }
    o.get("index").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok()).map(NetFace::Index)
}

impl<'de> Deserialize<'de> for NetFace {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        net_face(&Value::deserialize(d)?).ok_or_else(|| D::Error::custom(whole(FACE)))
    }
}

impl JsonSchema for NetFace {
    fn schema_name() -> Cow<'static, str> {
        "NetFace".into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<super::types::Point3>();
        json_schema!({
            "oneOf": [
                point,
                {"type": "object", "properties": {"name": {"type": "string", "minLength": 1, "maxLength": MAX_NAME}}, "required": ["name"], "additionalProperties": false},
                {"type": "object", "properties": {"index": {"type": "integer", "minimum": 0}}, "required": ["index"], "additionalProperties": false}
            ]
        })
    }
}

/// Which frame the control points are given in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum NetFrame {
    /// Where the body is placed in the assembly.
    #[default]
    World,
    /// The body's own component's frame, as it is modelled.
    Component,
}

/// `v` as a frame (null: the world), as both the contract and the handler read it.
pub(crate) fn net_frame(v: Option<&Value>) -> Option<NetFrame> {
    match v {
        None | Some(Value::Null) => Some(NetFrame::World),
        Some(v) => match v.as_str()? {
            "world" => Some(NetFrame::World),
            "component" => Some(NetFrame::Component),
            _ => None,
        },
    }
}

fn frame<'de, D: Deserializer<'de>>(d: D) -> Result<Option<NetFrame>, D::Error> {
    let v = Value::deserialize(d)?;
    net_frame(Some(&v)).map(Some).ok_or_else(|| D::Error::custom(whole(FRAME)))
}

fn frame_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"enum": ["world", "component", null], "default": "world"})
}

/// `v` as a body's name (null: none), as both the contract and the handler read it.
pub(crate) fn body_name(v: Option<&Value>) -> Option<Option<&str>> {
    match v {
        None | Some(Value::Null) => Some(None),
        Some(v) => v.as_str().filter(|n| !n.is_empty()).map(Some),
    }
}

fn body<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let v = Value::deserialize(d)?;
    body_name(Some(&v)).map(|n| n.map(str::to_owned)).ok_or_else(|| D::Error::custom(whole(BODY)))
}

fn body_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["string", "null"], "minLength": 1})
}

/// The control net of the B-spline surface a face lies on: its control points, weights, knots
/// and degrees, which points are one point, and whether an edit of the net would take the face.
/// Read-only.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ControlNetParams {
    /// The body (needed with `{"index": k}`; else it narrows a point or a name to its faces).
    #[serde(default, deserialize_with = "body")]
    #[schemars(schema_with = "body_schema")]
    pub body: Option<String>,
    /// The face: a point [x,y,z] on it, `{"name": face name}` (`model.faces`) or
    /// `{"index": k}`, its index in the body's faces.
    pub face: NetFace,
    /// The frame the control points are in: `world` (default; where the body is placed) or
    /// `component` (the body's own component's frame).
    #[serde(default, deserialize_with = "frame")]
    #[schemars(schema_with = "frame_schema")]
    pub frame: Option<NetFrame>,
}

/// What of a net is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetShow {
    /// A marker at each control point (one for points that are one point).
    pub points: bool,
    /// The control polygon: the lines joining neighbouring points along u and along v.
    pub polygon: bool,
}

impl Default for NetShow {
    fn default() -> Self {
        NetShow { points: true, polygon: true }
    }
}

/// `v` as what to draw (null: both), as both the contract and the handler read it.
pub(crate) fn net_show(v: Option<&Value>) -> Option<NetShow> {
    let mut show = NetShow::default();
    let Some(v) = v.filter(|v| !v.is_null()) else { return Some(show) };
    for (key, value) in v.as_object()? {
        let on = match value {
            Value::Null => continue,
            v => v.as_bool()?,
        };
        match key.as_str() {
            "points" => show.points = on,
            "polygon" => show.polygon = on,
            _ => return None,
        }
    }
    Some(show)
}

impl<'de> Deserialize<'de> for NetShow {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        net_show(Some(&Value::deserialize(d)?)).ok_or_else(|| D::Error::custom(whole(SHOW)))
    }
}

impl JsonSchema for NetShow {
    fn schema_name() -> Cow<'static, str> {
        "NetShow".into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": ["object", "null"],
            "properties": {
                "points": {"type": ["boolean", "null"], "default": true, "description": "A marker at each control point."},
                "polygon": {"type": ["boolean", "null"], "default": true, "description": "The lines joining neighbouring control points."}
            },
            "additionalProperties": false
        })
    }
}

/// `true`, `false` or null, with the handler's message for anything else.
fn flag<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(b)),
        _ => Err(D::Error::custom("must be true or false")),
    }
}

/// The control nets of faces, drawn over the model; `faces` unless `clear`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct InspectNetParams {
    /// Points on faces, each picking the nearest face of a visible body (1 to 100).
    #[serde(default)]
    pub faces: Option<IsoFaces>,
    /// What is drawn: `points` (a marker at each control point) and `polygon` (the lines
    /// joining them), each true unless false.
    #[serde(default)]
    pub show: Option<NetShow>,
    /// Keep the nets already shown.
    #[serde(default, deserialize_with = "flag")]
    pub add: Option<bool>,
    /// Turn the analysis off.
    #[serde(default, deserialize_with = "flag")]
    pub clear: Option<bool>,
}

/// One value for u and one for v.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct Uv<T> {
    pub u: T,
    pub v: T,
}

impl<T> From<[T; 2]> for Uv<T> {
    fn from([u, v]: [T; 2]) -> Self {
        Uv { u, v }
    }
}

/// A knot value and how many times it is repeated.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct DistinctKnot {
    pub value: f64,
    pub multiplicity: usize,
}

/// The kind of B-spline surface a net places.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NetSurface {
    /// Every weight 1.
    Spline,
    /// Weighted points (`weights`).
    RationalSpline,
}

/// Whether an edit of the control net would take the face as it is.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct NetEditable {
    pub ok: bool,
    /// Why not, when not: `trimmed` (the face is less than its whole surface), `periodic` or
    /// `unclamped` (the knots are not clamped at both ends).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// What `model.control_net` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ControlNet {
    /// The reply's version ([`NET_VERSION`]).
    pub version: u32,
    /// The body, by name.
    pub body: String,
    /// The face's index in the body.
    pub face: usize,
    /// The face's name (`model.faces`), when it has one.
    pub face_name: Option<String>,
    /// The frame `control_points` are in.
    pub frame: NetFrame,
    pub surface: NetSurface,
    /// Whether the face is less than its surface's whole natural box (the net is the whole
    /// surface's all the same).
    pub trimmed: bool,
    /// Whether the face's outward normal is its surface's natural normal (∂S/∂u × ∂S/∂v); null
    /// for a face no shell uses.
    pub same_sense: Option<bool>,
    pub degree: Uv<usize>,
    /// Control points along u and along v.
    pub count: Uv<usize>,
    /// The knot vectors, each `count + degree + 1` long.
    pub knots: Uv<Vec<f64>>,
    /// The knot values each knot vector holds, ascending, with their multiplicities.
    pub distinct_knots: Uv<Vec<DistinctKnot>>,
    /// Whether each knot vector's first and last `degree + 1` knots are each one value.
    pub clamped: Uv<bool>,
    /// Whether each knot vector is periodic (unclamped, its knots one period apart at both ends).
    pub periodic: Uv<bool>,
    /// The surface's natural parameter range along u and along v.
    pub domain: Uv<[f64; 2]>,
    /// `control_points[i][j]`: the point of u index `i` and v index `j`, in mm.
    pub control_points: Vec<Vec<[f64; 3]>>,
    /// Each point's weight, laid out as `control_points`, for a rational surface; else null.
    pub weights: Option<Vec<Vec<f64>>>,
    /// Groups of points that are one point (a closed surface's seam, a collapsed edge), each
    /// as [i, j] indices.
    pub ties: Vec<Vec<[usize; 2]>>,
    pub editable: NetEditable,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One face whose control net is shown.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ShownNet {
    /// The body, by name.
    pub body: String,
    /// The face's index in the body.
    pub face: usize,
    /// The face's name, when it has one.
    pub face_name: Option<String>,
    pub count: Uv<usize>,
    pub degree: Uv<usize>,
    /// Markers drawn: one per control point, points that are one point drawn once; 0 without
    /// `show.points`.
    pub drawn_points: usize,
    /// Polygon lines drawn: `count.u × (count.v − 1) + count.v × (count.u − 1)`; 0 without
    /// `show.polygon`.
    pub drawn_segments: usize,
}

/// The control nets shown after an `inspect.control_net` call.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ShownNets {
    /// Every net shown now (with `add`, those shown before too).
    pub nets: Vec<ShownNet>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `inspect.control_net` returns: the nets shown, or the analysis turned off.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum InspectNetReply {
    Nets(ShownNets),
    Cleared(super::sketch_inspect::AnalysisCleared),
}

#[cfg(test)]
#[path = "control_net_tests.rs"]
mod tests;
