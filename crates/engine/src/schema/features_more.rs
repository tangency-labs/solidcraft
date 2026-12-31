//! Contracts for five commands in `cmd/features_more.rs` (#12655, #2829): Rib, Web, Remove,
//! Boundary Fill and Replace Face. Each adds a feature and returns `add_feature`'s reply, a
//! [`super::features::FeatureResult`].
//!
//! The handlers read their parameters from the raw JSON, so each key here reads as its handler
//! reads it and fails with the handler's message. Whether a sketch, a curve or a body exists, and
//! whether a value evaluates and fits the part, stay the handlers' to check. Where a handler
//! ignores a key of the wrong type (a `flip` that isn't true or false, an item of `cells` that
//! isn't a point, which Boundary Fill skips), the contract refuses it.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

use super::check::whole;
use super::config::NameList;
use super::hole::{blank_or_length, blank_or_length_schema};
use super::motion::require;
use super::types::{
    AngleExpr, AxisDir, CoilAxis, CoilEndCutParam, CoilHeightMeasureParam, CoilSectionParam, CoilSectionPositionParam, Direction3, DomeShapeParam,
    EmbossFacePoint, EmbossModeParam, FaceRef, FeatureCommon, GeoRefParam, IdOrName, LengthExpr, NumberExpr, OperationParam, PlaneParam, Point3,
    PointExpr3, ProfilesParam, RibDirectionParam, RibOperationParam, SketchRef, StringList, TouchingParam, feature_common, present,
};
use crate::params::{self, MAX_STRING_LIST};

/// The most curves a rib or web follows, and the most cells Boundary Fill fills, as
/// `cmd/features_more.rs` reads them.
const MAX_CURVES: usize = 1000;
const MAX_CELLS: usize = 1000;
/// The most tool bodies Boundary Fill takes.
const MAX_TOOLS: usize = 64;
/// The most faces Replace Face moves.
const MAX_FACES: usize = 1000;

/// A list of names read as `params::string_list` reads it (through [`NameList`], with its
/// messages), then held to `range` items with the handler's whole `message` for any other count.
/// `string_list` reads `null` as no names, so `null` gets that message too.
pub(super) fn names_in<'de, D: Deserializer<'de>>(d: D, range: std::ops::RangeInclusive<usize>, message: &str) -> Result<Option<NameList>, D::Error> {
    let v = Value::deserialize(d)?;
    let names = if v.is_null() { NameList::default() } else { NameList::deserialize(v).map_err(D::Error::custom)? };
    if range.contains(&names.0.len()) { Ok(Some(names)) } else { Err(D::Error::custom(whole(message))) }
}

/// A list of 1 to `max` names: one name as text, or a list.
pub(super) fn names_schema(description: &str, max: usize) -> Schema {
    json_schema!({
        "description": description,
        "anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}, "minItems": 1, "maxItems": max}]
    })
}

/// The refusal of a `curves` entry that is no curve id, edge or curve of a sketch, as the handler
/// gives it.
pub(crate) const RIB_CURVE_MESSAGE: &str = "each entry of `curves` must be a curve id, {edge: [x, y, z]} or {sketch, curve}";

/// Rib's and Web's `curves`: 1 to 1000 sketch curve ids, model edges and curves of any sketch.
#[derive(Debug)]
pub struct WallCurves(pub Vec<Value>);

fn rib_curves<'de, D: Deserializer<'de>>(d: D) -> Result<Option<WallCurves>, D::Error> {
    let v = Value::deserialize(d)?;
    if let Some(list) = v.as_array().filter(|list| list.iter().any(Value::is_object)) {
        if list.len() > MAX_CURVES {
            return Err(D::Error::custom(whole("`curves` must list 1…1000 curves")));
        }
        let curve = |entry: &Value| {
            entry.is_string()
                || matches!(entry.get("type").and_then(Value::as_str), Some("edge" | "sketch_curve"))
                || entry.get("edge").is_some()
                || entry.get("sketch").is_some() && entry.get("curve").is_some()
        };
        for entry in list {
            if !curve(entry) {
                return Err(D::Error::custom(whole(RIB_CURVE_MESSAGE)));
            }
            if entry.is_object() {
                GeoRefParam::deserialize(entry).map_err(D::Error::custom)?;
            }
        }
        return Ok(Some(WallCurves(list.clone())));
    }
    let names = names_in(v, 1..=MAX_CURVES, "`curves` must list 1…1000 sketch curve ids").map_err(D::Error::custom)?;
    Ok(names.map(|names| WallCurves(names.0.into_iter().map(Value::from).collect())))
}

