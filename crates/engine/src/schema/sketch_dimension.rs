//! Contract and result type for the command in `cmd/sketch.rs`: `sketch.dimension`.
//!
//! The handler reads its parameters from the raw JSON, so each key here reads as the handler reads
//! it and fails with the handler's message. What only the design can tell (a sketch, curve or point
//! that exists, a model edge that projects to something, a name that is free, whether the
//! combination of entities can be dimensioned) stays the handler's to check. `entities` is
//! optional in the type, so the handler keeps its own message when it is left out, and required in
//! the schema.
//!
//! The handler reads some keys only in some cases, and so does the contract: a driven dimension
//! (`driven: true`) measures and has no value, so its `value` (apart from a definition, which
//! the handler refuses by itself), `scale_sketch`, `scale_about_origin` and `if_redundant` are not
//! read and not checked.
//! `if_redundant` is read only once the dimension turns out to be determined by the sketch.
//!
//! The handler reads a few keys more leniently than a type can (a `type` that is not text counts
//! as `auto`, a `driven` that is not true or false as false): the type refuses them, which is what
//! warn reports and strict refuses. A call with several problems may get a different one first in
//! strict than with the check off (the check goes key by key, the handler in its own order).

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use super::check::whole;
use super::drawing_dimension::ToleranceParam;
use super::motion::require;
use super::sketch_ends::SketchTarget;
use super::types::{LengthExpr, Point2, Point3};
use crate::cmd::{MAX_PROJECTED_ENTITIES, model_ref};
use crate::params::json_brief;

/// One or two entities to dimension: a curve or point id (`l1`, `p3`, `l1.start`), `x` or `y` (a
/// sketch axis), `mid:<line id>` (a line's midpoint), or a model edge `{edge: [x, y, z], body?}`
/// or vertex `{vertex: [x, y, z], body?}`, which the handler projects into the sketch first, or in
/// a 3D sketch a planar model face `{face: [x, y, z], body?}`. One id may be given as text rather
/// than a list.
#[derive(Clone, Debug, PartialEq)]
pub struct DimensionEntities(pub Vec<Value>);

impl DimensionEntities {
    /// The entities `v` lists, or the handler's message. In the handler's order: a list of more
    /// than 1000 is refused before anything, then the entries that are not names, then the count.
    /// A model reference is left to the handler: it looks up the sketch before it reads the form
    /// of the reference, so a reference that is no form of one is its to refuse (with "no sketch
    /// is being edited" when there is no sketch, which only the session can tell).
    fn read(v: &Value) -> Result<DimensionEntities, String> {
        let list: Vec<Value> = match v {
            Value::String(_) => vec![v.clone()],
            Value::Array(list) => {
                if list.len() > MAX_PROJECTED_ENTITIES {
                    return Err(format!("`entities` may list at most {MAX_PROJECTED_ENTITIES} entities"));
                }
                // A planar model face, `{face: [x,y,z], body?}`, is a plane for a 3D dimension
                // (#10616), which the 3D handler reads first.
                if let Some((i, e)) = list.iter().enumerate().find(|(_, e)| !e.is_string() && !model_ref(e) && e.get("face").is_none()) {
                    return Err(format!("`entities` must list names; the entry {} is {}", i + 1, json_brief(e)));
                }
                list.clone()
            }
            other => return Err(format!("`entities` must be a list of names; it is {}", json_brief(other))),
        };
        if list.is_empty() || list.len() > 2 {
            return Err("`entities` must list one or two sketch entities".into());
        }
        Ok(DimensionEntities(list))
    }
}

