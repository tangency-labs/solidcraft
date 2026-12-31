//! Contracts and result types for the commands in `cmd/drawing_dimension.rs` (#4896, W19d).
//!
//! What a dimension measures is given as a command picks it (a point, or an edge's index) and
//! saved by name ([`solidcraft_doc::Document::edge_reference`]); its kind, direction, reading and
//! text place are read by the saved record's own types, so the command and a file read the same
//! words.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use solidcraft_doc::MAX_PLACEMENT_DEPTH;
use solidcraft_doc::drawing::dimension::{CornerPick, EdgePick, Extreme, LinePick, MAX_CHAIN_POINTS, MAX_SET_TARGETS, TextDirection, TextPlace};
use solidcraft_doc::drawing::measure::{LinearDirection, Reading, SilhouetteSide};
use solidcraft_geom::paper::annotate::EndStyle;

use super::Point2;
use super::drawing::SecondUnitChoice;
use super::drawing_view::{EndStyleParam, ViewIdParam};
use super::sketch_dimension::RoleParam;
use crate::drawing_dimension_paper::LineEnd;
use crate::params;

/// The most edges a corner given by its edges may list before it is refused unread.
const MAX_LISTED_EDGES: usize = 64;

const EDGE: &str = "an edge is a point on it [x, y, z], or {point} or {body, index}, with path?";
const FACE: &str = "a face is a point on it [x, y, z], or {point} or {body, index}, with path?";
const LINE: &str = "a line is {edge: an edge} or {axis: a cylinder or cone face}";
const INTERSECTION: &str = "an intersection is {a: line, b: line}, each line {edge} or {axis}";
const ARM: &str = "an angle's line is an edge (a point on it [x, y, z], or {point} or {body, index}, with path?; also as {edge: an edge}) or {axis: a cylinder or cone face}";
const CORNER: &str = "a corner is a point [x, y, z], or {point}, {edges: [edges]}, {centre: a circle or an arc}, {midpoint: a straight edge}, \
                      {slot_centre: a round end of a slot}, {extreme: a circle, an arc or another curved edge, side: low or high} or {intersection: {a, b}}, with path?";
const PICK: &str = "a pick is {edge: an edge}, {corner: a corner}, {face: a face} or {centre: a centre annotation}; a candidate of the slot's kind passes as it stands";
const CENTRE_PICK: &str =
    "a centre annotation is {mark}, {line_end: {line, end: a or b}}, {line}, {circle} or {radius: {circle, hole}}, each by its id";
const SET_POINT: &str = "a chain's point or a set's origin or target is a corner, or a centre annotation of the view: {mark}, {line_end: {line, end: a or b}} or {circle}, each by its id";
const ATTACH_PICK: &str = "a pick is {edge: an edge}, {corner: a corner} or {face: a face}, each as add takes it, path? included";
const SLOT: &str = "a slot is `a`, `b`, `edge`, `face`, `origin`, `circle`, or a chain's point or a set's target by its number from 0";
/// The most numbered slots a dimension has: a chain's points or a set's targets.
const NUMBERED_SLOTS: usize = if MAX_CHAIN_POINTS > MAX_SET_TARGETS { MAX_CHAIN_POINTS } else { MAX_SET_TARGETS };

/// An edge to measure: what picks it, and the occurrences its body is placed through.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeParam {
    pub pick: EdgePick,
    pub path: Vec<u64>,
}

/// A corner to measure, as [`EdgeParam`] an edge.
#[derive(Clone, Debug, PartialEq)]
pub struct CornerParam {
    pub pick: CornerPick,
    pub path: Vec<u64>,
}

/// A chain's point or a set's origin or target: a centre annotation by its id, read as a repair
/// names one ([`CentrePickParam`]; only a mark, a line's end or a pitch circle is a point), or a corner.
#[derive(Clone, Debug, PartialEq)]
pub enum SetPointParam {
    Centre(CentrePickParam),
    Corner(CornerParam),
}

/// One line of an angle (#33251): an edge, picked as [`EdgeParam`] picks one, or a line as an
/// intersection takes it, `{edge}` or `{axis: a cylinder or cone face}`.
#[derive(Clone, Debug, PartialEq)]
pub enum ArmParam {
    Edge(EdgeParam),
    Line(LinePick),
}

/// A face to measure, picked as [`EdgeParam`] picks an edge (its index among the body's faces).
#[derive(Clone, Debug, PartialEq)]
pub struct FaceParam {
    pub pick: EdgePick,
    pub path: Vec<u64>,
}

/// What a repair puts into a reference, by the reference's kind: as `drawing.dimension.add` picks
/// one, without a path (the reference keeps its own), so a candidate inspect lists is a pick as it
/// stands.
#[derive(Clone, Debug, PartialEq)]
pub enum PickParam {
    Edge(EdgePick),
    Corner(CornerPick),
    Face(EdgePick),
    Centre(CentrePickParam),
}

/// A centre annotation a repair names now, by its id, as `drawing.dimension.add` names one: a
/// centre mark, one of a centre line's ends or the line, a pitch circle, or a pitch circle's radius
/// through one of its holes (its number from 0). A note's leader names one the same way.
#[derive(Clone, Debug, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum CentrePickParam {
    Mark(super::drawing_centre_mark::MarkId),
    LineEnd { line: super::drawing_centre_line::LineId, end: String },
    Line(super::drawing_centre_line::LineId),
    Circle(super::drawing_centre_circle::CircleId),
    Radius { circle: super::drawing_centre_circle::CircleId, hole: usize },
}

/// What an attach puts into a reference, by the reference's kind: as `drawing.dimension.add` picks
/// one, path included, so an end can go onto another occurrence's part.
#[derive(Clone, Debug, PartialEq)]
pub enum AttachPickParam {
    Edge(EdgeParam),
    Corner(CornerParam),
    Face(FaceParam),
}

/// Which reference of a dimension a repair or an attach is for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SlotParam {
    A,
    B,
    Edge,
    Face,
    /// A set's origin.
    Origin,
    /// A chain's point or a set's target, from 0.
    Point(usize),
    /// A pitch circle's dimension's circle.
    Circle,
}

/// One of a cylinder's silhouettes to measure from: a face on the cylinder, and which silhouette.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct SilhouetteParam {
    pub face: FaceParam,
    /// `near` (the one nearer the other cylinder on the view) or `far`.
    #[schemars(with = "String")]
    pub side: SilhouetteSide,
}