fn rib_curves_schema(generator: &mut SchemaGenerator) -> Schema {
    let entry = json!({"anyOf": [{"type": "string"}, generator.subschema_for::<GeoRefParam>()]});
    json_schema!({
        "description": "The sketch's open curves, by id: 1 to 1000. With no sketch, model edges {\"edge\": [x, y, z]} and curves of any sketch, 3D ones included, {\"sketch\": <sketch>, \"curve\": <id>}: all in one plane, and for a rib joined end to end.",
        "anyOf": [{"type": "string"}, {"type": "array", "items": entry, "minItems": 1, "maxItems": MAX_CURVES}]
    })
}

fn curves_required(schema: &mut Schema) {
    require(schema, "curves");
}

/// A wall end can follow Extend ends (auto), stay at its sketch endpoint (sketch),
/// trim along the path (distance) or stop at the nearest support (support).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RibEndParam {
    Auto,
    Sketch,
    Distance,
    Support,
}

// Limit the wire format to a keyword. Serde also accepts objects for enum variants.
fn rib_end_mode<'de, D: Deserializer<'de>>(d: D) -> Result<Option<RibEndParam>, D::Error> {
    let keyword = String::deserialize(d)?;
    RibEndParam::deserialize(serde::de::value::StringDeserializer::<D::Error>::new(keyword)).map(Some)
}

/// A unitless vector, or a construction reference whose straightness is checked
/// against the current model when the feature evaluates.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum RibGrowthParam {
    Vector(Direction3),
    Reference(GeoRefParam),
}

pub(crate) const RIB_PULL_MESSAGE: &str = "`pull` must be X, Y, Z or a non-zero [x, y, z]";

/// Read an axis with the same error message for `pull` as the command.
pub(super) fn rib_pull<'de, D: Deserializer<'de>>(d: D) -> Result<Option<AxisDir>, D::Error> {
    Option::<Value>::deserialize(d)?
        .as_ref()
        .map(crate::cmd::axis_dir_form)
        .transpose()
        .map(|dir| dir.map(AxisDir))
        .map_err(|_| D::Error::custom(whole(RIB_PULL_MESSAGE)))
}

