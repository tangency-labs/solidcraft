//! Contracts for the commands in `cmd/construct.rs`: construction axes, points and planes built
//! from model geometry. Their reply is a [`super::features::FeatureResult`].
//!
//! Every reference is a [`GeoRefParam`]; its description says the forms, and each key's says
//! what the evaluation needs it to be (a plane, a line, a point…). A reference of the wrong kind
//! is refused when the feature is evaluated, which fails the command.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::types::{AngleExpr, ConstructionCommon, ExtremumPartParam, GeoRefParam, NumberExpr, PlaneCommon, Point3, feature_common, present};

/// Add a construction axis along the axis of a cylinder, cone or torus face, or of a circular
/// edge.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct AxisThroughCylinderParams {
    /// The face or circular edge whose axis it is. Any line works: a straight edge or sketch
    /// line, X, Y, Z or a construction axis gives itself.
    pub face: GeoRefParam,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: ConstructionCommon,
}

/// Add a construction axis square to a face, through a point.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct AxisNormalToFaceParams {
    /// The face: a plane, or a planar, cylindrical, conical, spherical or toroidal face.
    pub face: GeoRefParam,
    /// The point the axis goes through, square to the face where the face is nearest it: a
    /// vertex, a construction point, a sketch point, a fixed point, or the centre of a circular
    /// edge, a sketch circle or arc, or a spherical or toroidal face. Not on the axis of a round
    /// face.
    pub point: GeoRefParam,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: ConstructionCommon,
}

/// Add a construction axis where two planes meet.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct AxisTwoPlanesParams {
    /// The first plane or planar face.
    pub a: GeoRefParam,
    /// The second plane or planar face, not parallel to the first.
    pub b: GeoRefParam,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: ConstructionCommon,
}

/// Add a construction axis through two points, from `a` towards `b`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct AxisTwoPointsParams {
    /// The first point: a vertex, a construction point, a sketch point, a fixed point, or the
    /// centre of a circular edge, a sketch circle or arc, or a spherical or toroidal face.
    pub a: GeoRefParam,
    /// The second point, somewhere else.
    pub b: GeoRefParam,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: ConstructionCommon,
}

/// Add a construction axis along a straight edge or line.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct AxisEdgeParams {
    /// The line: a straight edge, a sketch line, X, Y, Z or a construction axis (a cylinder, cone
    /// or torus face gives its axis).
    pub edge: GeoRefParam,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: ConstructionCommon,
}

/// Add a construction point at a vertex or point.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PointVertexParams {
    /// The point: a vertex, a construction point, a sketch point, a fixed point, or the centre of
    /// a circular edge, a sketch circle or arc, or a spherical or toroidal face.
    pub point: GeoRefParam,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: ConstructionCommon,
}

/// Add a construction point where two lines meet, or midway between their closest points.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PointTwoEdgesParams {
    /// The first line: a straight edge, a sketch line, X, Y, Z or a construction axis (a circular
    /// edge or a cylinder, cone or torus face gives its axis).
    pub a: GeoRefParam,
    /// The second line, not parallel to the first.
    pub b: GeoRefParam,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: ConstructionCommon,
}

/// Add a construction point where three planes meet.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PointThreePlanesParams {
    /// The first plane or planar face.
    pub a: GeoRefParam,
    /// The second plane or planar face, not parallel to the first.
    pub b: GeoRefParam,
    /// The third plane or planar face, not parallel to the line where the first two meet.
    pub c: GeoRefParam,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: ConstructionCommon,
}

/// Add a construction point at the centre of a circle, sphere or torus.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PointCenterParams {
    /// A circular edge, a sketch circle or arc, or a spherical or toroidal face.
    pub of: GeoRefParam,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: ConstructionCommon,
}

/// Add a construction point where a line meets a plane.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PointEdgePlaneParams {
    /// The line: a straight edge, a sketch line, X, Y, Z or a construction axis (a circular edge
    /// or a cylinder, cone or torus face gives its axis), not parallel to the plane. Or a curve (a
    /// sketch arc, circle or spline, or another curved model edge) that meets the plane at one point.
    pub edge: GeoRefParam,
    /// The plane or planar face.
    pub plane: GeoRefParam,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: ConstructionCommon,
}