/// An object's keys, each one of `allowed`.
fn keys<'a>(v: &'a Value, allowed: &[&str], shape: &str) -> Result<&'a Map<String, Value>, String> {
    v.as_object().filter(|o| o.keys().all(|k| allowed.contains(&k.as_str()))).ok_or_else(|| shape.to_string())
}

/// The occurrences a body is placed through, from the top: none when not given.
fn path(v: Option<&Value>) -> Result<Vec<u64>, String> {
    let shape = || format!("`path` is the ids of at most {MAX_PLACEMENT_DEPTH} occurrences, from the top");
    let Some(v) = v else { return Ok(Vec::new()) };
    let list = v.as_array().filter(|l| l.len() <= MAX_PLACEMENT_DEPTH).ok_or_else(shape)?;
    list.iter().map(|id| id.as_u64().filter(|id| *id != 0)).collect::<Option<_>>().ok_or_else(shape)
}

/// An edge or a face (`what`) as a pick, without its path; `shape` says how one is given.
fn pick(v: &Value, what: &str, shape: &str) -> Result<EdgePick, String> {
    if let Some(p) = params::vec3(v) {
        return Ok(EdgePick::Point(p));
    }
    let o = keys(v, &["point", "body", "index", "path"], shape)?;
    match (o.get("point"), o.get("body"), o.get("index")) {
        (Some(p), None, None) => params::vec3(p).map(EdgePick::Point).ok_or_else(|| shape.to_string()),
        (None, Some(body), Some(index)) => {
            let body = body.as_str().ok_or_else(|| format!("{what}'s `body` is its name"))?.to_string();
            let index = index.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or_else(|| format!("{what}'s `index` is a whole number"))?;
            Ok(EdgePick::Index { body, index })
        }
        _ => Err(shape.to_string()),
    }
}

/// An edge as a pick, without its path.
fn edge_pick(v: &Value) -> Result<EdgePick, String> {
    pick(v, "an edge", EDGE)
}

fn edge_param(v: &Value) -> Result<EdgeParam, String> {
    let path = path(v.get("path"))?;
    Ok(EdgeParam { pick: edge_pick(v)?, path })
}

fn face_param(v: &Value) -> Result<FaceParam, String> {
    let path = path(v.get("path"))?;
    Ok(FaceParam { pick: pick(v, "a face", FACE)?, path })
}

fn line_pick(v: &Value, default_path: &[u64], has_outer_path: bool, for_repair: bool) -> Result<LinePick, String> {
    let o = keys(v, &["edge", "axis"], LINE)?;
    match (o.get("edge"), o.get("axis")) {
        (Some(inner), None) => {
            let own = inner.get("path").is_some();
            if for_repair && own {
                return Err("a repair's pick has no `path`: it keeps the reference's own (for another part, add a new one)".into());
            }
            if has_outer_path && own {
                return Err("give `path` either on the intersection or on each line, not both".into());
            }
            let line_path = if own { path(inner.get("path"))? } else { default_path.to_vec() };
            Ok(LinePick::Edge { pick: edge_pick(inner)?, path: line_path })
        }
        (None, Some(inner)) => {
            let own = inner.get("path").is_some();
            if for_repair && own {
                return Err("a repair's pick has no `path`: it keeps the reference's own (for another part, add a new one)".into());
            }
            if has_outer_path && own {
                return Err("give `path` either on the intersection or on each line, not both".into());
            }
            let line_path = if own { path(inner.get("path"))? } else { default_path.to_vec() };
            Ok(LinePick::Axis { pick: pick(inner, "a face", FACE)?, path: line_path })
        }
        _ => Err(LINE.to_string()),
    }
}

/// An angle's line: `{edge}` or `{axis}`, each with its own path?, or else an edge as it stands.
/// A shape that is no edge at all is answered with the shapes a line takes; an edge's own error
/// (its index, its path) as an edge's.
fn arm_param(v: &Value) -> Result<ArmParam, String> {
    if v.get("edge").is_some() || v.get("axis").is_some() {
        return line_pick(v, &[], false, false).map(ArmParam::Line);
    }
    edge_param(v).map(ArmParam::Edge).map_err(|why| if why == EDGE { ARM.to_string() } else { why })
}

fn corner_param_inner(v: &Value, for_repair: bool) -> Result<CornerParam, String> {
    if let Some(p) = params::vec3(v) {
        return Ok(CornerParam { pick: CornerPick::Point(p), path: Vec::new() });
    }
    let o = keys(v, &["point", "edges", "centre", "intersection", "midpoint", "extreme", "side", "slot_centre", "path"], CORNER)?;
    // A slot's centre (#38838) is given by either of its round ends, on the point's body too.
    if let Some(edge) = o.get("slot_centre") {
        if o.keys().any(|k| k != "slot_centre" && k != "path") || edge.get("path").is_some() {
            return Err(CORNER.to_string());
        }
        return Ok(CornerParam { pick: CornerPick::SlotCentre(edge_pick(edge)?), path: path(o.get("path"))? });
    }
    let has_outer_path = o.get("path").is_some();
    let path = path(o.get("path"))?;
    if o.contains_key("extreme") || o.contains_key("side") {
        let alone = o.keys().all(|k| matches!(k.as_str(), "extreme" | "side" | "path"));
        // As a centre's, the edge is on the point's body, with no path of its own.
        let (Some(edge), Some(side)) = (o.get("extreme").filter(|e| alone && e.get("path").is_none()), o.get("side")) else {
            return Err(CORNER.to_string());
        };
        let side = serde_json::from_value::<Extreme>(side.clone()).map_err(|_| CORNER.to_string())?;
        return Ok(CornerParam { pick: CornerPick::Extreme { edge: edge_pick(edge)?, side }, path });
    }
    let pick = match (o.get("point"), o.get("edges"), o.get("centre"), o.get("intersection"), o.get("midpoint")) {
        (Some(p), None, None, None, None) => CornerPick::Point(params::vec3(p).ok_or(CORNER)?),
        // The centre's edge is on the point's body, so it has no path of its own.
        (None, None, Some(edge), None, None) if edge.get("path").is_none() => CornerPick::Centre(edge_pick(edge)?),
        // So is a midpoint's edge (#32542).
        (None, None, None, None, Some(edge)) if edge.get("path").is_none() => CornerPick::Midpoint(edge_pick(edge)?),
        (None, Some(edges), None, None, None) => {
            let listed = || format!("a corner's `edges` lists 1 to {MAX_LISTED_EDGES} edges, each without a path of its own");
            let edges = edges.as_array().filter(|l| l.len() <= MAX_LISTED_EDGES).ok_or_else(listed)?;
            let own_path = edges.iter().any(|e| e.get("path").is_some());
            if own_path {
                return Err(listed());
            }
            CornerPick::Edges(edges.iter().map(edge_pick).collect::<Result<_, _>>()?)
        }
        (None, None, None, Some(int), None) => {
            let int_obj = keys(int, &["a", "b"], INTERSECTION)?;
            let (Some(a), Some(b)) = (int_obj.get("a"), int_obj.get("b")) else {
                return Err(INTERSECTION.to_string());
            };
            CornerPick::Intersection { a: line_pick(a, &path, has_outer_path, for_repair)?, b: line_pick(b, &path, has_outer_path, for_repair)? }
        }
        _ => return Err(CORNER.to_string()),
    };
    Ok(CornerParam { pick, path })
}

