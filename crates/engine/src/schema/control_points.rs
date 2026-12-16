//! Contract for Move Control Points (`surface.move_control_points`) in `cmd/control_points.rs`
//! (#26034, step 3). It replies with the plain feature reply, [`super::features::FeatureResult`].
//!
//! The face is read as `model.control_net` reads it ([`NetFace`]: a point on it, its name or its
//! index), and the handler reads every parameter with this contract's own types, so a key fails
//! with one message either way. Whether the body exists, the face has an editable net, the picks
//! fit it and the offset's expressions evaluate are the handler's to check.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::control_net::{NetFace, body, body_schema};
use super::features::FeatureResult;
use super::types::{FeatureCommon, LengthExpr, feature_common};

/// Move control points of one B-spline face of a body, as a timeline feature: the picked points
/// (single points, whole rows or columns, or a rectangular region of the net, by index) move by
/// `offset`, and with a `falloff` the points around them by a weight that falls with their index
/// distance. Points tied to a moved one (a closed surface's seam, a pole) move with it, and the
/// edges and neighbouring faces a moved boundary row touches follow it. One undo step; the body
/// keeps its name and its faces their names.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MoveControlPointsParams {
    /// The body (needed with `{"index": k}`; else it narrows a point or a name to its faces).
    #[serde(default, deserialize_with = "body")]
    #[schemars(schema_with = "body_schema")]
    pub body: Option<String>,
    /// The face, as `model.control_net` takes it: a point [x,y,z] on it (where it is shown),
    /// `{"name": face name}` (`model.faces`) or `{"index": k}`. It must lie on a B-spline surface
    /// of its own, untrimmed, with clamped knots (`model.control_net`'s `editable`).
    pub face: NetFace,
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
#[derive(Clone, Debug, Deserialize, JsonSchema)]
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
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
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
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FalloffShapeParam {
    Linear,
    Smooth,
}

/// What Move Control Points did: the feature's result, the face, and what moved.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MoveControlPointsResult {
    #[serde(flatten)]
    pub feature: FeatureResult,
    /// The body, by its name in the model.
    pub body: String,
    /// The face's index in the body (the same before and after).
    pub face: usize,
    /// The face's persistent name (`model.faces`), when it has one.
    pub face_name: Option<String>,
    /// How many of the face's control points moved (points tied to a moved one count).
    pub moved_points: usize,
    /// The farthest any control point moved, in mm.
    pub largest_move_mm: f64,
    /// Every face of the body the move changed, ascending: the moved face, and a neighbour whose
    /// edge followed a moved boundary row. The others are as they were.
    pub changed_faces: Vec<usize>,
}
