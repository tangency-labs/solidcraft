//! Contracts and result types for the commands in `cmd/sketch_3d.rs`: `sketch.create3d`,
//! `sketch.line3d`, `sketch.spline3d`, `sketch.spline3d.control_point`, `sketch.arc3d`,
//! `sketch.point3d`, `sketch.move3d` and `sketch.blend_curve3d`.
//!
//! The handlers read their parameters from the raw JSON, so each key here reads as its handler
//! reads it and fails with the handler's message. Whether the sketch has 3D Sketch on, a wire
//! exists or a point is in range stays the handler's to check, as does `move3d` being given
//! neither `to` nor `by`. A call with several problems may get a different one first in strict
//! than with the check off (the check goes key by key, the handlers in their own order).

use std::borrow::Cow;

use cad_values::Vec3;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use super::check::whole;
use super::component::MatrixParam;
use super::inspect::SketchTarget as ExactSketchTarget;
use super::motion::require;
use super::sketch_ends::SketchTarget;
use super::sketch_shapes::{Created, DrawId, DrawIds};
use super::types::{Point3, PointExpr3, SketchRef, present};
use crate::params;

/// Start a 3D sketch with no plane to choose: a new sketch with 3D Sketch on, opened for
/// editing, so `sketch.line3d`, `sketch.spline3d`, `sketch.arc3d` and `sketch.point3d` draw in
/// it at once. The sketch rests on the XY origin plane of the active component, and its curves
/// may leave that plane. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct Create3dParams {
    /// Open Model view to edit in; defaults to the focused or most recent Model view.
    #[serde(default)]
    #[schemars(range(min = 1, max = 9007199254740992_u64))]
    pub view: Option<u64>,
    /// The sketch's name. Default: numbered.
    #[serde(default)]
    pub name: Option<String>,
}

/// What `sketch.create3d` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Create3dResult {
    /// The Model view owning this sketch edit. Runtime identity, not a design feature.
    pub sketching_view: u64,
    /// The new sketch's feature id.
    pub sketch: u64,
    /// Its name.
    pub name: String,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Draw 3D lines through world points, one line per segment, joined end to end. Needs 3D Sketch
/// on for the sketch (`sketch.options` with `sketch_3d: true`). One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = points_required)]
pub struct Line3dParams {
    /// One name or a list in segment order, at most one per segment. The sketch names the rest.
    /// Each name must be unique in the sketch and fit in 512 UTF-8 bytes. As well as the 2D
    /// restrictions, 3D names exclude whitespace and the reference separators `.`, `:` and `@`.
    #[serde(default)]
    pub ids: Option<DrawIds>,
    // Optional in the type and required in the schema (`points_required`): left out, the handler
    // refuses it with its own message, not the check's "is required".
    /// The world points [x, y, z] in mm, 2 to 500: one line per segment between neighbours.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "DrawnPoints")]
    pub points: Option<DrawnPoints>,
    /// The sketch to draw in: its feature id or its name. Default: the one being edited.
    #[serde(default)]
    pub sketch: Option<SketchTarget>,
}

/// Draw a smooth 3D curve through world fit points. Needs 3D Sketch on for the sketch
/// (`sketch.options` with `sketch_3d: true`). One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = points_required)]
pub struct Spline3dParams {
    // Optional in the type and required in the schema, as `Line3dParams::points`.
    /// The world fit points [x, y, z] in mm, 2 to 500, which the curve passes through.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "DrawnPoints")]
    pub points: Option<DrawnPoints>,
    /// The sketch to draw in: its feature id or its name. Default: the one being edited.
    #[serde(default)]
    pub sketch: Option<SketchTarget>,
}

/// Add one freehand stroke as a 3D spline, enabling 3D Sketch on the target. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = points_required)]
pub struct Brush3dParams {
    /// The sampled world points [x, y, z] in mm, 2 to 500.
    #[serde(default, deserialize_with = "some")]
    #[schemars(with = "DrawnPoints")]
    pub points: Option<DrawnPoints>,
    /// Feature id or name of the sketch. Default: the one being edited.
    #[serde(default)]
    pub sketch: Option<SketchTarget>,
    /// Brush diameter in millimetres. Defaults to 1 mm.
    #[serde(default)]
    #[schemars(range(min = 1e-9, max = 1e9))]
    pub diameter: Option<f64>,
    /// Opaque sRGB color as three bytes. Defaults to the theme's sketch color.
    #[serde(default)]
    pub color: Option<[u8; 3]>,
}