fn corner_param(v: &Value) -> Result<CornerParam, String> {
    corner_param_inner(v, false)
}

fn pick_param(v: &Value) -> Result<PickParam, String> {
    let o = keys(v, &["edge", "corner", "face", "centre"], PICK)?;
    let (kind, inner) = o.iter().next().filter(|_| o.len() == 1).ok_or_else(|| PICK.to_string())?;
    // Another part is another reference: a repair keeps the one it has.
    if inner.get("path").is_some() {
        return Err("a repair's pick has no `path`: it keeps the reference's own (for another part, add a new one)".into());
    }
    match kind.as_str() {
        "edge" => edge_pick(inner).map(PickParam::Edge),
        "corner" => corner_param_inner(inner, true).map(|c| PickParam::Corner(c.pick)),
        "face" => pick(inner, "a face", FACE).map(PickParam::Face),
        "centre" => CentrePickParam::deserialize(inner).map(PickParam::Centre).map_err(|_| CENTRE_PICK.to_string()),
        _ => Err(PICK.to_string()),
    }
}

/// An attach's pick: one kind, its own path kept, as add reads it.
fn attach_pick(v: &Value) -> Result<AttachPickParam, String> {
    let o = keys(v, &["edge", "corner", "face"], ATTACH_PICK)?;
    let (kind, inner) = o.iter().next().filter(|_| o.len() == 1).ok_or_else(|| ATTACH_PICK.to_string())?;
    match kind.as_str() {
        "edge" => edge_param(inner).map(AttachPickParam::Edge),
        "corner" => corner_param(inner).map(AttachPickParam::Corner),
        "face" => face_param(inner).map(AttachPickParam::Face),
        _ => Err(ATTACH_PICK.to_string()),
    }
}

fn slot_param(v: &Value) -> Result<SlotParam, String> {
    match v {
        Value::String(s) => match s.as_str() {
            "a" => Ok(SlotParam::A),
            "b" => Ok(SlotParam::B),
            "edge" => Ok(SlotParam::Edge),
            "face" => Ok(SlotParam::Face),
            "origin" => Ok(SlotParam::Origin),
            "circle" => Ok(SlotParam::Circle),
            _ => Err(SLOT.to_string()),
        },
        _ => v.as_u64().and_then(|k| usize::try_from(k).ok()).filter(|k| *k < NUMBERED_SLOTS).map(SlotParam::Point).ok_or_else(|| SLOT.to_string()),
    }
}

impl<'de> Deserialize<'de> for PickParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        pick_param(&Value::deserialize(d)?).map_err(D::Error::custom)
    }
}

impl<'de> Deserialize<'de> for AttachPickParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        attach_pick(&Value::deserialize(d)?).map_err(D::Error::custom)
    }
}

impl<'de> Deserialize<'de> for SlotParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        slot_param(&Value::deserialize(d)?).map_err(D::Error::custom)
    }
}

impl<'de> Deserialize<'de> for EdgeParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        edge_param(&Value::deserialize(d)?).map_err(D::Error::custom)
    }
}

impl<'de> Deserialize<'de> for ArmParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        arm_param(&Value::deserialize(d)?).map_err(D::Error::custom)
    }
}

impl<'de> Deserialize<'de> for CornerParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        corner_param(&Value::deserialize(d)?).map_err(D::Error::custom)
    }
}

impl<'de> Deserialize<'de> for SetPointParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        // A centre annotation's keys are never a corner's.
        let centre =
            v.as_object().is_some_and(|o| o.len() == 1 && o.keys().all(|k| ["mark", "line_end", "line", "circle", "radius"].contains(&k.as_str())));
        if centre {
            return CentrePickParam::deserialize(&v).map(SetPointParam::Centre).map_err(|_| D::Error::custom(SET_POINT));
        }
        corner_param(&v).map(SetPointParam::Corner).map_err(D::Error::custom)
    }
}

impl<'de> Deserialize<'de> for FaceParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        face_param(&Value::deserialize(d)?).map_err(D::Error::custom)
    }
}

impl JsonSchema for EdgeParam {
    fn schema_name() -> Cow<'static, str> {
        "DrawingDimensionEdge".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "An edge: a point on it [x, y, z] in the design's frame, or {point} or {body, index} (its index among the body's edges as the model lists them), with path?: the ids of the occurrences its body is placed through, from the top.",
            "anyOf": [{"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3}, {"type": "object"}]
        })
    }
}

impl JsonSchema for FaceParam {
    fn schema_name() -> Cow<'static, str> {
        "DrawingDimensionFace".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A face: a point on it [x, y, z] in the design's frame, or {point} or {body, index} (its index among the body's faces as the model lists them), with path? as an edge's.",
            "anyOf": [{"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3}, {"type": "object"}]
        })
    }
}

impl JsonSchema for ArmParam {
    fn schema_name() -> Cow<'static, str> {
        "DrawingDimensionAngleLine".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A line of an angle: an edge (a point on it [x, y, z], or {point} or {body, index}, with path?; also as {edge: an edge}), straight or round and seen edge-on; or {axis: a cylinder or cone face, with path?}, the face's axis, on a view that doesn't look along it.",
            "anyOf": [{"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3}, {"type": "object"}]
        })
    }
}

