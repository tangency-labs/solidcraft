//! Contract for `solid.move_edge` (`cmd/move_edge.rs`).
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};

use super::types::{EdgeRef, FeatureCommon, PointExpr3, feature_common};

/// What `solid.move_edge` says about more or fewer edges than one.
pub(crate) const ONE_EDGE_MESSAGE: &str = "`edges` must hold one edge";

/// The one edge of `solid.move_edge`, in a list as the other edge tools take theirs.
#[derive(Clone, Debug, PartialEq)]
pub struct OneEdge(pub EdgeRef);

impl<'de> Deserialize<'de> for OneEdge {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut edges = <Vec<EdgeRef>>::deserialize(d)?;
        match (edges.pop(), edges.is_empty()) {
            (Some(edge), true) => Ok(OneEdge(edge)),
            _ => Err(D::Error::custom(super::check::whole(ONE_EDGE_MESSAGE))),
        }
    }
}

impl JsonSchema for OneEdge {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "OneEdge".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let item = generator.subschema_for::<EdgeRef>();
        json_schema!({"description": "One edge, in a list.", "type": "array", "items": item, "minItems": 1, "maxItems": 1})
    }
}

/// Move one straight edge between two flat faces, parallel to itself (#15551). A face whose plane
/// the move leaves tilts about its furthest edge parallel to the moved one; the faces beside it are
/// extended or trimmed.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MoveEdgeParams {
    /// The edge: a point on it, or its body and index.
    pub edges: OneEdge,
    /// How far the edge goes along world X, Y and Z. The part along the edge changes nothing.
    pub translate: PointExpr3,
    /// The body the edge is on. Default: the body the pick lies on.
    #[serde(default)]
    pub body: Option<String>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}