/// A clean shape the 3D Brush draws in place of a freehand stroke.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BrushShape {
    /// One straight stroke from `from` to `to`.
    #[default]
    Line,
    /// A straight stroke from `from` to its tip at `to`, and two short strokes that make its head.
    Arrow,
    /// Four straight strokes round the rectangle with opposite corners `from` and `to`.
    Rectangle,
    /// One closed smooth stroke round the ellipse that fills the rectangle from `from` to `to`.
    Ellipse,
}

/// Add a 3D Brush shape (a line, an arrow, a rectangle or an ellipse) as brush strokes on a flat
/// plane, enabling 3D Sketch on the target. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BrushShapeParams {
    /// Which shape to draw.
    pub shape: BrushShape,
    /// Where the shape starts, world [x, y, z] in mm: a line's first end, an arrow's tail, or a
    /// corner of the rectangle (for an ellipse, of the rectangle it fills).
    pub from: [f64; 3],
    /// Where the shape ends, world [x, y, z] in mm: a line's other end, an arrow's tip, or the
    /// opposite corner. It is moved onto the shape's plane through `from`.
    pub to: [f64; 3],
    /// The direction along the shape's plane that a rectangle's first sides run along. Default:
    /// world X.
    #[serde(default)]
    pub x_axis: Option<[f64; 3]>,
    /// A second direction along the plane, made square to `x_axis`. Default: world Y.
    #[serde(default)]
    pub y_axis: Option<[f64; 3]>,
    /// Feature id or name of the sketch. Default: the one being edited.
    #[serde(default)]
    pub sketch: Option<SketchTarget>,
    /// Brush diameter in millimetres. Defaults to 1 mm.
    #[serde(default)]
    #[schemars(range(min = 1e-9, max = 1e9))]
    pub diameter: Option<f64>,
    /// Opaque sRGB color as three bytes. Defaults to the theme's sketch color.
    #[serde(default)]
    pub color: Option<[u8; 3]>,
}

/// A copied stroke in world coordinates, independent of its source sketch.
#[derive(Clone, Debug, Deserialize, serde::Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CopiedInk {
    #[schemars(length(min = 2, max = 500))]
    pub points: Vec<[f64; 3]>,
    #[schemars(range(min = 1e-9, max = 1e9))]
    pub diameter: f64,
    pub color: Option<[u8; 3]>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PasteInkParams {
    #[schemars(length(min = 1, max = 10000))]
    pub strokes: Vec<CopiedInk>,
    pub sketch: Option<SketchTarget>,
}

#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct PasteInkResult {
    pub sketch: u64,
    pub strokes: Vec<String>,
}

/// Move or rotate one or more finished 3D Brush strokes in world coordinates.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveInkParams {
    #[schemars(length(min = 1, max = 10000))]
    pub strokes: Vec<InkStroke>,
    pub by: Option<[f64; 3]>,
    pub matrix: Option<MatrixParam>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InkStroke {
    pub sketch: ExactSketchTarget,
    pub wire: String,
}

/// Strokes to erase in one undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EraseInkParams {
    #[schemars(length(min = 1, max = 10000))]
    pub strokes: Vec<InkStroke>,
}

/// Set the width, sRGB color, or both on the selected strokes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditInkParams {
    #[schemars(length(min = 1, max = 10000))]
    pub strokes: Vec<InkStroke>,
    #[schemars(range(min = 1e-9, max = 1e9))]
    pub diameter: Option<f64>,
    pub color: Option<[u8; 3]>,
}

#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct InkEditResult {
    pub strokes: usize,
}

/// Uniform scale about the center of the selected strokes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScaleInkParams {
    #[schemars(length(min = 1, max = 10000))]
    pub strokes: Vec<InkStroke>,
    #[schemars(range(min = 0.01, max = 100))]
    pub factor: f64,
}

/// Draw a smooth cubic 3D curve shaped by world control points: it starts on the first, ends on
/// the last and is pulled towards the ones between without passing through them. Needs 3D Sketch
/// on for the sketch (`sketch.options` with `sketch_3d: true`). One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = points_required)]
pub struct ControlSpline3dParams {
    // Optional in the type and required in the schema, as `Line3dParams::points`.
    /// The world control points [x, y, z] in mm, 3 to 500. The curve passes through the first
    /// and the last only.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ControlPoints")]
    pub points: Option<ControlPoints>,
    /// The sketch to draw in: its feature id or its name. Default: the one being edited.
    #[serde(default)]
    pub sketch: Option<SketchTarget>,
}