impl JsonSchema for CornerParam {
    fn schema_name() -> Cow<'static, str> {
        "DrawingDimensionCorner".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A corner: a point [x, y, z] in the design's frame, or {point} (on a dimension measured horizontally, vertically or along a direction, a point where no corner is can be the outermost point of a circle, an arc or another curved edge that way, or the other way, saved as that edge), {edges: [2 to 16 edges that meet there, or one edge: its end that no other edge reaches, as a dome's tip on its axis]}, {centre: an edge that is a circle or an arc} for its centre (a hole's), {midpoint: a straight edge} for its middle, {extreme: an edge that is a circle, an arc or another curve, side: \"low\" or \"high\"} for its point least far or farthest along a dimension's direction (horizontally, vertically or along a direction; only drawing.dimension.add and a set's new targets, and not on a section view), or {intersection: {a, b}} for the virtual sharp where two lines meet (each line {edge: an edge} or {axis: a cylinder or cone face}, with its own path?), with path? as an edge's.",
            "anyOf": [{"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3}, {"type": "object"}]
        })
    }
}

impl JsonSchema for SetPointParam {
    fn schema_name() -> Cow<'static, str> {
        "DrawingDimensionSetPoint".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A chain's point or a set's origin or target: a corner as a linear dimension takes one, or a centre annotation of the view by its id: {mark} for a centre mark's centre, {line_end: {line, end: `a` or `b`}} for a centre line's own end, or {circle} for a pitch circle's centre.",
            "anyOf": [{"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3}, {"type": "object"}]
        })
    }
}

impl JsonSchema for PickParam {
    fn schema_name() -> Cow<'static, str> {
        "DrawingReferencePick".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "What a reference names now: {edge: an edge}, {corner: a corner} or {face: a face}, each as drawing.dimension.add takes it but without path (the reference keeps its own); a candidate inspect lists is one as it stands. A centre annotation is named again by {centre: {mark}, {line_end: {line, end}}, {line}, {circle} or {radius: {circle, hole}}}, each by its id.",
            "type": "object"
        })
    }
}

impl JsonSchema for AttachPickParam {
    fn schema_name() -> Cow<'static, str> {
        "DrawingDimensionAttachPick".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "What a reference goes onto: {edge: an edge}, {corner: a corner} or {face: a face}, each as drawing.dimension.add takes it, with path?: the occurrences its body is placed through, from the top.",
            "type": "object"
        })
    }
}

impl JsonSchema for SlotParam {
    fn schema_name() -> Cow<'static, str> {
        "DrawingDimensionSlot".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Which of a dimension's references: `a` or `b` (a linear dimension's corners, an angle's lines, or the faces of silhouettes or of faces), `edge` (a length's or a radial dimension's), `face` (a cylinder's or a sphere's), `origin` (a set's), `circle` (a pitch circle's dimension's), or a chain's point or a set's target by its number from 0.",
            "anyOf": [{"type": "string", "enum": ["a", "b", "edge", "face", "origin", "circle"]}, {"type": "integer", "minimum": 0, "maximum": NUMBERED_SLOTS - 1}]
        })
    }
}

/// A dimension, by its id.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DimensionIdParam(pub u64);

impl<'de> Deserialize<'de> for DimensionIdParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) => solidcraft_doc::ids::decode(&s).map(DimensionIdParam).ok_or_else(|| D::Error::custom("must be a dimension's id")),
            _ => Err(D::Error::custom("must be a dimension's id")),
        }
    }
}

impl JsonSchema for DimensionIdParam {
    fn schema_name() -> Cow<'static, str> {
        "DrawingDimensionId".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A dimension's id: 13 characters of lowercase Crockford base32.", "type": "string", "pattern": "^[0-9a-hjkmnp-tv-z]{13}$"})
    }
}

/// Which of a view's two directions an overall dimension measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OverallAxis {
    Horizontal,
    Vertical,
}

/// An occurrence path as `path` reads it.
fn deserialize_path<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u64>, D::Error> {
    path(Some(&Value::deserialize(d)?)).map_err(D::Error::custom)
}

/// One end of a dimension between centres, as `drawing.dimension.add` takes it.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum CentreEndParam {
    /// A centre mark's centre, by the mark's id.
    Mark(super::drawing_centre_mark::MarkId),
    /// One of a centre line's own ends: `a` or `b`, as `drawing.center_line.edit` names them.
    LineEnd { line: super::drawing_centre_line::LineId, end: String },
    /// A centre line, by its id: measured square to it.
    Line(super::drawing_centre_line::LineId),
    /// A pitch circle's centre, by the circle's id.
    Circle(super::drawing_centre_circle::CircleId),
    /// A model point, as a linear dimension's corner.
    Point(CornerParam),
    /// A straight model edge, measured square to the line it lies on.
    Edge(EdgeParam),
}

/// One line of an angle between centre lines, as `drawing.dimension.add` takes it.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum AngleLineParam {
    /// A centre line, by its id.
    Line(super::drawing_centre_line::LineId),
    /// A straight model edge, as the line it lies on.
    Edge(EdgeParam),
    /// A pitch circle's radius through one of its holes: `hole` is the hole's number among the
    /// circle's, from 0, as `drawing.center_circle.inspect` lists them.
    Radius { circle: super::drawing_centre_circle::CircleId, hole: usize },
}