/// Add a rib or a web, thin walls from open sketch curves grown until they meet the part. A rib
/// (`solid.rib`) is one wall along a chain of curves, in order; a web (`solid.web`) is one wall
/// along each curve. It joins the part by default. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = curves_required)]
pub struct RibParams {
    #[serde(default, deserialize_with = "present")]
    pub operation: Option<RibOperationParam>,
    /// The sketch, by id or name. Default: the active sketch, else the last one.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "IdOrName")]
    pub sketch: Option<IdOrName>,
    // Optional in the type, required in the schema: left out, `null` or empty, the handler
    // refuses the call with its own message.
    #[serde(default, deserialize_with = "rib_curves")]
    #[schemars(schema_with = "rib_curves_schema")]
    pub curves: Option<WallCurves>,
    /// For walls along model edges or 3D curves: a plane or a flat face that the plane the walls grow
    /// in is parallel to. Curves along one line need it. Default: the plane the curves lie in.
    #[serde(default)]
    pub plane: Option<GeoRefParam>,
    /// The wall's thickness: across the sketch plane, or across the curves with `direction:
    /// normal`, or perpendicular to the wall with `direction: custom`.
    pub thickness: LengthExpr,
    /// How far the wall grows. Default: until it meets the part.
    #[serde(default)]
    pub depth: Option<LengthExpr>,
    /// Root fillet radius where the sides meet the part. Leave blank or set to zero for sharp roots.
    #[serde(default, deserialize_with = "blank_or_length")]
    #[schemars(schema_with = "blank_or_length_schema")]
    pub fillet: Option<LengthExpr>,
    /// Angle on each wall face. Positive narrows the wall along the pull. Default: zero.
    #[serde(default)]
    pub draft: Option<AngleExpr>,
    /// Draft pull direction (X, Y, Z or a vector). By default it points against the growth.
    #[serde(default, deserialize_with = "rib_pull")]
    #[schemars(with = "Option<AxisDir>")]
    pub pull: Option<AxisDir>,
    /// True: the wall grows to the other side of the curves. Default: false.
    #[serde(default)]
    pub flip: Option<bool>,
    #[serde(default)]
    pub direction: Option<RibDirectionParam>,
    /// Required for custom growth. A nonzero [x,y,z] vector, {axis: name},
    /// {edge: [x,y,z]} on a straight edge, or {sketch, curve} naming a line.
    /// A rib takes one straight line and a web takes one or more.
    #[serde(default)]
    #[schemars(with = "RibGrowthParam")]
    pub growth: Option<RibGrowthParam>,
    /// True: the curves' open ends run on in their own direction until they meet the part, so
    /// the wall reaches the face beyond them. Default: false.
    #[serde(default)]
    pub extend: Option<bool>,
    /// Start of the chain (each Web curve). Default: auto.
    #[serde(default, deserialize_with = "rib_end_mode")]
    #[schemars(with = "RibEndParam")]
    pub start_mode: Option<RibEndParam>,
    /// Distance mode trims inward (negative extends). Support mode takes a nonnegative gap, default zero.
    #[serde(default, deserialize_with = "blank_or_length")]
    #[schemars(schema_with = "blank_or_length_schema")]
    pub start_offset: Option<LengthExpr>,
    /// End of the chain (each Web curve). Default: auto.
    #[serde(default, deserialize_with = "rib_end_mode")]
    #[schemars(with = "RibEndParam")]
    pub end_mode: Option<RibEndParam>,
    /// Distance mode trims inward (negative extends). Support mode takes a nonnegative gap, default zero.
    #[serde(default, deserialize_with = "blank_or_length")]
    #[schemars(schema_with = "blank_or_length_schema")]
    pub end_offset: Option<LengthExpr>,
    /// Default true: across the plane, the wall's side along its curves follows them exactly,
    /// one face per spline or ellipse (and the far side too with a depth the part does not cut
    /// short). False: both sides follow samples of the curves, as ribs saved before it keep.
    #[serde(default)]
    pub whole_curves: Option<bool>,
    /// True: the wall grows to both sides of the curves (with `direction: normal`, to both sides
    /// of the sketch plane), each to the next face or `depth`. Default: false, one side.
    #[serde(default)]
    pub symmetric: Option<bool>,
    /// Default true: with `direction: normal`, a mirrored or patterned copy of a one-sided wall
    /// grows to the side of the sketch the wall itself took. False: each copy decides again, as
    /// ribs saved before it keep.
    #[serde(default)]
    pub copies_keep_side: Option<bool>,
    /// What the join makes of pieces that share no face. Default: separate.
    #[serde(default)]
    pub touching: Option<TouchingParam>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Replace Face's `faces`, read as the handler reads them, with its messages.
#[derive(Debug)]
pub struct ReplaceFaces(pub Vec<Value>);

impl<'de> Deserialize<'de> for ReplaceFaces {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let items = v.as_array().ok_or_else(|| D::Error::custom(whole("`faces` must list points [x, y, z] or face names")))?;
        if items.is_empty() || items.len() > MAX_FACES {
            return Err(D::Error::custom(whole("`faces` must list 1…1000 points")));
        }
        for item in items {
            crate::cmd::face_ref_form(item).map_err(|why| D::Error::custom(whole(why)))?;
        }
        Ok(ReplaceFaces(items.clone()))
    }
}

impl JsonSchema for ReplaceFaces {
    fn schema_name() -> Cow<'static, str> {
        "ReplaceFaces".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let face = generator.subschema_for::<FaceRef>();
        json_schema!({
            "description": "The planar faces to move: 1 to 1000.",
            "type": "array",
            "items": face,
            "minItems": 1,
            "maxItems": MAX_FACES
        })
    }
}

fn faces_and_target(schema: &mut Schema) {
    require(schema, "faces");
    schema.insert("anyOf".into(), json!([{"required": ["target"]}, {"required": ["target_face"]}]));
}