/// Add a construction point part way along a path.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PointAlongPathParams {
    /// The path: an edge or a sketch curve, with some length.
    pub path: GeoRefParam,
    /// How far along the path, as a fraction of its length: 0 at its start, 1 at its end (a
    /// value outside is taken as the nearer end). Default: 0.5.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "NumberExpr")]
    pub t: Option<NumberExpr>,
    /// Whether the path brings what continues it tangentially, so `t` runs along the whole
    /// chain: an edge the edges Fillet's Tangent chain takes, a sketch curve the curves of its
    /// sketch (#26900). Default: false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chain: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: ConstructionCommon,
}

/// Add a construction point at the average (the centroid) of two or more points.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PointAverageParams {
    /// The points, in any order: vertices, construction points, sketch points, fixed points, or
    /// the centres of circular edges, sketch circles or arcs, or spherical or toroidal faces. The
    /// new point stays at their average as they move.
    #[schemars(length(min = 2, max = 1000))]
    pub points: Vec<GeoRefParam>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: ConstructionCommon,
}

/// Which end of a measure an extremum takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExtremumEnd {
    /// The greatest: the top along a direction, the farthest from an axis or a point.
    #[default]
    Max,
    /// The least: the bottom along a direction, the nearest to an axis or a point.
    Min,
}

/// A further direction that narrows a tie: of the points that tie, those farthest along it
/// (`max`) or against it (`min`) stay.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ExtremumToward {
    /// The direction: a plane or planar face (its normal), a straight edge, a sketch line, X, Y,
    /// Z or a construction axis.
    pub dir: GeoRefParam,
    /// Max (default) or min.
    #[serde(default)]
    pub end: ExtremumEnd,
}

/// Add a construction point where a body, or some of its faces and edges, is highest along a
/// direction (a linear extremum). Where several points tie, `then` narrows them to one.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ExtremumLinearParams {
    /// What is searched, all on one solid body: the body itself, or faces and edges of it.
    #[schemars(length(min = 1, max = 1000))]
    pub of: Vec<ExtremumPartParam>,
    /// The direction: a plane or planar face (its normal), a straight edge, a sketch line, X, Y,
    /// Z or a construction axis.
    pub direction: GeoRefParam,
    /// Max (default): the top along the direction; min: the bottom.
    #[serde(default)]
    pub end: ExtremumEnd,
    /// Up to two further directions, in order, for a tie: the second not parallel to the
    /// direction, the third not in the plane of the first two.
    #[serde(default)]
    #[schemars(length(max = 2))]
    pub then: Vec<ExtremumToward>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: ConstructionCommon,
}

/// Add a construction point where a body, or some of its faces and edges, is farthest from (or
/// nearest to) an axis (a cylindrical extremum). Where several points tie, `then` narrows them to
/// one.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ExtremumCylindricalParams {
    /// What is searched, all on one solid body: the body itself, or faces and edges of it.
    #[schemars(length(min = 1, max = 1000))]
    pub of: Vec<ExtremumPartParam>,
    /// The axis: a straight edge, a sketch line, X, Y, Z, a construction axis, or the axis of a
    /// circular edge or a cylinder, cone or torus face.
    pub axis: GeoRefParam,
    /// Max (default): the farthest from the axis; min: the nearest.
    #[serde(default)]
    pub end: ExtremumEnd,
    /// Up to three directions, in order, for a tie: the second not parallel to the first, the
    /// third not in the plane of the first two.
    #[serde(default)]
    #[schemars(length(max = 3))]
    pub then: Vec<ExtremumToward>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: ConstructionCommon,
}