/// What a dimension measures, as `drawing.dimension.add` takes it: the saved record's kinds, with
/// picks for its names.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum KindParam {
    /// The distance between two corners.
    Linear {
        a: CornerParam,
        b: CornerParam,
        /// `aligned` (the default), `horizontal`, `vertical` or `{along: [x, y]}` on the view.
        // `skip_serializing_if` keeps schemars from writing `default: null`, which these fields' types refuse.
        #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Value")]
        direction: Option<LinearDirection>,
        /// `projected` (the default) or `true` (measured aligned).
        #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String")]
        reading: Option<Reading>,
    },
    /// A straight edge's length, or the length of the line a round edge the view sees edge-on draws.
    Length {
        edge: EdgeParam,
        #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Value")]
        direction: Option<LinearDirection>,
        #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String")]
        reading: Option<Reading>,
    },
    /// The angle between two lines: straight edges, round edges the view sees edge-on, or the axes
    /// of cylinder or cone faces.
    Angle {
        a: ArmParam,
        b: ArmParam,
        #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String")]
        reading: Option<Reading>,
        /// π minus the smaller angle.
        #[serde(default)]
        other_side: bool,
    },
    /// A circle's or an arc's radius, on a view that sees it face on.
    Radial {
        edge: EdgeParam,
        /// Its diameter instead. By default, for a whole circle or an arc of half a turn or more.
        #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
        #[schemars(with = "bool")]
        diameter: Option<bool>,
        /// A diameter shown as a linear dimension running this way (`horizontal`, `vertical` or
        /// `{"along": [x, y]}`), its extension lines from the circle's two sides. Left out: a leader.
        #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Value")]
        linear: Option<LinearDirection>,
    },
    /// A pitch circle's diameter (a PCD), by the circle's id: a centre circle on the same view. It
    /// follows the holes the circle goes through, and is lost while the circle is deleted. Its text
    /// starts as the drawing's text for new ones (`drawing.center_style.set`'s `pitch_text`, by
    /// default `{value} PCD`) unless `override_text` gives one.
    Pitch {
        circle: super::drawing_centre_circle::CircleId,
        /// Its radius instead, with false.
        #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
        #[schemars(with = "bool")]
        diameter: Option<bool>,
    },
    /// The distance between two ends, where either may be a centre mark, a centre line or its end,
    /// or a pitch circle's centre, of the same view, by id. It follows the model through them, and
    /// is lost while one is deleted. To a line (a centre line or a straight edge) it is square to
    /// the line, so only `aligned` and `projected`; two lines must be parallel.
    Centres {
        a: CentreEndParam,
        b: CentreEndParam,
        /// As a linear dimension's; `aligned` (the default) is from `a` to `b`, or square to a line.
        #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Value")]
        direction: Option<LinearDirection>,
        /// As a linear dimension's.
        #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String")]
        reading: Option<Reading>,
    },
    /// The angle between two lines, where either may be a centre line or a pitch circle's radius
    /// through one of its holes, of the same view, by id: as `angle` between lines; between two
    /// radii of one pitch circle, the angle at its centre from one hole to the other.
    CentreAngle {
        a: AngleLineParam,
        b: AngleLineParam,
        #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String")]
        reading: Option<Reading>,
        /// π minus the smaller angle between two lines; not for two radii.
        #[serde(default)]
        other_side: bool,
    },
    /// A whole cylinder's diameter between its two silhouettes, on a view that doesn't look along
    /// its axis.
    Cylinder {
        /// A face on the cylinder.
        face: FaceParam,
    },
    /// A sphere's size, on any view: S⌀ when the body's faces on it are the whole sphere, else SR
    /// on the arc of its outline in the view that is on them.
    Sphere {
        /// A face on the sphere.
        face: FaceParam,
    },
    /// A cone's included angle between its two silhouettes, on a view that doesn't look along its
    /// axis; foreshortened unless the view's plane holds the axis.
    Cone {
        /// A face on the cone.
        face: FaceParam,
    },
    /// The radius of a torus's tube, the round of a round part's edge, on a view square to its
    /// axis: R on the arc of its outline in the view that is on the torus.
    Torus {
        /// A face on the torus.
        face: FaceParam,
    },
    /// The distance between a silhouette of one cylinder and a silhouette of another, as the view
    /// shows them; two of one cylinder make its `cylinder` dimension.
    Silhouettes {
        a: SilhouetteParam,
        b: SilhouetteParam,
        /// As a linear dimension's; `aligned` (the default) is square to the silhouettes.
        #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Value")]
        direction: Option<LinearDirection>,
    },
    /// The distance between two flat, parallel faces seen edge-on, or to the tangent of an outside
    /// cylinder or sphere.
    Faces {
        a: FaceParam,
        b: FaceParam,
        /// As a linear dimension's; `aligned` (the default) is square to the faces.
        #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Value")]
        direction: Option<LinearDirection>,
    },
    /// A body's full width or height in the view, saved as a `faces` dimension between the flat
    /// faces or cylinder or sphere tangents that bound it. If one whole cylinder or circle bounds
    /// both sides, its diameter gives the overall size.
    Overall {
        /// The body's name.
        body: String,
        /// The ids of the occurrences its body is placed through, from the top.
        #[serde(default, deserialize_with = "deserialize_path", skip_serializing_if = "Vec::is_empty")]
        #[schemars(with = "Vec<u64>")]
        path: Vec<u64>,
        /// `horizontal` (its width, the default) or `vertical` (its height).
        #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
        #[schemars(with = "OverallAxis")]
        direction: Option<OverallAxis>,
    },
    /// The distances from each point to the next, in order along one line as the view shows them.
    Chain {
        /// 3 to 64 corners or centre annotations.
        points: Vec<SetPointParam>,
        /// As a linear dimension's; `aligned` (the default) is from the first point to the last.
        #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Value")]
        direction: Option<LinearDirection>,
    },
    /// The distances from one origin to each target, in any order, along one line as the view shows
    /// them: a dimension each, stacked.
    Baseline {
        /// A corner, a hole's centre or a centre annotation to measure from.
        origin: SetPointParam,
        /// 2 to 64 corners or centre annotations.
        targets: Vec<SetPointParam>,
        /// As a linear dimension's; `aligned` (the default) is from the origin to the last target.
        #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Value")]
        direction: Option<LinearDirection>,
    },
    /// A baseline set's distances, each shown at the end of a leader from its target, the origin's
    /// as 0.
    Ordinate {
        /// A corner, a hole's centre or a centre annotation to measure from.
        origin: SetPointParam,
        /// 1 to 64 corners or centre annotations.
        targets: Vec<SetPointParam>,
        /// As a linear dimension's; `aligned` (the default) is from the origin to the last target.
        #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Value")]
        direction: Option<LinearDirection>,
    },
    /// On a flat pattern view: the distance between two places of its body's flat, a corner or a
    /// hole's centre to another, a point to a line square to it, or across two parallel lines.
    FlatDistance {
        a: FlatPlaceParam,
        b: FlatPlaceParam,
        /// As a linear dimension's; `aligned` (the default) is square to lines.
        #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Value")]
        direction: Option<LinearDirection>,
    },
    /// On a flat pattern view: the length of a straight edge or a bend line of its body's flat.
    FlatLength {
        /// An edge or a bend.
        line: FlatPlaceParam,
        /// As a linear dimension's.
        #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Value")]
        direction: Option<LinearDirection>,
    },
    /// On a flat pattern view: a round cut-out's diameter, or its radius.
    FlatRadial {
        /// A hole.
        hole: FlatPlaceParam,
        /// Its diameter (the default), or with `false` its radius.
        #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
        #[schemars(with = "bool")]
        diameter: Option<bool>,
    },
}

