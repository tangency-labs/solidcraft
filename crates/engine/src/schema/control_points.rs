//! Contract for Move Control Points (`surface.move_control_points`) in `cmd/control_points.rs`
//! (#26034, step 3). It replies with the plain feature reply, [`super::features::FeatureResult`].
//!
//! The handler reads its parameters from the raw JSON as this contract reads them. Whether the
//! body exists, the point lies on one of its B-spline faces, the picks fit that face's net and
//! the offset's expressions evaluate are the handler's to check.

use schemars::JsonSchema;
use serde::Deserialize;

use super::types::{FeatureCommon, LengthExpr, Point3, feature_common};

/// Move control points of one B-spline face of a body, as a timeline feature: the picked points
/// (single points, whole rows or columns, or a rectangular region of the net, by index) move by
/// `offset`, and with a `falloff` the points around them by a weight that falls with their index
/// distance. Points tied to a moved one (a closed surface's seam, a pole) move with it, and the
/// edges and neighbouring faces a moved boundary row touches follow it. One undo step; the body
/// keeps its name and its faces their names.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MoveControlPointsParams {
    /// The body, by name.
    pub body: String,
    /// A point on the face, in the body's own frame. The face must lie on a B-spline surface of
    /// its own, untrimmed, with clamped knots (`model.control_net` says whether it is editable).
    pub face: Point3,
    pub points: ControlPointPicksParam,
    /// How far the picked points move along x, y and z, in the body's own frame.
    pub offset: [LengthExpr; 3],
    #[serde(default)]
    pub falloff: Option<FalloffParam>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Which control points move, by index into the net `model.control_net` reads: `u` is a point's
/// index along u (its row in `control_points`), `v` along v (its place in the row), each from 0.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ControlPointPicksParam {
    /// These points, each `[u, v]`.
    Points { points: Vec<[u32; 2]> },
    /// Every point of these rows (u indices).
    Rows { rows: Vec<u32> },
    /// Every point of these columns (v indices).
    Columns { columns: Vec<u32> },
    /// Every point from `u[0]` to `u[1]` and from `v[0]` to `v[1]`, both ends included.
    Region { u: [u32; 2], v: [u32; 2] },
}

/// A soft selection: the points within `radius` index steps of the picked ones move too, by a
/// weight that falls from 1 to 0 by `shape`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FalloffParam {
    /// The most index steps from a picked point that a point moves at (0 to 4096; 0 moves the
    /// picks alone).
    pub radius: u32,
    /// Default: smooth.
    #[serde(default)]
    pub shape: Option<FalloffShapeParam>,
}

/// How a falloff's weight falls: straight down (`linear`), or flat at the picks and at the
/// radius's edge (`smooth`).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FalloffShapeParam {
    Linear,
    Smooth,
}