/// Draw an exact circular arc through three world points: it starts at `start`, bends
/// through `through` and ends at `end`. Needs 3D Sketch on for the sketch
/// (`sketch.options` with `sketch_3d: true`). One undo step. Three points on one line, or
/// two that are the same point, stay the handler's to refuse.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = ends_required)]
pub struct Arc3dParams {
    /// Optional name for the arc, unique within this sketch. The same 512-byte limit and
    /// character restrictions apply as for `sketch.line3d`.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "DrawId")]
    pub id: Option<DrawId>,
    // Optional in the type and required in the schema, as `Line3dParams::points`: left out,
    // the handler refuses the call with its own "`start` must be a point [x, y, z]".
    /// The arc's first end, as a world point [x, y, z] in mm.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "WorldPoint")]
    pub start: Option<WorldPoint>,
    /// A point the arc bends through, between its two ends, as a world point [x, y, z] in mm.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "WorldPoint")]
    pub through: Option<WorldPoint>,
    /// The arc's other end, as a world point [x, y, z] in mm.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "WorldPoint")]
    pub end: Option<WorldPoint>,
    /// The sketch to draw in: its feature id or its name. Default: the one being edited.
    #[serde(default)]
    pub sketch: Option<SketchTarget>,
}

/// Draw a 3D point at a world point. Needs 3D Sketch on for the sketch (`sketch.options` with
/// `sketch_3d: true`). One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = point_required)]
pub struct Point3dParams {
    // Optional in the type and required in the schema, as `Line3dParams::points`.
    /// The world point [x, y, z] in mm.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "WorldPoint")]
    pub point: Option<WorldPoint>,
    /// The sketch to draw in: its feature id or its name. Default: the one being edited.
    #[serde(default)]
    pub sketch: Option<SketchTarget>,
}

/// Move one fit point of a drawn 3D curve or point, or a point on the sketch plane, to a world
/// point or by a world offset. The points joined to it move too. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = move_required)]
pub struct Move3dParams {
    // Optional in the type and required in the schema, as `Line3dParams::points`.
    /// The drawn 3D curve or point to move, by id.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "WireId")]
    pub wire: Option<WireId>,
    /// Instead of `wire`: a point on the sketch plane (`l1.end`, `p3`: a line's or an arc's end,
    /// a fit point of a spline, a lone point). The lines, arcs and fit-point splines through it,
    /// or the lone point, become drawn 3D curves through the same places first (an arc an exact
    /// 3D arc); their constraints and dimensions go. Needs 3D Sketch on.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PlanePointId")]
    pub point: Option<PlanePointId>,
    /// Which fit point of the curve, or control point of a control point spline (0 is the
    /// first), below 500. Default: 0.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FitIndex")]
    pub index: Option<FitIndex>,
    /// Where the fit point goes, as a world point [x, y, z] in mm. Wins over `by`. The schema
    /// requires `to` or `by`; the handler refuses a call with neither.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "MoveTarget")]
    pub to: Option<MoveTarget>,
    /// How far the fit point moves, as a world offset [dx, dy, dz] in mm. Used when `to` is not
    /// given.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "MoveTarget")]
    pub by: Option<MoveTarget>,
    /// The sketch the curve is in: its feature id or its name. Default: the one being edited.
    #[serde(default)]
    pub sketch: Option<SketchTarget>,
}