impl JsonSchema for DimensionEntities {
    fn schema_name() -> Cow<'static, str> {
        "DimensionEntities".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        let model = |key: &str| {
            serde_json::json!({
                "type": "object",
                "properties": {key: point, "body": {"type": "string", "description": "The body's name. Default: any body. Text only; anything else is read as left out."}},
                "required": [key]
            })
        };
        let one = serde_json::json!({"anyOf": [{"type": "string"}, model("edge"), model("vertex"), model("face")]});
        json_schema!({
            "description": "One or two entities: a curve or point id (`l1`, `p3`, `l1.start`, `c1.center`), `x` or `y` (a sketch axis), `mid:<line id>` (a line's midpoint), or a model edge `{edge: [x, y, z], body?}` or vertex `{vertex: [x, y, z], body?}`, projected into the sketch first and measured there. In a 3D sketch, a 3D point or line and a plane: `xy`, `yz`, `xz`, a construction plane's name, or a planar model face `{face: [x, y, z], body?}`. One id may be given as text instead of a list.",
            "anyOf": [{"type": "string"}, {"type": "array", "items": one, "minItems": 1, "maxItems": 2}]
        })
    }
}

/// The circles and arcs `far` names, each as `entities` writes it: an id, or a model edge
/// `{edge: [x, y, z], body?}`, which stands for its projection.
#[derive(Clone, Debug, PartialEq)]
pub struct FarEntities(pub Vec<Value>);

impl FarEntities {
    /// The entries `v` lists, or the handler's message. Whether `entities` has each of them is the
    /// handler's to check.
    fn read(v: &Value) -> Result<FarEntities, String> {
        match v {
            Value::Array(list) if list.iter().all(|e| e.is_string() || model_ref(e)) => Ok(FarEntities(list.clone())),
            _ => Err(FAR_FORM.into()),
        }
    }
}

/// What `far` must be, in the handler's words.
pub(crate) const FAR_FORM: &str = "`far` must list the ids of circles or arcs among `entities`";

impl JsonSchema for FarEntities {
    fn schema_name() -> Cow<'static, str> {
        "FarEntities".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let edge = serde_json::json!({
            "type": "object",
            "properties": {"edge": generator.subschema_for::<Point3>(), "body": {"type": "string"}},
            "required": ["edge"]
        });
        json_schema!({"type": "array", "items": {"anyOf": [{"type": "string"}, edge]}})
    }
}

