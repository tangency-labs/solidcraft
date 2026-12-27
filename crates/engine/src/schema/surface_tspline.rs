//! Contracts for the T-spline Surface commands in `cmd/surface_tspline.rs` (#446):
//! `surface.tspline` makes one and returns `add_feature`'s reply, a
//! [`super::features::FeatureResult`]; `surface.tspline.move_points`, `surface.tspline.split` and
//! `surface.tspline.merge`
//! change one in place and return a [`TsplineEdited`].

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use solidcraft_doc::tspline_surface::{MAX_PICKS, MAX_POINTS};

use super::types::{FeatureCommon, IdOrName, Move3, PlaneParam, Point3, feature_common};

/// A new T-spline Surface: a flat grid of control points on a plane.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct TsplineParams {
    /// The plane the grid lies on (default XY): an origin plane, a construction plane, or
    /// `{origin, x_dir, y_dir}` / `{origin, normal}`.
    #[serde(default)]
    pub plane: Option<PlaneParam>,
    /// The grid's width along the plane's x direction and height along its y direction, in mm,
    /// each more than 0.
    pub size: [f64; 2],
    /// The number of grid squares along x and y, each a whole number from 1 to 64 (default 4 × 4).
    #[serde(default)]
    pub spans: Option<[usize; 2]>,
    /// The surface's degree each way: 1 or 3 (default 3, a smooth cubic).
    #[serde(default)]
    pub degree: Option<usize>,
    /// Centre the grid on the plane's origin (default true); false puts its corner there.
    #[serde(default)]
    pub centred: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Move control points of a T-spline Surface.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MovePointsParams {
    /// The T-spline Surface feature, by id or name.
    pub feature: IdOrName,
    /// The control points to move, each picked by a world point: the control point nearest it.
    #[schemars(length(min = 1, max = MAX_POINTS))]
    pub points: Vec<Point3>,
    /// The move for every picked point, `[dx, dy, dz]` in mm (give this or `to`).
    #[serde(default)]
    pub by: Option<Move3>,
    /// Where each picked point goes, one world point per pick, in mm (give this or `by`).
    #[serde(default)]
    #[schemars(length(min = 1, max = MAX_POINTS))]
    pub to: Option<Vec<Point3>>,
}

/// Grid squares of a T-spline Surface to split, or to merge.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SquaresParams {
    /// The T-spline Surface feature, by id or name.
    pub feature: IdOrName,
    /// The grid squares, each named by a parameter point `[s, t]` inside it. Grid line `k` of a new
    /// grid has knot value `k`, so square `(i, j)` holds `[i + 0.5, j + 0.5]`.
    #[schemars(length(min = 1, max = MAX_PICKS))]
    pub squares: Vec<[f64; 2]>,
}

/// Read the control net of a T-spline Surface.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct NetParams {
    /// The T-spline Surface feature, by id or name.
    pub feature: IdOrName,
}

/// A grid square of the cage.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineSquare {
    /// The parameter point at its middle, `[s, t]`: what `surface.tspline.split` and `merge` take.
    pub at: [f64; 2],
    /// The surface's point there, in world coordinates (mm).
    pub point: [f64; 3],
    /// Its outline, as indices into the net's `points` in order round it.
    pub outline: Vec<usize>,
}

/// A T-spline Surface's control net, in world coordinates.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineNet {
    /// The feature's id.
    pub feature: u64,
    /// The degrees along s and t.
    pub degree: [usize; 2],
    /// The control points (mm), in the order the saved feature keeps them.
    pub points: Vec<[f64; 3]>,
    /// The indices of the frame points: hidden control points beyond the cage's edge, which
    /// follow the edge points as their mirror images. Picks never take them.
    pub frame: Vec<usize>,
    /// The cage's lines, as pairs of indices into `points`.
    pub lines: Vec<[usize; 2]>,
    /// The grid squares of the cage.
    pub squares: Vec<TsplineSquare>,
}

/// What a T-spline edit did.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineEdited {
    /// The edited feature's id.
    pub feature: u64,
    /// The edited feature's name.
    pub edited: String,
    /// The control points the surface has now.
    pub points: usize,
    /// The grid lines it has now along s and t.
    pub lines: [usize; 2],
}