/// Join an end of one 3D curve to an end of another with one curve that is tangent to both where
/// it meets them, or curvature continuous and more with `continuity`. The ends are those of
/// curves drawn in the 3D sketch (3D Line, 3D Arc, 3D Spline, 3D Control Point Spline) or of
/// model edges included in it with `sketch.include_3d`. The new curve is a 3D control point
/// spline of 4, 6, 8 or 10 control points (g1 to g4); with `continuity` given it follows the
/// curves when they move or turn. Needs 3D Sketch on for the sketch (`sketch.options` with `sketch_3d: true`). One undo
/// step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = blend_ends_required)]
pub struct BlendCurve3dParams {
    // Optional in the type and required in the schema, as `Line3dParams::points`.
    /// The end the new curve starts on: a 3D curve's id and `.start` or `.end`, such as `w1.end`.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "CurveEnd")]
    pub a: Option<CurveEnd>,
    /// The end the new curve ends on, named the same way, such as `w2.start`.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "CurveEnd")]
    pub b: Option<CurveEnd>,
    /// g1 (the default), g2, g3 or g4: how far the new curve matches each curve where it meets
    /// it (tangent, then curvature, then its rate and the torsion, then the next derivative).
    /// Given, the new curve follows the curves when they move or turn.
    #[serde(default)]
    pub continuity: Option<super::sketch_create::BlendContinuity>,
    /// The sketch the curves are in: its feature id or its name. Default: the one being edited.
    #[serde(default)]
    pub sketch: Option<SketchTarget>,
}

/// What `sketch.blend_curve3d` says of an `a` or `b` that names no curve end.
pub const CURVE_END_MUST: &str = "must be an end of a 3D curve, such as `w1.end` or `w2.start`";

/// An end of a 3D sketch curve as `sketch.blend_curve3d` takes it: the curve's id, then `.start`
/// or `.end`. Whether the sketch has that curve is the handler's to check.
#[derive(Clone, Debug, PartialEq)]
pub struct CurveEnd {
    /// The curve's id.
    pub curve: String,
    /// Whether the end is where the curve ends, not where it starts.
    pub at_end: bool,
}

impl CurveEnd {
    /// The end `v` names, when it is text of that form.
    pub fn read(v: &Value) -> Option<CurveEnd> {
        let (curve, role) = v.as_str()?.rsplit_once('.')?;
        let at_end = match role {
            "start" => false,
            "end" => true,
            _ => return None,
        };
        (!curve.is_empty() && curve.len() <= 512).then(|| CurveEnd { curve: curve.to_string(), at_end })
    }
}

impl<'de> Deserialize<'de> for CurveEnd {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        CurveEnd::read(&Value::deserialize(d)?).ok_or_else(|| D::Error::custom(CURVE_END_MUST))
    }
}

impl JsonSchema for CurveEnd {
    fn schema_name() -> Cow<'static, str> {
        "CurveEnd".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"type": "string", "pattern": "^.+\\.(start|end)$", "maxLength": 518})
    }
}

fn blend_ends_required(schema: &mut Schema) {
    require(schema, "a");
    require(schema, "b");
}

/// A key that, once given (`null` included), must parse as `T`, as the handlers read it.
fn some<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

fn points_required(schema: &mut Schema) {
    require(schema, "points");
}

fn point_required(schema: &mut Schema) {
    require(schema, "point");
}

fn ends_required(schema: &mut Schema) {
    require(schema, "start");
    require(schema, "through");
    require(schema, "end");
}

fn move_required(schema: &mut Schema) {
    schema.insert(
        "allOf".into(),
        json!([
            {"anyOf": [{"required": ["wire"]}, {"required": ["point"]}]},
            {"not": {"required": ["wire", "point"]}},
            {"not": {"required": ["point", "index"]}},
            {"anyOf": [{"required": ["to"]}, {"required": ["by"]}]},
        ]),
    );
}

/// What the 3D drawing commands say of a coordinate that is neither a number nor an expression.
pub const POINT3_MUST: &str = "a 3D point's coordinates must be numbers or expressions over the design's parameters";

/// A 3D point's three coordinates, from `[x, y, z]` or `{x, y, z}` (as `params::vec3` reads a
/// point), each still as given: a number or an expression (#10608).
pub fn point3_coordinates(v: &Value) -> Option<[&Value; 3]> {
    match v {
        Value::Array(a) if a.len() == 3 => Some([&a[0], &a[1], &a[2]]),
        Value::Object(o) => Some([o.get("x")?, o.get("y")?, o.get("z")?]),
        _ => None,
    }
}

/// Whether a coordinate is one the 3D drawing commands take: a number in range (as
/// `params::finite` takes it), or an expression (text of at most 4096 bytes, not blank). Whether
/// the expression evaluates is the handler's to check: it has the design.
fn coordinate(v: &Value) -> bool {
    match v {
        Value::Number(n) => n.as_f64().and_then(params::finite).is_some(),
        Value::String(e) => !e.trim().is_empty() && e.len() <= 4096,
        _ => false,
    }
}