/// Move planar faces onto a plane, or onto the plane of a parallel planar face. `target_face` is
/// read before `target`. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = faces_and_target)]
pub struct ReplaceFaceParams {
    // Optional in the type, required in the schema: left out, the handler refuses the call with
    // its own message.
    #[serde(default)]
    pub faces: Option<ReplaceFaces>,
    /// The plane to move the faces onto.
    #[serde(default)]
    pub target: Option<PlaneParam>,
    /// A point on a planar face, whose plane the faces move onto.
    #[serde(default)]
    pub target_face: Option<Point3>,
    /// The body the faces are on. Default: found from the faces.
    #[serde(default)]
    pub body: Option<String>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Remove's `bodies`: 1 to 10 000 names.
fn remove_bodies<'de, D: Deserializer<'de>>(d: D) -> Result<Option<NameList>, D::Error> {
    names_in(d, 1..=MAX_STRING_LIST, "`bodies` must list bodies")
}

fn remove_bodies_schema(_: &mut SchemaGenerator) -> Schema {
    names_schema("The bodies, by name: one, or a list of 1 to 10 000.", MAX_STRING_LIST)
}

fn bodies_required(schema: &mut Schema) {
    schema.insert("anyOf".into(), json!([{"required": ["bodies"]}, {"required": ["body_features"]}]));
}

/// Remove bodies from the design, from this point in the timeline on. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = bodies_required)]
pub struct RemoveParams {
    // Required in the schema (`bodies_required`), optional in the type, as Rib's `curves`.
    #[serde(default, deserialize_with = "remove_bodies")]
    #[schemars(schema_with = "remove_bodies_schema")]
    pub bodies: Option<NameList>,
    /// Upstream features whose live created bodies are removed.
    #[serde(default)]
    pub body_features: Option<super::types::FeatureRefList<true>>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// The handler's messages for Boundary Fill's `tools` and `cells`.
const TOOLS_MESSAGE: &str = "`tools` must list 1…64 bodies";
const CELLS_MESSAGE: &str = "`cells` must list 1…1000 points [x, y, z], one inside each cell";

/// Boundary Fill's `tools`: 1 to 64 body names.
fn fill_tools<'de, D: Deserializer<'de>>(d: D) -> Result<Option<NameList>, D::Error> {
    names_in(d, 1..=MAX_TOOLS, TOOLS_MESSAGE)
}

/// Boundary Fill's `planes`: up to 64 plane names (the handler checks that each is one).
fn fill_planes<'de, D: Deserializer<'de>>(d: D) -> Result<Option<NameList>, D::Error> {
    names_in(d, 0..=MAX_TOOLS, "`planes` must list at most 64 plane names")
}

fn fill_planes_schema(_: &mut SchemaGenerator) -> Schema {
    // Unlike the tools, no planes at all is allowed: the handler reads `[]` as none.
    json_schema!({
        "description": "Planes that also bound the cells, by name: an origin plane (XY, XZ, YZ) or a construction plane. A plane cuts space like an infinite plane, so it can close an open end of a tool body; a cell lies on the side of each plane its point is on. Up to 64 with the tools.",
        "anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}, "minItems": 0, "maxItems": MAX_TOOLS}]
    })
}

fn fill_tools_schema(_: &mut SchemaGenerator) -> Schema {
    names_schema("The tool bodies whose surfaces bound the cells, by name: 1 to 64.", MAX_TOOLS)
}

/// Boundary Fill's `cells`: 1 to 1000 points, each inside one cell to fill. The handler skips an
/// item that isn't a point and refuses the call only when none is left; the contract refuses
/// any such item.
#[derive(Clone, Debug, PartialEq)]
pub struct FillCells(pub Vec<Value>);

impl<'de> Deserialize<'de> for FillCells {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::Array(points) if (1..=MAX_CELLS).contains(&points.len()) && points.iter().all(|p| params::vec3(p).is_some()) => {
                Ok(FillCells(points))
            }
            _ => Err(D::Error::custom(whole(CELLS_MESSAGE))),
        }
    }
}

impl JsonSchema for FillCells {
    fn schema_name() -> Cow<'static, str> {
        "FillCells".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A point inside each cell to fill, 1 to 1000. A cell is a region inside some of the tools and outside the rest.",
            "type": "array",
            "items": generator.subschema_for::<Point3>(),
            "minItems": 1,
            "maxItems": MAX_CELLS
        })
    }
}

fn tools_and_cells_required(schema: &mut Schema) {
    require(schema, "cells");
    schema.insert("anyOf".into(), json!([{"required": ["tools"]}, {"required": ["tool_features"]}]));
}