/// A place on a flat pattern view's flat, by a point in the flat's own millimetres (as
/// `sheet.flat_pattern` reports them, before the view's turn): the nearest of its kind.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum FlatPlaceParam {
    /// A straight edge of the outline or of a cut-out that isn't round: a point on it.
    Edge([f64; 2]),
    /// A bend line: its number in the bend table, or a point on it.
    Bend(BendParam),
    /// Where two straight edges meet.
    Corner([f64; 2]),
    /// A round cut-out: its centre.
    Hole([f64; 2]),
}

/// A bend line by its number in the bend table, or by a point on it.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum BendParam {
    Number(usize),
    At([f64; 2]),
}

/// Symmetric or asymmetric deviations from the nominal, in the drawing's units (degrees for an angle).
#[derive(Clone, Debug, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct PlusMinusToleranceParam {
    /// Upper deviation above nominal (`+plus`).
    pub plus: f64,
    /// Lower deviation below nominal (`-minus`, e.g. `0.1` for `±0.1`).
    pub minus: f64,
}

/// Absolute upper and lower limits, in the drawing's units (degrees for an angle).
#[derive(Clone, Debug, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct LimitsToleranceParam {
    pub upper: f64,
    pub lower: f64,
}

/// An ISO 286 fit code, e.g. `"H7"`.
#[derive(Clone, Debug, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct FitToleranceParam {
    pub fit: String,
}

/// Tolerance or fit code on a single drawing dimension: `{plus, minus}` deviations,
/// `{upper, lower}` limits, or `{fit: "H7"}`.
#[derive(Clone, Debug, PartialEq, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ToleranceParam {
    PlusMinus(PlusMinusToleranceParam),
    Limits(LimitsToleranceParam),
    Fit(FitToleranceParam),
}

/// What `drawing.dimension.add` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct AddParams {
    /// An existing view id (priority), saved Browser name, printed label text, or structural label in the open drawing; text is trimmed, case-sensitive, and must identify exactly one view across all forms.
    pub view: ViewIdParam,
    pub kind: KindParam,
    /// The dimension line's distance on paper from what it measures, in millimetres; the sign says
    /// on which side. New `faces` dimensions (including `overall` measured between faces)
    /// clear the farther end on that side. The saved offset is measured from the ends' midpoint.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub offset_mm: Option<f64>,
    /// `centred` on the dimension line (the default), or `{at: [x, y]}` on paper from the view's
    /// centre.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Value")]
    pub text: Option<TextPlace>,
    /// 0 to 6.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u8", range(min = 0, max = 6))]
    pub decimals: Option<u8>,
    /// The height its text is set at, in millimetres, 1 to 50; the drawing's when not given.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64", range(min = 1.0, max = 50.0))]
    pub text_height: Option<f64>,
    /// How it writes its length, `decimal` (with its own `decimals`) or `fractional_inch` (where the
    /// drawing's unit is the inch); the drawing's when not given.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub length_format: Option<String>,
    /// For `fractional_inch`: 2, 4, 8, 16, 32 or 64, the fraction its length is rounded to (16 when
    /// not given, or the drawing's when the drawing is fractional too).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u8")]
    pub fraction_denominator: Option<u8>,
    /// Its second unit (#22084): `drawing` (the default), `none`, or `{unit, decimals, place}`.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    pub alternate_unit: Option<SecondUnitChoice>,
    /// Shown instead of the number, which is still worked out.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub override_text: Option<String>,
    /// Tolerance or ISO 286 fit code: `{plus, minus}` deviations, `{upper, lower}` limits (in the
    /// drawing's units, or degrees for an angle), or `{fit: "H7"}`.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ToleranceParam")]
    pub tolerance: Option<ToleranceParam>,
    /// `normal` (the default), `auxiliary`, a reference dimension shown in parentheses, or `exact`, a
    /// basic dimension shown in a box; not a chain's or a set's, and never with a tolerance.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "RoleParam")]
    pub role: Option<RoleParam>,
    /// How its dimension lines end at the first thing it measures from, over its sheet's: by default
    /// as its sheet's do. A diameter's first end is the rim nearest its text.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "EndStyleParam")]
    pub first_end: Option<EndStyleParam>,
    /// How its dimension lines end at the other end, over its sheet's. A radius has none.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "EndStyleParam")]
    pub second_end: Option<EndStyleParam>,
    /// Whether a radius's line is jogged and starts near the arc, not at its centre, for a large arc.
    /// A radius of 18.5 mm or less on paper keeps its straight line. Never a diameter's; default false.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub jogged: Option<bool>,
    /// Where its text's centre goes, in paper mm from the sheet's lower-left corner, as edit's drag
    /// takes it: it sets `offset_mm` and `text`, so the Dimension tool places a new one where the
    /// pointer is. For `cylinder`, `faces` and `silhouettes` dimensions, a drag can refuse a line
    /// between the measured ends.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Point2")]
    pub text_to_mm: Option<Point2>,
    /// A point its dimension line, arc or leader passes through, as `text_to_mm` and as edit's drag
    /// takes it: it sets `offset_mm`, or a radial one's `text`. The same placement limits apply.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Point2")]
    pub line_through_mm: Option<Point2>,
    /// True to answer what it would add, adding nothing: no id is taken and no undo step made.
    /// Default: false.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub dry_run: Option<bool>,
}

/// One reviewed pair. A match is never inferred from a number, a label or proximity.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct CompareParams {
    /// Annotation plane and the dimension constraint on it (annotation.list).
    pub plane: u64,
    pub constraint: String,
    /// Sheet and view ids from drawing.inspect in the open drawing.
    pub sheet: String,
    pub view: String,
    pub dimension: DimensionIdParam,
    /// Reviewed occurrence path from the root, explicitly [] for the root itself.
    #[serde(deserialize_with = "deserialize_path")]
    #[schemars(with = "Vec<u64>")]
    pub path: Vec<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonStatus {
    Equivalent,
    Changed,
    Ambiguous,
    Unresolved,
}

/// Unrounded values, in mm or degrees. Limits are absolute, even for signed deviations.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DimensionReading {
    pub nominal: f64,
    pub lower: Option<f64>,
    pub upper: Option<f64>,
}