/// A 3D point whose coordinates are numbers or expressions, with the handler's messages: `shape`
/// for something that is no point.
fn expr_point(v: &Value, shape: &str) -> Result<[Value; 3], String> {
    let c = point3_coordinates(v).ok_or_else(|| shape.to_string())?;
    if !c.iter().all(|c| coordinate(c)) {
        return Err(whole(POINT3_MUST));
    }
    Ok(c.map(Clone::clone))
}

/// The `points` of `sketch.line3d` and `sketch.spline3d`: a list of 2 to 500 points, each
/// `[x, y, z]` or `{x, y, z}` with numbers or expressions over the design's parameters, as their
/// `points` reader takes it, with its messages.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnPoints(pub Vec<[Value; 3]>);

impl<'de> Deserialize<'de> for DrawnPoints {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        drawn_points(Value::deserialize(d)?, 2).map(DrawnPoints).map_err(D::Error::custom)
    }
}

/// A list of `min` to 500 points, each `[x, y, z]` or `{x, y, z}` with numbers or expressions, as
/// the 3D drawing commands' `points` reader takes it, with its messages.
fn drawn_points(v: Value, min: usize) -> Result<Vec<[Value; 3]>, String> {
    let max = solidcraft_sketch::MAX_FIT_POINTS;
    let Value::Array(a) = v else {
        return Err(whole("`points` must list [x,y,z] points"));
    };
    if a.len() < min || a.len() > max {
        return Err(whole(format!("`points` needs {min} to {max} points")));
    }
    a.iter().map(|v| expr_point(v, &whole("a point must be [x, y, z]"))).collect()
}

impl JsonSchema for DrawnPoints {
    fn schema_name() -> Cow<'static, str> {
        "DrawnPoints".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<PointExpr3>();
        json_schema!({
            "description": "World points [x, y, z] in mm, 2 to 500, each coordinate a number or an expression over the design's parameters.",
            "type": "array",
            "items": point,
            "minItems": 2,
            "maxItems": solidcraft_sketch::MAX_FIT_POINTS
        })
    }
}

/// The `points` of `sketch.spline3d.control_point`: a list of 3 to 500 control points, each as a
/// point of [`DrawnPoints`], with the handler's messages.
#[derive(Clone, Debug, PartialEq)]
pub struct ControlPoints(pub Vec<[Value; 3]>);

impl<'de> Deserialize<'de> for ControlPoints {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        drawn_points(Value::deserialize(d)?, solidcraft_sketch::MIN_CONTROL_POINTS).map(ControlPoints).map_err(D::Error::custom)
    }
}

impl JsonSchema for ControlPoints {
    fn schema_name() -> Cow<'static, str> {
        "ControlPoints".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<PointExpr3>();
        json_schema!({
            "description": "World control points [x, y, z] in mm, 3 to 500, each coordinate a number or an expression over the design's parameters.",
            "type": "array",
            "items": point,
            "minItems": solidcraft_sketch::MIN_CONTROL_POINTS,
            "maxItems": solidcraft_sketch::MAX_FIT_POINTS
        })
    }
}

/// The `point` of `sketch.point3d` and the ends of `sketch.arc3d`: `[x, y, z]` or `{x, y, z}`,
/// each coordinate a number or an expression over the design's parameters, with the handler's
/// messages.
#[derive(Clone, Debug, PartialEq)]
pub struct WorldPoint(pub [Value; 3]);

impl<'de> Deserialize<'de> for WorldPoint {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        expr_point(&Value::deserialize(d)?, "must be a point [x, y, z]").map(WorldPoint).map_err(D::Error::custom)
    }
}

impl JsonSchema for WorldPoint {
    fn schema_name() -> Cow<'static, str> {
        "WorldPoint".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        generator.subschema_for::<PointExpr3>()
    }
}

/// The `to` and `by` of `sketch.move3d`: a [`Point3`], with the handler's message.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MoveTarget(pub Vec3);

impl<'de> Deserialize<'de> for MoveTarget {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        params::vec3(&Value::deserialize(d)?).map(MoveTarget).ok_or_else(|| D::Error::custom("must be [x,y,z]"))
    }
}

impl JsonSchema for MoveTarget {
    fn schema_name() -> Cow<'static, str> {
        "MoveTarget".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        generator.subschema_for::<Point3>()
    }
}

