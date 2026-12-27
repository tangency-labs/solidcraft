//! Contract for `solid.vertex_chamfer` (`cmd/vertex_chamfer.rs`).
use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::types::{FeatureCommon, LengthExpr, Point3, feature_common};

/// What `solid.vertex_chamfer` says about `vertices` that are not 1 to 1000 points.
pub(crate) const VERTICES_MESSAGE: &str = "`vertices` must be a list of 1…1000 points [x, y, z]";

/// The `vertices` of `solid.vertex_chamfer`: 1 to 1000 points, each at a vertex.
#[derive(Clone, Debug, PartialEq)]
pub struct VertexPoints(pub Vec<Point3>);

impl<'de> Deserialize<'de> for VertexPoints {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let items = v.as_array().ok_or_else(|| D::Error::custom(super::check::whole(VERTICES_MESSAGE)))?;
        if items.is_empty() || items.len() > 1000 {
            return Err(D::Error::custom(super::check::whole(VERTICES_MESSAGE)));
        }
        items.iter().map(|item| Point3::deserialize(item).map_err(D::Error::custom)).collect::<Result<_, _>>().map(VertexPoints)
    }
}

impl JsonSchema for VertexPoints {
    fn schema_name() -> Cow<'static, str> {
        "VertexPoints".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let item = generator.subschema_for::<Point3>();
        json_schema!({"description": "A point at each vertex, 1 to 1000.", "type": "array", "items": item, "minItems": 1, "maxItems": 1000})
    }
}

/// Cut off corners of a body (#24590): at each picked vertex, where three straight edges meet,
/// the plane through the points `distance` along the edges from the vertex takes the corner
/// away, leaving one planar triangle. `distance2` and `distance3` make the distances differ.
#[derive(Debug, solidcraft_derive::DeserializePath, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct VertexChamferParams {
    /// The vertices whose corners to cut off: a point at each. The corners are kept as points,
    /// not as the edges that meet there: when a change of size moves a corner, pick it again.
    pub vertices: VertexPoints,
    /// How far along each edge from the vertex the cut passes: along the edge leaving the vertex
    /// most along X when `distance2` or `distance3` is given. More than 0 and shorter than the
    /// edge.
    pub distance: LengthExpr,
    /// The distance along the one of the other two edges most along Y. Default: `distance`.
    #[serde(default)]
    pub distance2: Option<LengthExpr>,
    /// The distance along the last edge. Default: `distance`.
    #[serde(default)]
    pub distance3: Option<LengthExpr>,
    /// The body the vertices are on. Default: the one nearest the first point.
    #[serde(default)]
    pub body: Option<String>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}