/// Add a construction point where a body, or some of its faces and edges, is farthest from (or
/// nearest to) a point (a spherical extremum). Where several points tie, `then` narrows them to
/// one.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ExtremumSphericalParams {
    /// What is searched, all on one solid body: the body itself, or faces and edges of it.
    #[schemars(length(min = 1, max = 1000))]
    pub of: Vec<ExtremumPartParam>,
    /// The point: a vertex, a construction point, a sketch point, a fixed point, or the centre of
    /// a circular edge, a sketch circle or arc, or a spherical or toroidal face.
    pub centre: GeoRefParam,
    /// Max (default): the farthest from the point; min: the nearest.
    #[serde(default)]
    pub end: ExtremumEnd,
    /// Up to three directions, in order, for a tie: the second not parallel to the first, the
    /// third not in the plane of the first two.
    #[serde(default)]
    #[schemars(length(max = 3))]
    pub then: Vec<ExtremumToward>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: ConstructionCommon,
}

/// Add a construction point where a body, or some of its faces and edges, is nearest to an
/// object (a proximity point). Where several points tie, `then` narrows them to one.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ExtremumProximityParams {
    /// What is searched, all on one solid body: the body itself, or faces and edges of it.
    #[schemars(length(min = 1, max = 1000))]
    pub of: Vec<ExtremumPartParam>,
    /// The object: a point (a vertex, a construction point, a sketch point, a fixed point or a
    /// centre), an axis (X, Y, Z or a construction axis) or a plane. A plane that passes through
    /// the body is refused: they are nearest along a curve.
    pub to: GeoRefParam,
    /// Up to three directions, in order, for a tie: the second not parallel to the first, the
    /// third not in the plane of the first two.
    #[serde(default)]
    #[schemars(length(max = 3))]
    pub then: Vec<ExtremumToward>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: ConstructionCommon,
}

/// Which kind of extremum `construct.extremum` builds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExtremumMethod {
    /// Highest along a direction: `construct.extremum.linear`.
    Linear,
    /// Farthest from or nearest to an axis: `construct.extremum.cylindrical`.
    Cylindrical,
    /// Farthest from or nearest to a point: `construct.extremum.spherical`.
    Spherical,
    /// Nearest to an object: `construct.extremum.proximity`.
    Proximity,
}

/// Add an extremum point by the method named: the method's own command, with `with` as its
/// parameters. The references cannot tell the methods apart, so the method is always named.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ExtremumToolParams {
    /// The kind of extremum.
    pub method: ExtremumMethod,
    /// The method's parameters (`of`, `direction`, `end`, `then`, `name`…).
    pub with: serde_json::Map<String, serde_json::Value>,
}

/// Add a construction plane halfway between two planes: midway between parallel ones, else
/// through the line where they meet, halving the angle between them.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MidplaneParams {
    /// The first plane or planar face; between parallel planes, the new plane faces as this one.
    pub a: GeoRefParam,
    /// The second plane or planar face.
    pub b: GeoRefParam,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: PlaneCommon,
}

/// Add a construction plane through two lines in one plane.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PlaneTwoEdgesParams {
    /// The first line: a straight edge, a sketch line, X, Y, Z or a construction axis (a circular
    /// edge or a cylinder, cone or torus face gives its axis).
    pub a: GeoRefParam,
    /// The second line, in one plane with the first but not on the same line.
    pub b: GeoRefParam,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: PlaneCommon,
}

/// Add a construction plane containing an axis and a point off that axis.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PlaneAxisPointParams {
    /// An origin axis, construction axis, straight edge or sketch line reference.
    pub axis: GeoRefParam,
    /// A vertex, sketch point, construction point or fixed point, not on the axis.
    pub point: GeoRefParam,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: PlaneCommon,
}

/// Add a construction plane through three points.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PlaneThreePointsParams {
    /// The first point (the plane's origin): a vertex, a construction point, a sketch point, a
    /// fixed point, or the centre of a circular edge, a sketch circle or arc, or a spherical or
    /// toroidal face.
    pub a: GeoRefParam,
    /// The second point.
    pub b: GeoRefParam,
    /// The third point, not on the line through the first two.
    pub c: GeoRefParam,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: PlaneCommon,
}