/// Add a solid made of the cells that tool bodies enclose, each picked by a point inside it, and
/// combine it with the design's bodies. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = tools_and_cells_required)]
pub struct BoundaryFillParams {
    // Required in the schema (`tools_and_cells_required`), optional in the type: left out, the
    // handler refuses the call with its own message, which the contract gives `null` and an
    // empty list (`present`: a `null` goes to `FillCells`, which refuses it).
    #[serde(default, deserialize_with = "fill_tools")]
    #[schemars(schema_with = "fill_tools_schema")]
    pub tools: Option<NameList>,
    /// Upstream features whose live created bodies are used as tool bodies.
    #[serde(default)]
    pub tool_features: Option<super::types::FeatureRefList<true>>,
    #[serde(default, deserialize_with = "fill_planes")]
    #[schemars(schema_with = "fill_planes_schema")]
    pub planes: Option<NameList>,
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "FillCells")]
    pub cells: Option<FillCells>,
    /// How the filled solid combines with the design's bodies. Default: new.
    #[serde(default)]
    pub operation: Option<OperationParam>,
    /// True: as `operation: new_component`. False, in `timeline.redefine`: take the feature out
    /// of the component it started.
    #[serde(default)]
    pub new_component: Option<bool>,
    /// With `new_component`: the component's name. Default: `Component1`, `Component2`…
    #[serde(default)]
    pub component_name: Option<String>,
    /// True: the tool bodies are removed once the cells are filled. Default: false.
    #[serde(default)]
    pub remove_tools: Option<bool>,
    /// What a join makes of pieces that share no face. Default: separate.
    #[serde(default)]
    pub touching: Option<TouchingParam>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Add a coil: a section swept along a helix. Give two of `revolutions` (or `turns`), `height` and