/// One comparison, scoped to the explicit match. No differences are claimed without both readings.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ComparisonResult {
    pub drawing: String,
    pub sheet: String,
    pub view: String,
    pub dimension: String,
    pub plane: u64,
    pub constraint: String,
    pub path: Vec<u64>,
    pub status: ComparisonStatus,
    pub why: Option<String>,
    /// Effective paper to model ratio. Never applied to a measured model length.
    pub scale: Option<f64>,
    pub model_unit: String,
    pub sheet_unit: String,
    /// Common unit of both readings.
    pub unit: Option<String>,
    pub model: Option<DimensionReading>,
    pub on_sheet: Option<DimensionReading>,
    pub differences: Vec<String>,
}

/// What `drawing.dimension.inspect` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct InspectParams {
    pub dimension: DimensionIdParam,
}

/// What `drawing.dimension.snaps` takes: the dimension being dragged.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct SnapsParams {
    pub dimension: DimensionIdParam,
    /// How far, `[x, y]` in millimetres of paper, a drag has taken its text without moving it yet (a
    /// drag the sheet shows where it goes): the snaps are those it has once `drawing.object.move`
    /// moves it that far. Left out, or `[0, 0]`: where it is.
    #[serde(default)]
    pub by_mm: Option<[f64; 2]>,
}

/// One place a dragged dimension's text snaps to (#29986).
#[derive(Debug, Serialize, JsonSchema)]
pub struct SnapResult {
    /// How far across its line (along `unit` turned a quarter left), or along it, from the sheet's
    /// lower-left corner, in paper mm, for its text's centre.
    pub at_mm: f64,
    /// `part_offset`, `spacing`, `fraction` or `centre`.
    pub kind: String,
    /// A spacing's count of spacings from the parallel dimension beside it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steps: Option<u8>,
    /// A fraction's numerator and denominator, of the gap between two parallel dimensions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fraction: Option<[u8; 2]>,
}

/// What `drawing.dimension.snaps` answers: where a dimension's text snaps while it is dragged.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SnapsResult {
    pub dimension: String,
    /// The unit direction of its line on the sheet; none when it has no snaps.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<[f64; 2]>,
    /// The places across its line, in order.
    pub across: Vec<SnapResult>,
    /// The places along its line: the middle between its extension lines.
    pub along: Vec<SnapResult>,
    /// Its text's centre on the sheet now, which the places are for; none when it has no snaps.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_mm: Option<[f64; 2]>,
    /// Its dimension line on the sheet now, each piece its two ends (two when its text breaks it).
    pub lines_mm: Vec<[[f64; 2]; 2]>,
    /// Its extension lines on the sheet now, each its two ends.
    pub extensions_mm: Vec<[[f64; 2]; 2]>,
    /// The outermost point it measures on its line's side, across the line (along `unit` turned a
    /// quarter anticlockwise), in paper mm: the places are for that side. None without extension lines.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reach_mm: Option<f64>,
}

/// What `drawing.dimension.edit` takes: the dimension, and what to change.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct EditParams {
    pub dimension: DimensionIdParam,
    pub set: DimensionSet,
}

/// What `drawing.dimension.edit` changes, each only when given. What a dimension measures isn't
/// one of them, a set's targets aside: to measure something else, add a new one.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DimensionSet {
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub offset_mm: Option<f64>,
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Value")]
    pub text: Option<TextPlace>,
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u8", range(min = 0, max = 6))]
    pub decimals: Option<u8>,
    /// Text shown instead of the number, or `null` to show the number again.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    pub override_text: Option<Option<String>>,
    /// The height its text is set at, in millimetres, 1 to 50, or `null` to set it at the drawing's
    /// text height again.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64", range(min = 1.0, max = 50.0))]
    pub text_height: Option<Option<f64>>,
    /// How its text sits: `aligned` with and above its line, or `unidirectional` (horizontal), or
    /// `null` to sit as the drawing's standard sets it again.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub text_direction: Option<Option<TextDirection>>,
    /// How it writes its length, `decimal` or `fractional_inch`, or `null` to write it as the
    /// drawing does again.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    pub length_format: Option<Option<String>>,
    /// For `fractional_inch`: 2, 4, 8, 16, 32 or 64. Given alone, it changes the fraction of a
    /// dimension that is written as fractional inches.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u8")]
    pub fraction_denominator: Option<u8>,
    /// Its second unit (#22084): `drawing` to show the drawing's again, `none`, or
    /// `{unit, decimals, place}`.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    pub alternate_unit: Option<SecondUnitChoice>,
    /// Tolerance or ISO 286 fit code (`{plus, minus}`, `{upper, lower}`, or `{fit: "H7"}`), or
    /// `null` to remove it. Refused while it shows that of the sketch dimension it was brought in
    /// from: `sketch.dimension_tolerance` changes it there.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    pub tolerance: Option<Option<ToleranceParam>>,
    /// `normal`, `auxiliary` (a reference dimension, in parentheses) or `exact` (a basic dimension,
    /// boxed); an auxiliary or exact one takes no tolerance. Refused as `tolerance` is.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "RoleParam")]
    pub role: Option<RoleParam>,
    /// How its dimension lines end at the first thing it measures from, or `null` to end them there
    /// as its sheet's do.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    pub first_end: Option<Option<EndStyleParam>>,
    /// How its dimension lines end at the other end, or `null` to end them there as its sheet's do.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    pub second_end: Option<Option<EndStyleParam>>,
    /// Whether a radius's line is jogged and starts near the arc, as add takes it.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub jogged: Option<bool>,
    /// A linear, length, chain or set dimension's.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Value")]
    pub direction: Option<LinearDirection>,
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub reading: Option<Reading>,
    /// An angle's: π minus the smaller angle.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub other_side: Option<bool>,
    /// A radial dimension's: its diameter, or its radius.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub diameter: Option<bool>,
    /// A diameter's: shown as a linear dimension running this way (`horizontal`, `vertical` or
    /// `{"along": [x, y]}`), or `null` for a leader again.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Value")]
    pub linear: Option<Option<LinearDirection>>,
    /// A drag: where the text's centre goes, in paper mm from the sheet's lower-left corner. It sets
    /// `offset_mm` and `text`. For `cylinder`, `faces` and `silhouettes` dimensions, a drag can
    /// refuse a line between the measured ends.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Point2")]
    pub text_to_mm: Option<Point2>,
    /// A drag: a point the dimension line passes through, as `text_to_mm` (a baseline set's nearest
    /// line, or the end of an ordinate set's leaders). It sets `offset_mm`, or a radial one's `text`,
    /// which turns with its leader. The same placement limits apply.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Point2")]
    pub line_through_mm: Option<Point2>,
    /// A set's targets: some taken out by number, then some added after the rest. It stays the
    /// one dimension.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    pub targets: Option<TargetsSet>,
}