/// Add a construction plane that touches a face at a point.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PlaneTangentParams {
    /// The face: a plane or any face of a body. On a cylindrical, conical, spherical or toroidal
    /// face the plane touches the whole surface the face lies on; on any other curved face (a
    /// loft's, a sweep's, a patch's, an extruded spline's) it touches the face itself, with the
    /// face's exact normal there.
    pub face: GeoRefParam,
    /// Where the plane touches the face, in mm: the point of the face nearest it. Not on the
    /// axis of a round face. Default, for a face picked by a point: that point; required
    /// otherwise.
    #[serde(default)]
    pub at: Option<Point3>,
    /// A plane or planar face to line the plane up with: it touches where the face turns
    /// towards the reference, parallel to it, on the side of `at`. On a planar, cylindrical,
    /// conical, spherical or toroidal face only.
    #[serde(default)]
    pub reference: Option<GeoRefParam>,
    /// With `reference`, how far the plane is turned from it about the face's axis. Not on a
    /// sphere. Default: 0 deg.
    #[serde(default)]
    pub angle: Option<AngleExpr>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: PlaneCommon,
}

/// Add a construction plane square to a path, part way along it.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PlaneAlongPathParams {
    /// The path: an edge or a sketch curve, with some length.
    pub path: GeoRefParam,
    /// How far along the path, as a fraction of its length: 0 at its start, 1 at its end (a
    /// value outside is taken as the nearer end). Default: 0.5.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "NumberExpr")]
    pub t: Option<NumberExpr>,
    /// Whether the path brings what continues it tangentially, so `t` runs along the whole
    /// chain: an edge the edges Fillet's Tangent chain takes, a sketch curve the curves of its
    /// sketch (#26900). Default: false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chain: Option<bool>,
    /// Which way the plane stands: `across` the path, square to it (the default), or `along`
    /// it, holding the path's tangent (its x axis) and square to the path's own plane, facing out
    /// of the way the path turns. On a body's edge beside an upright wall (a face within 60° of
    /// the plane's normal) it touches the wall and faces out of the material as the wall does, on
    /// a hole's rim too. A straight path has no plane of its own, so `along` needs a curved path
    /// or a chain of edges.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orientation: Option<PathPlaneOrientation>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: PlaneCommon,
}

/// Which way a plane along a path stands.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PathPlaneOrientation {
    /// Square to the path.
    Across,
    /// Holding the path's tangent, square to the path's own plane: against an upright wall
    /// beside a body's edge, facing out of the material.
    Along,
}

/// Add a construction plane that holds a line and is square to a plane.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PlanePerpendicularParams {
    /// The plane or planar face the new plane is square to.
    pub plane: GeoRefParam,
    /// The line it holds: a straight edge, a sketch line, X, Y, Z or a construction axis (a
    /// circular edge or a cylinder, cone or torus face gives its axis), not square to `plane`.
    pub line: GeoRefParam,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: PlaneCommon,
}

/// Add a construction plane that passes through a point and is square to a line.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PlaneSquareToLineParams {
    /// The line the new plane is square to: a straight edge, a sketch line, X, Y, Z or a
    /// construction axis (a circular edge or a cylinder, cone or torus face gives its axis).
    pub line: GeoRefParam,
    /// The point the new plane passes through: a vertex, sketch point, construction point or
    /// fixed point, on the line or off it.
    pub point: GeoRefParam,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: PlaneCommon,
}

/// Add a construction plane, axis or point (`construct.plane`, `construct.axis`,
/// `construct.point`) with the first of the family's methods (`construct.plane.*`…, in the order
/// the commands are listed) that takes the references in its reference parameters, with `with`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ConstructAutoParams {
    /// What to build it from, one to three references in any order.
    #[schemars(length(min = 1, max = 3))]
    pub refs: Vec<GeoRefParam>,
    /// The method's other parameters (`offset`, `angle`, `t`, `name`…): only a method that takes
    /// them all is used.
    #[serde(default)]
    pub with: Option<serde_json::Map<String, serde_json::Value>>,
}

/// What `construct.plane`, `construct.axis` and `construct.point` return: the feature, and the
/// method they chose.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConstructAutoResult {
    /// The id of the CONSTRUCT command whose method was used (`construct.plane.midplane`…).
    pub method: String,
    #[serde(flatten)]
    pub feature: super::features::FeatureResult,
}