/// Dimension one or two sketch entities: a length, distance, radius, diameter, angle or ellipse
/// half-axis, driving the sketch (it adds a parameter) or only measuring (`driven: true`). The
/// kind follows from the entities, `type` and where `text_at` is. One undo step.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = entities_required)]
pub struct SketchDimensionParams {
    // Optional in the type and required in the schema (`entities_required`): left out, the
    // handler refuses it with its own message, not the check's "is required".
    /// The entities to dimension, one or two.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "DimensionEntities")]
    pub entities: Option<DimensionEntities>,
    /// The sketch (default: the one being edited).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "SketchTarget")]
    pub sketch: Option<SketchTarget>,
    /// What to measure, in any case: auto (the default: from the entities and where `text_at`
    /// is), distance (or aligned), horizontal (or distance_x), vertical (or distance_y), length,
    /// radius, diameter, major or minor (an ellipse's half-axis), angle, sweep (an arc's angle),
    /// arc_length (arclength), overall_length (a slot's overall length), offset. Other text is no
    /// known type: the entities' default measure (a length or a radius), with no choice by
    /// `text_at`.
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub kind: Option<String>,
    /// With type auto or distance: `aligned`, `horizontal` or `vertical` measures along that
    /// orientation regardless of `text_at`. Any other text is ignored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub orientation: Option<String>,
    /// The dimension's value: a number (in the design's units, or degrees for an angle) or an
    /// expression such as `"width / 2"` or `"50 mm"`; or `name = expression` (also `#name =
    /// expression`), which adds the user parameter `name` and dimensions with it (refused when the
    /// name is taken or reserved; the reply's `defined` names it). Default: what the geometry
    /// measures now. Not read for a driven dimension, which has no value (a definition is refused
    /// there).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "LengthExpr")]
    pub value: Option<LengthExpr>,
    /// Where the dimension's text goes, in sketch coordinates [x, y] (mm): with type auto it also
    /// chooses what is measured (horizontal or vertical distance, an angle's sector, an ellipse's
    /// half-axis).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Point2")]
    pub text_at: Option<Point2>,
    /// Where the dimension's text goes in the form the dimension stores it, relative to the
    /// dimension (as the Dimension tool's automatic placement sends it): kept as given, so it
    /// holds when a first dimension scales the sketch. `text_at` still chooses what is measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Point2")]
    pub text_offset: Option<Point2>,
    /// True to place a driven (reference) dimension: it measures and does not constrain. With
    /// `name`, exposes its measured value as a read-only parameter (#14426). Default: false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub driven: Option<bool>,
    /// Optional read-only parameter name for a driven dimension (e.g. `"diag"`, #14426): exposes
    /// its measured value to downstream features, sketches and expressions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub name: Option<String>,
    /// When this is the sketch's first length dimension and nothing in the sketch fixes a size
    /// (no other driving length dimension, nothing fixed or projected), scale the whole sketch
    /// to the value instead of distorting it (the reply's `scaled` is the factor). A free
    /// drawing uses its own centre. A drawing tied to the origin scales about the origin.
    /// Default: false. Not read for a driven dimension.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub scale_sketch: Option<bool>,
    /// Scale about the sketch origin even when the drawing is free. Default: false. Not read
    /// for a driven dimension.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub scale_about_origin: Option<bool>,
    /// For an ellipse with type auto: `major` or `minor`, the half-axis an earlier placement
    /// chose, kept while `text_at` is near the boundary between them (any case; other text is
    /// ignored).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub previous_axis: Option<String>,
    /// For an ellipse with type auto: true gives the half-axis `text_at` picks, false the minor
    /// radius wherever `text_at` is. Default: true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub half_axes: Option<bool>,
    /// Entries of `entities` that are circles or arcs (ids, or a model's circular edge written as
    /// `entities` writes it) to measure to their far edge, the side that faces
    /// away from the other entity (#26202): from a line, the distance to the far edge; between
    /// two circles, the far edge of each one named (both: the overall extent); a slot's two caps
    /// both named: the slot's overall length. Default: none, the near edges.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FarEntities")]
    pub far: Option<FarEntities>,
    /// `driven` (any case): when the sketch already determines the dimension, place it as a
    /// driven (reference) dimension instead of refusing it; the reply then has `redundant` and
    /// `determined_by`. Any other text refuses it. Read only when the dimension turns out to be
    /// determined, and not for a driven dimension.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub if_redundant: Option<String>,
    /// The dimension's tolerance or ISO 286 fit code (RFC 0025): `{plus, minus}` deviations or
    /// `{upper, lower}` limits in the design's units (degrees for an angle), or `{fit: "H7"}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ToleranceParam")]
    pub tolerance: Option<ToleranceParam>,
}

fn entities_required(schema: &mut Schema) {
    require(schema, "entities");
}

/// `null` is a key left out, as the handler's readers read it.
fn given<'a>(o: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    o.get(key).filter(|v| !v.is_null())
}

/// A key's text, or its message.
fn text(o: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match given(o, key) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("`{key}` must be text")),
    }
}

/// A key's true or false, or its message (`message`, when the handler has its own).
fn flag(o: &Map<String, Value>, key: &str, message: Option<&str>) -> Result<Option<bool>, String> {
    match given(o, key) {
        None => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(message.map_or_else(|| format!("`{key}` must be true or false"), str::to_string)),
    }
}

/// A key read by a type's own `Deserialize`, which says what is wrong ("must be …").
fn typed<'a, T: Deserialize<'a>>(o: &'a Map<String, Value>, key: &str) -> Result<Option<T>, String> {
    match given(o, key) {
        None => Ok(None),
        Some(v) => T::deserialize(v).map(Some).map_err(|e| format!("`{key}` {e}")),
    }
}