/// The `wire` of `sketch.move3d`: text, as the handler reads it. Whether a drawn curve or point
/// has that id is the handler's to check.
#[derive(Clone, Debug, PartialEq)]
pub struct WireId(pub String);

impl<'de> Deserialize<'de> for WireId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) => Ok(WireId(s)),
            _ => Err(D::Error::custom("must be a 3D curve or point id")),
        }
    }
}

impl JsonSchema for WireId {
    fn schema_name() -> Cow<'static, str> {
        "WireId".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"type": "string"})
    }
}

/// The `point` of `sketch.move3d`: a sketch point reference (`p3`, `l1.end`). Whether the
/// sketch has that point is the handler's to check.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanePointId(pub String);

impl<'de> Deserialize<'de> for PlanePointId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) => Ok(PlanePointId(s)),
            _ => Err(D::Error::custom("must be a sketch point id")),
        }
    }
}

impl JsonSchema for PlanePointId {
    fn schema_name() -> Cow<'static, str> {
        "PlanePointId".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"type": "string"})
    }
}

/// The `index` of `sketch.move3d`: a whole number below 500, as the handler reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FitIndex(pub usize);

impl<'de> Deserialize<'de> for FitIndex {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?
            .as_u64()
            .and_then(|v| usize::try_from(v).ok())
            .filter(|v| *v < solidcraft_sketch::MAX_FIT_POINTS)
            .map(FitIndex)
            .ok_or_else(|| D::Error::custom("must be a fit point index below 500"))
    }
}

impl JsonSchema for FitIndex {
    fn schema_name() -> Cow<'static, str> {
        "FitIndex".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"type": "integer", "minimum": 0, "maximum": solidcraft_sketch::MAX_FIT_POINTS - 1})
    }
}

/// What `sketch.line3d`, `sketch.spline3d`, `sketch.spline3d.control_point`, `sketch.arc3d` and
/// `sketch.blend_curve3d` return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Curves3dResult {
    /// The ids of the curves drawn: one per segment for a line, one for a spline or an arc.
    pub curves: Vec<String>,
    /// The constraints made (#10608): the Coincident joints to the drawn 3D ends it meets, and a Fix
    /// that holds each point placed by expressions where they put it.
    pub constraints: Vec<String>,
    /// The sketch's solve: `{solved, dof}`.
    pub sketch: Value,
    /// Everything the call added to the sketch: `{points, curves, constraints, dimensions}`, and
    /// `wires` when there are any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<Created>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `sketch.point3d` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Point3dResult {
    /// The id of the point drawn.
    pub point: String,
    /// The constraints made (#10608): the Coincident joints to the drawn 3D ends it meets, and a Fix
    /// that holds each point placed by expressions where they put it.
    pub constraints: Vec<String>,
    /// The sketch's solve: `{solved, dof}`.
    pub sketch: Value,
    /// Everything the call added to the sketch: `{points, curves, constraints, dimensions}`, and
    /// `wires` when there are any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<Created>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `sketch.move3d` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Move3dResult {
    /// How many fit points moved: the one asked for and the points joined to it.
    pub moved: usize,
    /// With `point`: the drawn 3D curves the plane geometry through it became.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub curves: Vec<String>,
    /// With `point`: the drawn curve the moved point is on now (the first of `curves`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wire: Option<String>,
    /// With `point`: which fit point of `wire` it is, for moving it again with `wire` and `index`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<usize>,
    /// The sketch's solve: `{solved, dof}`.
    pub sketch: Value,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// An axis of the sketch's 3D space: `x`, `y` or `z`, in any case.
#[derive(Clone, Copy, Debug)]
pub enum AxisName {
    X,
    Y,
    Z,
}

impl<'de> Deserialize<'de> for AxisName {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        match Value::deserialize(d)?.as_str().map(str::to_ascii_lowercase).as_deref() {
            Some("x") => Ok(AxisName::X),
            Some("y") => Ok(AxisName::Y),
            Some("z") => Ok(AxisName::Z),
            _ => Err(D::Error::custom("must be x, y or z")),
        }
    }
}

impl JsonSchema for AxisName {
    fn schema_name() -> Cow<'static, str> {
        "AxisName".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "x, y or z, in any case.", "type": "string", "pattern": "^[XxYyZz]$"})
    }
}