/// The targets a set's edit takes out and adds.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct TargetsSet {
    /// Targets taken out, by their numbers from 0 in the set as it is; each once.
    pub remove: Vec<usize>,
    /// Corners or centre annotations added after the targets that stay.
    pub add: Vec<SetPointParam>,
}

/// What `drawing.dimension.repair` takes: the dimension, which of its references, and what that
/// reference names now.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct RepairParams {
    pub dimension: DimensionIdParam,
    pub slot: SlotParam,
    pub pick: PickParam,
}

/// What `drawing.dimension.attach` takes: the dimension, which of its references, what that
/// reference goes onto, and whether only to answer.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct AttachParams {
    pub dimension: DimensionIdParam,
    /// As a repair's, and a length's two ends `a` (its first as measured) and `b`.
    pub slot: SlotParam,
    pub pick: AttachPickParam,
    /// True to answer what it would make, changing nothing: no undo step. Default: false.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub dry_run: Option<bool>,
}

/// What `drawing.dimension_spacing.set` takes: the drawing's dimension spacing, on paper, in
/// millimetres. Left out, it keeps its value.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct SpacingParams {
    /// How far a new dimension's line sits from what it measures when add is given no offset or
    /// drag: more than 0, at most 5000.
    #[serde(default)]
    pub offset_mm: Option<f64>,
}

/// What `drawing.dimension_spacing.set` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SpacingResult {
    /// The spacing the drawing places new dimensions at now, in millimetres.
    pub spacing: Value,
    /// Whether the drawing keeps a spacing of its own; false: the default, saved as nothing.
    pub own: bool,
    /// The fields this call changed.
    pub changed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `drawing.dimension.edit` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct EditResult {
    pub dimension: String,
    /// The fields the edit changed.
    pub changed: Vec<String>,
    /// What to know about it: a sketch dimension's tolerance it no longer shows, as it measures
    /// another way.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One of the things an ambiguous reference's name finds, or a lead a lost one lists: as it stands,
/// a repair's pick.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CandidateResult {
    /// An edge, as `{body, index}` names it.
    Edge { body: String, index: usize },
    /// A point where the named edges meet, in the design's frame.
    Corner([f64; 3]),
    /// A face, as `{body, index}` names it.
    Face { body: String, index: usize },
}

/// One of a chain's or a set's members as the model has it now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MemberResult {
    /// Model millimetres: an ordinate set's negative for a target before its origin.
    pub value: f64,
    pub text: String,
}

/// What the sketch dimension a dimension follows says beside its value.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FollowedResult {
    /// The tolerance beside the value this reads: deviations and limits in mm, or radians for an angle.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tolerance: Option<Value>,
    /// `normal`, `auxiliary` or `exact`.
    pub role: RoleParam,
}

/// An arrowhead of a dimension on its sheet.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ArrowResult {
    /// Its tip: paper millimetres from the sheet's lower-left corner.
    pub tip: [f64; 2],
    /// The unit direction it points in.
    pub points: [f64; 2],
    /// The end of its dimension line it is at, whose style is the dimension's `first_end` or
    /// `second_end`; none for a note's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<LineEnd>,
}

/// Where a dimension's parts sit on its view's sheet, in paper millimetres from the sheet's lower-left
/// corner (the frame of `drawing.scene`): its lines as laid out, before an arrowhead stops one at its
/// base. The ink, a descender included, is in `drawing.scene`'s `objects[].bounds_mm`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DimensionLayoutResult {
    /// Each from near what it measures to past the dimension line; a chain's shared one once.
    pub extension_lines: Vec<Vec<[f64; 2]>>,
    /// Lines and arcs from arrow tip to arrow tip, with any run-on to a text outside.
    pub dimension_lines: Vec<Vec<[f64; 2]>>,
    pub arrows: Vec<ArrowResult>,
    /// Each set text's box, as the arrows fit by (its cap height and measured width): start and end on
    /// the line's side, then end and start on the far side, so it reads from its first corner to its
    /// second. A chain has one for each member, from its first point.
    pub text_boxes: Vec<[[f64; 2]; 4]>,
}

/// A dimension as the model has it now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DimensionResult {
    pub dimension: String,
    pub view: String,
    /// The record, as the drawing saves it.
    pub record: Value,
    /// How its dimension lines end at the first thing it measures from: its own end style there,
    /// else its sheet's.
    #[schemars(with = "EndStyleParam")]
    pub first_end: EndStyle,
    /// How its dimension lines end at the other end: its own end style there, else its sheet's.
    #[schemars(with = "EndStyleParam")]
    pub second_end: EndStyle,
    /// `ok`, `overridden`, `ambiguous`, `suppressed`, `failed`, `lost` or `unmeasurable`.
    pub status: String,
    /// Why it failed, is lost or is unmeasurable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// What it reads: model millimetres, or degrees for an angle; a chain's overall, how far a set's farthest target is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// Whether a measured line leaves the view's plane, so the view shows it shorter.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub foreshortened: Option<bool>,
    /// What it shows: its text with `{value}` filled in, else the number in the drawing's units;
    /// none for a chain or a set, which show their members'.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Its measured number as it reads with no text of its own, whenever it is measured: what a
    /// dimension whose text hides it would show again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measured_text: Option<String>,
    /// The tolerance and role of the sketch dimension it was brought in from (`record.tolerance_from`),
    /// when that one has any and this still reads its value: shown unless the record has its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub followed: Option<FollowedResult>,
    /// A chain's members, from its first point to its last, or a set's, one for each target in its order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<MemberResult>,
    /// When it has no value now: the last one it read, kept when the design is saved, as `value` gives it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_good: Option<f64>,
    /// Every name it measures was found by exact history.
    pub exact: bool,
    /// What its name finds when ambiguous, or the leads when lost: never taken but by a repair.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<CandidateResult>,
    /// Where it sits on its view's sheet now, the model read as it is now; none when it isn't drawn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<DimensionLayoutResult>,
    /// Why it has no layout, or no box for its text, when `status` doesn't already say it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout_why: Option<String>,
    /// What to know about it: a view edited since to leave out what it points at.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// `true` for a dry run of `drawing.dimension.add`, which added nothing; left out otherwise.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[cfg(test)]
#[path = "drawing_dimension_tests.rs"]
mod tests;