/// `pitch`. The section is either made from `diameter` and `section_size`, or taken from `sketch`.
/// One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct CoilParams {
    /// The helix's diameter, greater than zero. Refused with `sketch`. Without `sketch` it is
    /// required unless `axis` is a circular edge, a cylinder face or a flat end face with a round
    /// outline, whose diameter the coil then takes and follows.
    #[serde(default)]
    pub diameter: Option<LengthExpr>,
    /// The number of turns, greater than zero; it may be fractional.
    #[serde(default)]
    pub revolutions: Option<NumberExpr>,
    /// The number of turns, when `revolutions` is not given.
    #[serde(default)]
    pub turns: Option<NumberExpr>,
    /// The height of the helix along `axis`. Not used when `revolutions` (or `turns`) and `pitch`
    /// are both given.
    #[serde(default)]
    pub height: Option<LengthExpr>,
    /// What `height` measures: the helix's centre line (the default) or the coil overall, end to
    /// end, where the section reaches past the centre line at both ends. With `overall`, the
    /// command works out the centre-line height that gives it. Needs `height`, refused with
    /// `sketch`; with square ends it needs `pitch` too.
    #[serde(default)]
    pub height_measure: Option<CoilHeightMeasureParam>,
    /// The distance along `axis` between one turn and the next.
    #[serde(default)]
    pub pitch: Option<LengthExpr>,
    /// The section's diameter when circular, or its side when square or triangular, greater than zero. The
    /// section must stay clear of the coil's axis. Required without `sketch`; refused with it.
    #[serde(default)]
    pub section_size: Option<LengthExpr>,
    /// Refused with `sketch`.
    #[serde(default)]
    pub section: Option<CoilSectionParam>,
    /// Refused with `sketch`.
    #[serde(default)]
    pub section_position: Option<CoilSectionPositionParam>,
    /// A point on the helix's axis, where it starts. Default: the origin.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PointExpr3")]
    pub base: Option<PointExpr3>,
    /// The direction the helix climbs: X, Y, Z or `[x, y, z]`, each a number or an expression
    /// with no unit (`["0", "-sin(t)", "-cos(t)"]`), which the coil follows as the parameters
    /// change (a parameter added as a plain number is a length: divide it by its unit,
    /// `"n / 1 mm"`); or an axis reference in the same forms as Revolve. Default: Z.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "CoilAxis")]
    pub axis: Option<CoilAxis>,
    /// Climb in the opposite direction along the axis, independently of `clockwise`. Default: false.
    #[serde(default, deserialize_with = "super::features::reversed_flag", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub reversed: Option<bool>,
    /// Where around the axis the section starts. Default: 0. Refused with `sketch`.
    #[serde(default)]
    pub start_angle: Option<AngleExpr>,
    /// Turn clockwise about the selected axis without changing axial propagation. Default: false.
    #[serde(default)]
    pub clockwise: Option<bool>,
    /// Where the wire ends: in a plane through the axis (axial, the default) or square to the
    /// wire. Refused with `sketch`.
    #[serde(default)]
    pub end_cut: Option<CoilEndCutParam>,
    /// A sketch whose profile is the section. Its plane is the section plane, so its placement
    /// sets the radius and the start phase.
    #[serde(default)]
    pub sketch: Option<SketchRef>,
    /// Which profile of `sketch` to sweep: exactly one closed profile without holes must result.
    /// Default: all of them. Needs `sketch`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ProfilesParam")]
    pub profiles: Option<ProfilesParam>,
    /// How the coil combines with existing bodies. Default: new.
    #[serde(default)]
    pub operation: Option<OperationParam>,
    /// A cut only: each body the cut takes material from also gives a new body of that
    /// material, the first named `body_name` where the command takes one. Default: false.
    #[serde(default)]
    pub keep_removed: Option<bool>,
    /// True: as `operation: new_component`. False, in `timeline.redefine`: take the feature out
    /// of the component it started.
    #[serde(default)]
    pub new_component: Option<bool>,
    /// With `new_component`: the component's name. Default: `Component1`, `Component2`…
    #[serde(default)]
    pub component_name: Option<String>,
    /// The bodies a join, cut or intersect works on. Default: every body in the active component.
    /// Ignored when `participants` lists bodies.
    #[serde(default)]
    pub targets: Option<StringList>,
    /// Upstream features whose live created bodies take part in a join, cut or intersect.
    #[serde(default)]
    pub target_features: Option<super::types::FeatureRefList>,
    /// True with no `targets`: a Join, Cut or Intersect takes every body it touches each time
    /// the model rebuilds, hidden or not, without a default of its own: the window's All.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub all_bodies_touched: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Raise a sketch's profiles from a face of the part, or sink them into it. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct EmbossParams {
    /// The sketch, by id or name. Default: the active sketch, else the last one.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "IdOrName")]
    pub sketch: Option<IdOrName>,
    /// Which profiles of the sketch to use. Default: all of them.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ProfilesParam")]
    pub profiles: Option<ProfilesParam>,
    /// How far the profiles are raised or sunk.
    pub depth: LengthExpr,
    #[serde(default)]
    pub mode: Option<EmbossModeParam>,
    /// The bodies to emboss, by name. With `face`, only these are searched for it.
    #[serde(default)]
    pub targets: Option<NameList>,
    /// Upstream features whose live created bodies are embossed or debossed.
    #[serde(default)]
    pub target_features: Option<super::types::FeatureRefList>,
    /// A world point on the face to emboss: planar, a cylinder wall (either side) or another curved face. A point on
    /// a ring of faces tangent to each other (a side of flats and rounds) stands for the ring: when the profiles lie
    /// on another face of it, that face is taken. Default: inferred when exactly one supported tangent cylinder
    /// matches the selected profiles.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "EmbossFacePoint")]
    pub face: Option<EmbossFacePoint>,
    /// A shift of the profiles along the sketch's x before they are laid on the face. The sketch
    /// is not changed. Default: none.
    #[serde(default)]
    pub offset_x: Option<LengthExpr>,
    /// A shift of the profiles along the sketch's y. Default: none.
    #[serde(default)]
    pub offset_y: Option<LengthExpr>,
    /// A turn of the profiles, counter-clockwise in the sketch, about the middle of their bounds.
    /// The offsets are not turned with them. Default: none.
    #[serde(default)]
    pub angle: Option<AngleExpr>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Raise a planar face of a body into a dome along its outward normal. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DomeParams {
    /// The face: a point [x, y, z] on it, or a face name from `model.faces`.
    pub face: FaceRef,
    /// How far the dome rises from the face, along its outward normal.
    pub height: LengthExpr,
    /// The dome's meridian. Default: elliptical.
    #[serde(default)]
    pub shape: Option<DomeShapeParam>,
    /// Cut the dome into the body instead. Not supported yet: refused. Default: false.
    #[serde(default)]
    pub reverse: Option<bool>,
    /// The body the face is on. Default: found from the face.
    #[serde(default)]
    pub body: Option<String>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}