/// Make drawn 3D lines parallel to an axis.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct AlongAxisParams {
    /// A drawn 3D line's id.
    #[serde(default)]
    pub line: Option<String>,
    /// Several drawn 3D lines' ids, each made parallel to the axis.
    #[serde(default)]
    pub lines: Option<Vec<String>>,
    /// The axis of the sketch's 3D space (its component's, for a sketch in a component).
    pub axis: AxisName,
    /// The sketch (default: the one being edited).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "SketchRef")]
    pub sketch: Option<SketchRef>,
}

/// What `sketch.constraint.along_axis` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AlongAxisResult {
    /// The constraint ids, one per line (an existing one when the line already had it).
    pub constraints: Vec<String>,
    /// The sketch's solve: `{solved, dof}`.
    pub sketch: Value,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// An origin plane of the sketch's 3D space: `xy`, `yz` or `xz`, in any case and either order, as
/// Parallel takes them.
#[derive(Clone, Copy, Debug)]
pub enum PlaneName {
    Xy,
    Yz,
    Xz,
}

impl<'de> Deserialize<'de> for PlaneName {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        match Value::deserialize(d)?.as_str().and_then(solidcraft_sketch::OriginPlane::from_name) {
            Some(solidcraft_sketch::OriginPlane::Xy) => Ok(PlaneName::Xy),
            Some(solidcraft_sketch::OriginPlane::Yz) => Ok(PlaneName::Yz),
            Some(solidcraft_sketch::OriginPlane::Xz) => Ok(PlaneName::Xz),
            None => Err(D::Error::custom("must be xy, yz or xz")),
        }
    }
}

impl JsonSchema for PlaneName {
    fn schema_name() -> Cow<'static, str> {
        "PlaneName".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "xy, yz or xz, in any case and either order.",
            "type": "string",
            "pattern": "^([XxYy][XxYy]|[YyZz][YyZz]|[XxZz][XxZz])$"
        })
    }
}

/// The plane a 3D constraint is held to (#10616): an origin plane (`xy`, `yz` or `xz`), a
/// construction plane's name, or `{face: [x,y,z], body?}`, the planar model face through that
/// point. The handler resolves it; a name that is no plane is its to refuse.
#[derive(Clone, Debug)]
pub struct PlaneTarget(pub Value);

impl<'de> Deserialize<'de> for PlaneTarget {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let ok = match &v {
            Value::String(name) => !name.is_empty(),
            Value::Object(o) => {
                o.keys().all(|k| k == "face" || k == "body")
                    && o.get("face")
                        .and_then(Value::as_array)
                        .is_some_and(|a| a.len() == 3 && a.iter().all(|x| x.as_f64().is_some_and(f64::is_finite)))
                    && o.get("body").is_none_or(Value::is_string)
            }
            _ => false,
        };
        if ok { Ok(PlaneTarget(v)) } else { Err(D::Error::custom("must be xy, yz or xz, a construction plane's name, or {face: [x,y,z], body?}")) }
    }
}

impl JsonSchema for PlaneTarget {
    fn schema_name() -> Cow<'static, str> {
        "PlaneTarget".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "An origin plane (xy, yz or xz), a construction plane's name, or {face: [x,y,z], body?}: the planar model face through that point.",
            "oneOf": [
                {"type": "string", "minLength": 1},
                {
                    "type": "object",
                    "properties": {
                        "face": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
                        "body": {"type": "string"}
                    },
                    "required": ["face"],
                    "additionalProperties": false
                }
            ]
        })
    }
}

/// Hold 3D points on a plane.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct OnPlaneParams {
    /// A 3D point ref: `<curve>.start`, `.end`, `.through`, `.<n>`, or a 3D point's id.
    #[serde(default)]
    pub point: Option<String>,
    /// Several 3D point refs, each held on the plane.
    #[serde(default)]
    pub points: Option<Vec<String>>,
    /// The plane: an origin plane of the sketch's 3D space, a construction plane, or a planar
    /// model face.
    pub plane: PlaneTarget,
    /// The sketch (default: the one being edited).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "SketchRef")]
    pub sketch: Option<SketchRef>,
}

/// What `sketch.constraint.on_plane` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OnPlaneResult {
    /// The constraint ids, one per point (an existing one when the point already had it).
    pub constraints: Vec<String>,
    /// The sketch's solve: `{solved, dof}`.
    pub sketch: Value,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