impl SketchDimensionParams {
    /// The keys the handler reads, in its order and in the cases it reads them.
    fn read(o: &Map<String, Value>) -> Result<SketchDimensionParams, String> {
        let entities = given(o, "entities").map(DimensionEntities::read).transpose()?;
        // `entities: null` and a missing one are both "must list one or two sketch entities".
        let kind = text(o, "type")?;
        let orientation = text(o, "orientation")?;
        let text_at = typed::<Point2>(o, "text_at")?;
        let text_offset = typed::<Point2>(o, "text_offset")?;
        let driven = flag(o, "driven", None)?;
        let name = text(o, "name")?;
        let previous_axis = text(o, "previous_axis")?;
        let half_axes = flag(o, "half_axes", Some("`half_axes` must be true or false"))?;
        let far = given(o, "far").map(FarEntities::read).transpose()?;
        // The sketch is read after the entities; a model reference among them is left to the
        // handler, which looks the sketch up first (see `DimensionEntities::read`).
        let sketch = typed::<SketchTarget>(o, "sketch")?;
        let tolerance = typed::<ToleranceParam>(o, "tolerance")?;
        let (mut value, mut scale_sketch, mut scale_about_origin, mut if_redundant) = (None, None, None, None);
        // A driven dimension measures: it has no value to read, nothing to scale and nothing it
        // could be redundant with.
        if driven != Some(true) {
            value = typed::<LengthExpr>(o, "value")?;
            scale_sketch = flag(o, "scale_sketch", None)?;
            scale_about_origin = flag(o, "scale_about_origin", None)?;
            if_redundant = text(o, "if_redundant")?;
        }
        Ok(SketchDimensionParams {
            entities,
            sketch,
            kind,
            orientation,
            value,
            text_at,
            text_offset,
            driven,
            name,
            scale_sketch,
            scale_about_origin,
            previous_axis,
            half_axes,
            far,
            if_redundant,
            tolerance,
        })
    }
}

impl<'de> Deserialize<'de> for SketchDimensionParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let o = Map::<String, Value>::deserialize(d)?;
        SketchDimensionParams::read(&o).map_err(|why| D::Error::custom(whole(why)))
    }
}

/// What `sketch.dimension` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DimensionResult {
    /// For a 3D sketch's dimension (#10608): its constraint id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constraint: Option<String>,
    /// The parameter that holds the dimension's value (`d1`, or the name a `name = expression`
    /// value defined); null for a driven dimension, which has none.
    pub param: Option<String>,
    /// `true` for a driven (reference) dimension, as asked or placed instead of a redundant one.
    /// Absent for a driving one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub driven: Option<bool>,
    /// What the dimension is: `LinearDimension`, `RadialDimension`, `DiameterDimension`,
    /// `AngularDimension`, `ArcLengthDimension` or `LinearDiameterDimension`; for a 3D sketch's
    /// dimension (#10608), `length`, `distance`, `distance_x`, `distance_y`, `distance_z`,
    /// `angle` or `radius`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The parameter's expression, as the design stores it, in the design's units (a driving
    /// dimension only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expression: Option<String>,
    /// What the dimension measures on the solved sketch, in `unit`.
    pub measured: f64,
    /// `mm` for a length or `deg` for an angle.
    pub unit: String,
    /// The sketch's solve: `{solved, dof}`.
    pub sketch: Value,
    /// The factor the whole sketch was scaled by (`scale_sketch`), when it was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scaled: Option<f64>,
    /// For an ellipse: the half-axis the dimension measures, `major` or `minor`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub axis: Option<String>,
    /// The user parameter a `name = expression` value added.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub defined: Option<String>,
    /// `true` when the sketch already determined the dimension and `if_redundant` was `driven`:
    /// it was placed as a driven dimension.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redundant: Option<bool>,
    /// With `redundant`: the constraints that determine it, as "id (Name)".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub determined_by: Option<Vec<String>>,
    /// What the command added to its sketch, `{points, curves, constraints, dimensions}` (lists
    /// of ids): the session adds it to the reply of a sketch command, so the handler leaves it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<Value>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Set, change or clear a sketch dimension's tolerance, its role and its count (RFC 0025), without
