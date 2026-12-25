//! Contract and reply of `surface.offset_curve` (`cmd/surface_offset_curve.rs`, #22414): a curve
//! at a distance from an edge of a face, or from a curve lying on it, measured along the face.
//!
//! Whether the face, the edge or the sketch curve exist, and whether the curve lies on the face,
//! are the handler's (and the design's) to check.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::check::whole;
use super::motion::require;
use super::sketch_project::LinkMade;
use super::types::Point3;
use crate::cmd::{RefForm, ref_form};

/// The handler's message for `from`.
pub(crate) const FROM_MESSAGE: &str =
    "`from` must be {edge: [x,y,z]} (an edge of the face) or {sketch, curve} (a curve of another sketch lying on the face)";

fn some<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

/// `surface.offset_curve`'s `from`: an edge `{edge: [x,y,z]}` or a sketch curve `{sketch, curve}`.
#[derive(Clone, Debug, PartialEq)]
pub struct OffsetFrom(pub Value);

impl<'de> Deserialize<'de> for OffsetFrom {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        match ref_form(&v) {
            Ok(RefForm::Edge { .. }) | Ok(RefForm::Sketch { curve: Some(_), .. }) => Ok(OffsetFrom(v)),
            _ => Err(D::Error::custom(whole(FROM_MESSAGE))),
        }
    }
}

impl JsonSchema for OffsetFrom {
    fn schema_name() -> Cow<'static, str> {
        "OffsetCurveFrom".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        json_schema!({
            "description": "What to offset: {edge: [x, y, z], body?} (the edge of the face nearest that point [x, y, z] in mm; refused when no edge of the face is near it) or {sketch: id or name, curve: id} (a curve or 3D curve of another sketch, earlier in the timeline than the active sketch, lying on the face).",
            "anyOf": [
                {"type": "object", "properties": {"edge": point, "body": {"type": "string", "description": "The body the edge belongs to, which must be the face's body: any other name is refused. Default: the face's body."}}, "required": ["edge"]},
                {"type": "object", "properties": {"sketch": {"type": ["string", "integer"]}, "curve": {"type": "string"}}, "required": ["sketch", "curve"]}
            ]
        })
    }
}

/// Add a curve to the active sketch at `distance` from an edge of a face, or from a curve lying on
/// the face, measured along the face (each point is that far along the straightest path on the
/// face that leaves the source square to it), as a linked 3D curve that follows the face and the
/// source. On a plane it is the ordinary offset; on a cylinder, cone or extrusion it is the offset
/// in the face unrolled flat, exactly. Across an edge where the face meets another face of its
/// body smoothly the offset runs on along that face, and from an edge the source runs on along
/// the edges continuing it tangentially round those faces (#34046); it stops at a crease, a
/// corner or the faces' outline. With `across_smooth_edges` false it stops at the edge of the face
/// picked. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = required)]
pub struct OffsetCurveParams {
    /// A point [x, y, z] in mm on the face: it picks the face (the body's face nearest it). From a
    /// sketch curve it also picks the side: the offset goes toward the side of the curve that the
    /// point is on, and a point on the curve itself is refused. The offset stays on that side when
    /// the curve moves past the point later. From an edge the point does not pick the side: the
    /// offset always goes into the face.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    pub face: Option<Point3>,
    /// The face's body, by name. Default: the body nearest the `face` point. A name no body has is
    /// read as left out, and so is anything that is not text.
    #[serde(default)]
    pub body: Option<String>,
    /// What to offset.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OffsetFrom")]
    pub from: Option<OffsetFrom>,
    /// How far along the face, in mm (more than 0).
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    pub distance: Option<f64>,
    /// How far (mm, more than 0) the fitted cubic B-spline may be from the true offset, measured
    /// between the points it is made through. Default: 0.01. A straight offset comes out exactly
    /// straight; a circular one is a spline within the tolerance.
    #[serde(default)]
    pub tolerance: Option<f64>,
    /// From a curve lying on the face: offset to the other side of it than the face point.
    /// Default: false. Refused from an edge, whose offset always goes into the face.
    #[serde(default)]
    pub flip: Option<bool>,
    /// Whether the offset runs on across smooth edges onto the faces joined to the one picked.
    /// False cuts it at the edge of the face picked, and offsets the picked edge alone. Default:
    /// true for a new offset; with `link`, what that offset has. An offset saved by a version
    /// before this option has false: it stays cut until this is given as true.
    #[serde(default)]
    pub across_smooth_edges: Option<bool>,
    /// The id of an offset curve's link in the active sketch: change that offset curve to these
    /// values (one undo step; the link and its 3D curves keep their ids) instead of adding one.
    /// With the same `face` point and the same sketch curve it also stays on the side it is on.
    #[serde(default)]
    pub link: Option<String>,
}

fn required(schema: &mut Schema) {
    require(schema, "face");
    require(schema, "from");
    require(schema, "distance");
    // Both lengths are more than 0, as the handler checks.
    if let Some(props) = schema.get_mut("properties").and_then(Value::as_object_mut) {
        for key in ["distance", "tolerance"] {
            if let Some(p) = props.get_mut(key).and_then(Value::as_object_mut) {
                p.insert("exclusiveMinimum".into(), Value::from(0.0));
            }
        }
    }
}

/// What `surface.offset_curve` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OffsetCurveResult {
    #[serde(flatten)]
    pub made: LinkMade,
    /// The largest distance (mm) found between the curve (a cubic B-spline through the exact
    /// offset points) and the true offset, measured between the points it was made through.
    pub deviation: f64,
    /// True when the face's boundary (with the faces joined to it smoothly, their outline) cut
    /// the offset short, false when the offset runs the source's whole length.
    pub clipped: bool,
    /// Where the offset stopped short, [x, y, z] in mm in the sketch's model space: from an edge,
    /// the ends of its tangent chain onto the faces joined smoothly (an edge with none to run on
    /// to: its own ends) where a crease, a corner or a branch stopped it; and the ends of the
    /// offset where its geodesics left the faces or their outline cut it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stopped_at: Vec<[f64; 3]>,
    /// Why the offset does not run on across a smooth edge where it would, when that failed rather
    /// than ended (a fold, too many faces, a fit past the tolerance): it stays on one face, is cut
    /// short there, or leaves a piece out. Each says the reason.
    /// Of an edit, last: the 3D curves the link had and has no longer, by their ids.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// What the command added to the sketch, as every sketch command reports it (the engine adds
    /// it): `{points, curves, constraints, dimensions}`, and `wires` when there are any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<Value>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