/// typing its value again. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DimensionToleranceParams {
    /// The sketch (default: the one being edited).
    #[serde(default)]
    #[schemars(with = "SketchTarget")]
    pub sketch: Option<SketchTarget>,
    /// The dimension: its constraint id or its parameter name.
    pub dimension: String,
    /// `{plus, minus}` deviations or `{upper, lower}` limits in the design's units (degrees for an
    /// angle), `{fit: "H7"}`, or null to take the tolerance away. Left out: unchanged.
    #[serde(default, deserialize_with = "super::present")]
    #[schemars(with = "Option<ToleranceParam>")]
    pub tolerance: Option<Option<ToleranceParam>>,
    /// `normal`, `auxiliary` (shown in parentheses) or `exact` (basic, in a box); an auxiliary or
    /// exact dimension takes no tolerance. Left out: unchanged.
    #[serde(default)]
    pub role: Option<RoleParam>,
    /// How many like features it measures (`4×`), 2 to 10000, or null for one. Left out: unchanged.
    #[serde(default, deserialize_with = "super::present")]
    #[schemars(with = "Option<u32>", range(min = 2, max = 10000))]
    pub count: Option<Option<u32>>,
}

/// Show dimensions as normal or ordinate ones, all of them or none. The values stay. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DimensionStyleParams {
    /// The sketch (default: the one being edited).
    #[serde(default)]
    #[schemars(with = "SketchTarget")]
    pub sketch: Option<SketchTarget>,
    /// The dimensions: constraint ids or parameter names.
    #[schemars(length(min = 1))]
    pub dimensions: Vec<String>,
    /// `normal`, or `ordinate` for horizontal and vertical distances.
    pub style: DimensionStyleParam,
}

/// How a dimension is shown.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DimensionStyleParam {
    /// Extension lines, a dimension line with arrows and the value.
    Normal,
    /// The value at the end of one line from the measured point, no arrows.
    Ordinate,
}

/// What `sketch.dimension_style` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DimensionStyleResult {
    /// The dimensions' constraint ids, in the order asked.
    pub dimensions: Vec<String>,
    /// The style they have now.
    pub style: DimensionStyleParam,
    /// Whether anything changed.
    pub changed: bool,
}

/// A dimension's role.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RoleParam {
    Normal,
    Auxiliary,
    Exact,
}

impl RoleParam {
    /// The role it names, as a dimension saves it.
    pub fn role(self) -> solidcraft_sketch::DimensionRole {
        match self {
            RoleParam::Normal => solidcraft_sketch::DimensionRole::Normal,
            RoleParam::Auxiliary => solidcraft_sketch::DimensionRole::Auxiliary,
            RoleParam::Exact => solidcraft_sketch::DimensionRole::Exact,
        }
    }

    /// `role` as a reply names it.
    pub fn of(role: solidcraft_sketch::DimensionRole) -> RoleParam {
        match role {
            solidcraft_sketch::DimensionRole::Normal => RoleParam::Normal,
            solidcraft_sketch::DimensionRole::Auxiliary => RoleParam::Auxiliary,
            solidcraft_sketch::DimensionRole::Exact => RoleParam::Exact,
        }
    }
}

/// What `sketch.dimension_tolerance` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DimensionToleranceResult {
    /// The dimension's constraint id.
    pub dimension: String,
    /// The tolerance as saved: deviations and limits in mm, or radians for an angle; null for none.
    pub tolerance: Option<Value>,
    /// `normal`, `auxiliary` or `exact`.
    pub role: RoleParam,
    /// How many like features it measures; null for one.
    pub count: Option<u32>,
    /// Whether anything changed.
    pub changed: bool,
}
