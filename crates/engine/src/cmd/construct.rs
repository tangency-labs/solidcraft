//! SOLID ▸ CONSTRUCT: construction axes, points and the planes built from model geometry.
//!
//! References are given as `{face: [x,y,z]}`, `{edge: [x,y,z]}`, `{vertex: [x,y,z]}`,
//! `{point: [x,y,z]}`, `{plane: XY|name|{origin, normal}}`, `{axis: X|Y|Z|name}`,
//! `{construct_point: name}`, `{sketch, point}` or `{sketch, curve}`, or as a tagged
//! `GeoRef` (`{"type": "edge", "at": …}`). Picked faces and edges are stored with their
//! persistent names.

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::construct::{AxisDef, DatumItem, End, Extremum, GeoRef, PointDef, Toward};
use solidcraft_doc::{FeatureKind, PlaneRef};

use super::CommandSpec;
use super::features::{add_feature, check_expr, plane_param, sketch_id};
use crate::params::{bad, opt_vec3, req_expr, str_, vec3};
use crate::schema::construct::{
    AxisEdgeParams, AxisNormalToFaceParams, AxisThroughCylinderParams, AxisTwoPlanesParams, AxisTwoPointsParams, ConstructAutoResult,
    ExtremumCylindricalParams, ExtremumLinearParams, ExtremumSphericalParams, ExtremumToolParams, MidplaneParams, PlaneAlongPathParams,
    PlaneAxisPointParams, PlanePerpendicularParams, PlaneSquareToLineParams, PlaneTangentParams, PlaneThreePointsParams, PlaneTwoEdgesParams,
    PointAlongPathParams, PointAverageParams, PointCenterParams, PointEdgePlaneParams, PointThreePlanesParams, PointTwoEdgesParams,
    PointVertexParams,
};
use crate::schema::features::FeatureResult;
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

/// What every extremum command says of `then`.
macro_rules! extremum_then {
    () => {
        "then?: [{dir: plane, planar face or line ref, end?: max|min}] for a tie, in order: each keeps the tied points farthest along it (max) or against it (min); the second is not parallel to the first, the third not in their plane;"
    };
}

pub(crate) const REF: &str =
    "{face|edge|vertex|point: [x,y,z]} | {plane: XY|name|{origin, normal}} | {axis: X|Y|Z|name} | {construct_point: name} | {sketch, point|curve}";

const AXIS_THROUGH_CYLINDER_CONTRACT: TypedContract<AxisThroughCylinderParams> = TypedContract::new();
const AXIS_NORMAL_TO_FACE_CONTRACT: TypedContract<AxisNormalToFaceParams> = TypedContract::new();
const AXIS_TWO_PLANES_CONTRACT: TypedContract<AxisTwoPlanesParams> = TypedContract::new();
const AXIS_TWO_POINTS_CONTRACT: TypedContract<AxisTwoPointsParams> = TypedContract::new();
const AXIS_EDGE_CONTRACT: TypedContract<AxisEdgeParams> = TypedContract::new();
const POINT_VERTEX_CONTRACT: TypedContract<PointVertexParams> = TypedContract::new();
const POINT_TWO_EDGES_CONTRACT: TypedContract<PointTwoEdgesParams> = TypedContract::new();
const POINT_THREE_PLANES_CONTRACT: TypedContract<PointThreePlanesParams> = TypedContract::new();
const POINT_CENTER_CONTRACT: TypedContract<PointCenterParams> = TypedContract::new();
const POINT_EDGE_PLANE_CONTRACT: TypedContract<PointEdgePlaneParams> = TypedContract::new();
const POINT_ALONG_PATH_CONTRACT: TypedContract<PointAlongPathParams> = TypedContract::new();
const POINT_AVERAGE_CONTRACT: TypedContract<PointAverageParams> = TypedContract::new();
const PLANE_MIDPLANE_CONTRACT: TypedContract<MidplaneParams> = TypedContract::new();
const EXTREMUM_TOOL_CONTRACT: TypedContract<ExtremumToolParams> = TypedContract::new();
const EXTREMUM_LINEAR_CONTRACT: TypedContract<ExtremumLinearParams> = TypedContract::new();
const EXTREMUM_CYLINDRICAL_CONTRACT: TypedContract<ExtremumCylindricalParams> = TypedContract::new();
const EXTREMUM_SPHERICAL_CONTRACT: TypedContract<ExtremumSphericalParams> = TypedContract::new();
const PLANE_TWO_EDGES_CONTRACT: TypedContract<PlaneTwoEdgesParams> = TypedContract::new();
const PLANE_AXIS_POINT_CONTRACT: TypedContract<PlaneAxisPointParams> = TypedContract::new();
const PLANE_THREE_POINTS_CONTRACT: TypedContract<PlaneThreePointsParams> = TypedContract::new();
const PLANE_TANGENT_CONTRACT: TypedContract<PlaneTangentParams> = TypedContract::new();
const PLANE_ALONG_PATH_CONTRACT: TypedContract<PlaneAlongPathParams> = TypedContract::new();
const PLANE_PERPENDICULAR_CONTRACT: TypedContract<PlanePerpendicularParams> = TypedContract::new();
const PLANE_SQUARE_TO_LINE_CONTRACT: TypedContract<PlaneSquareToLineParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("construct.axis.through_cylinder", "Axis Through Cylinder/Cone/Torus", crate::checked!("construct.axis.through_cylinder", axis_face)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("axis_through_cylinder")
        .contract(&AXIS_THROUGH_CYLINDER_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("face: ref (a cylinder, cone or torus face, or a circular edge); reverse?: bool (Reverse direction: the axis points the other way; default false); name?"),
    CommandSpec::new("construct.axis.normal_to_face", "Axis Perpendicular To Face or Plane", crate::checked!("construct.axis.normal_to_face", axis_normal)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("axis_normal_to_face")
        .contract(&AXIS_NORMAL_TO_FACE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("face: ref (a face, or a construction or origin plane, #23006); point: ref (the axis goes through it, square to the face or plane); reverse?: bool (Reverse direction: the axis points the other way; default false); name?"),
    CommandSpec::new("construct.axis.two_planes", "Axis Through Two Planes", crate::checked!("construct.axis.two_planes", axis_planes)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("axis_two_planes")
        .contract(&AXIS_TWO_PLANES_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("a, b: plane or planar face refs; reverse?: bool (Reverse direction: the axis points the other way; default false); name?"),
    CommandSpec::new("construct.axis.two_points", "Axis Through Two Points", crate::checked!("construct.axis.two_points", axis_points)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("axis_two_points")
        .contract(&AXIS_TWO_POINTS_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("a, b: point refs (vertices, sketch points, points); reverse?: bool (Reverse direction: the axis points the other way; default false); name?"),
    CommandSpec::new("construct.axis.edge", "Axis Through Edge", crate::checked!("construct.axis.edge", axis_edge)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("axis_edge")
        .contract(&AXIS_EDGE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("edge: ref (a straight edge or sketch line); reverse?: bool (Reverse direction: the axis points the other way; default false); name?"),
    CommandSpec::new("construct.point.vertex", "Point At Vertex", crate::checked!("construct.point.vertex", point_at)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("point_vertex")
        .contract(&POINT_VERTEX_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("point: ref (vertex, sketch point, point); name?"),
    CommandSpec::new("construct.point.two_edges", "Point Through Two Edges", crate::checked!("construct.point.two_edges", point_edges)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("point_two_edges")
        .contract(&POINT_TWO_EDGES_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("a, b: edge or line refs (where they meet, or come closest); name?"),
    CommandSpec::new("construct.point.three_planes", "Point Through Three Planes", crate::checked!("construct.point.three_planes", point_planes)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("point_three_planes")
        .contract(&POINT_THREE_PLANES_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("a, b, c: plane or planar face refs; name?"),
    CommandSpec::new("construct.point.center", "Point At Center Of Circle/Sphere/Torus", crate::checked!("construct.point.center", point_center)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("point_center")
        .contract(&POINT_CENTER_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("of: ref (circular edge, sketch circle or arc, sphere or torus face); name?"),
    CommandSpec::new("construct.point.edge_plane", "Point At Edge And Plane", crate::checked!("construct.point.edge_plane", point_edge_plane)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("point_edge_plane")
        .contract(&POINT_EDGE_PLANE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("edge: edge or line ref; plane: plane or planar face ref; other_side?: bool (the other of two crossings, as of a round edge); name?"),
    CommandSpec::new("construct.point.along_path", "Point Along Path", crate::checked!("construct.point.along_path", point_along)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("point_along_path")
        .contract(&POINT_ALONG_PATH_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("path: edge or sketch curve ref; t: expr, 0…1 along it (default 0.5); chain?: bool (the path runs along its whole tangent chain, an edge's or a sketch curve's; default false); name?"),
    CommandSpec::new("construct.point.average", "Point at Average of Points", crate::checked!("construct.point.average", point_average)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("c_midpoint")
        .contract(&POINT_AVERAGE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("points: two or more point refs (vertices, sketch points, points), in any order; the new point sits at their average; name?"),
    CommandSpec::new("construct.extremum", "Extremum", crate::checked!("construct.extremum", extremum_tool)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("extremum")
        .contract(&EXTREMUM_TOOL_CONTRACT)
        .output(output_schema_for::<ConstructAutoResult>)
        .params("method: linear|cylindrical|spherical; with: {the method's parameters}. Builds with that method's command. Returns method: the command used"),
    CommandSpec::new("construct.extremum.linear", "Linear Extremum", crate::checked!("construct.extremum.linear", extremum_linear)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("extremum_linear")
        .contract(&EXTREMUM_LINEAR_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!("of: list of {body: name} or face/edge refs, on one body; direction: plane, planar face or line ref; end?: max|min (default max); ", extremum_then!(), " up to 2; name?")),
    CommandSpec::new("construct.extremum.cylindrical", "Cylindrical Extremum", crate::checked!("construct.extremum.cylindrical", extremum_cylindrical)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("extremum_cylindrical")
        .contract(&EXTREMUM_CYLINDRICAL_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!("of: list of {body: name} or face/edge refs, on one body; axis: line or round face ref; end?: max|min (default max, the farthest); ", extremum_then!(), " up to 3; name?")),
    CommandSpec::new("construct.extremum.spherical", "Spherical Extremum", crate::checked!("construct.extremum.spherical", extremum_spherical)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("extremum_spherical")
        .contract(&EXTREMUM_SPHERICAL_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!("of: list of {body: name} or face/edge refs, on one body; centre: point ref; end?: max|min (default max, the farthest); ", extremum_then!(), " up to 3; name?")),
    CommandSpec::new("construct.plane.midplane", "Midplane", crate::checked!("construct.plane.midplane", plane_mid)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("plane_midplane")
        .contract(&PLANE_MIDPLANE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("a, b: plane or planar face refs (halfway between; bisecting when they meet at an angle); reverse?: bool (Reverse normal: the plane faces the other way, in the same place; default false); name?"),
    CommandSpec::new("construct.plane.two_edges", "Plane Through Two Edges", crate::checked!("construct.plane.two_edges", plane_edges)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("plane_two_edges")
        .contract(&PLANE_TWO_EDGES_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("a, b: straight edge or line refs in one plane; reverse?: bool (Reverse normal: the plane faces the other way, in the same place; default false); name?"),
    CommandSpec::new("construct.plane.axis_point", "Plane Through Axis And Point", crate::checked!("construct.plane.axis_point", plane_axis_point)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("plane_axis_point")
        .contract(&PLANE_AXIS_POINT_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("axis: origin axis, construction axis, straight edge or sketch line ref; point: off-axis point ref; reverse?: bool (Reverse normal: the plane faces the other way, in the same place; default false); name?"),
    CommandSpec::new("construct.plane.three_points", "Plane Through Three Points", crate::checked!("construct.plane.three_points", plane_points)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("plane_three_points")
        .contract(&PLANE_THREE_POINTS_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("a, b, c: point refs; reverse?: bool (Reverse normal: the plane faces the other way, in the same place; default false); name?"),
    CommandSpec::new("construct.plane.tangent", "Tangent Plane", crate::checked!("construct.plane.tangent", plane_tangent)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("plane_tangent")
        .contract(&PLANE_TANGENT_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("face: ref (any face: a cylinder, cone, sphere or torus, or another curved face such as a loft's, a sweep's or a patch's); at?: [x,y,z] where it touches (the point of the face nearest it; default: the face pick; with `point`, only kept as the face pick); reference?: plane or planar face ref (on a cylinder, cone, sphere or torus only: the plane touches where the face turns towards it: parallel to it, on the side of `at`); angle?: expr (with reference, default 0 deg: turned that far about the face's axis; not on a sphere); point?: point ref (a construction point, sketch point or vertex, found again on each change: the plane touches where it is, on the face or a face joined smoothly to it, so it follows the point round a smooth side; a point off those faces is refused; not with reference); reverse?: bool (Reverse normal: the plane faces the other way, in the same place; default false); name?"),
    CommandSpec::new("construct.plane.along_path", "Plane Along Path", crate::checked!("construct.plane.along_path", plane_along)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("plane_along_path")
        .contract(&PLANE_ALONG_PATH_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("path: edge or sketch curve ref; t: expr, 0…1 along it (default 0.5); chain?: bool (the path runs along its whole tangent chain, an edge's or a sketch curve's; default false); orientation?: \"across\" | \"along\" (across, the default, is square to the path there; along holds the path's tangent, square to the path's own plane, against an upright wall beside a body's edge); reverse?: bool (Reverse normal: the plane faces the other way, in the same place; default false); name?"),
    CommandSpec::new("construct.plane.perpendicular", "Perpendicular Plane", crate::checked!("construct.plane.perpendicular", plane_perpendicular)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("plane_perpendicular")
        .contract(&PLANE_PERPENDICULAR_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(
            "plane: plane or planar face ref; line: straight edge, sketch line or axis ref; reverse?: bool (Reverse normal: the plane faces the other way, in the same place; default false); name? The plane holds the line and is square to the plane",
        ),
    CommandSpec::new("construct.plane.square_to_line", "Plane Through Point, Square To Line", crate::checked!("construct.plane.square_to_line", plane_square_to_line))
        .at("SOLID", "CONSTRUCT")
        .icon("plane_square_to_line")
        .contract(&PLANE_SQUARE_TO_LINE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(
            "line: straight edge, sketch line or axis ref; point: vertex, sketch point, construction point or fixed point; reverse?: bool (Reverse normal: the plane faces the other way, in the same place; default false); name? The plane passes through the point and is square to the line",
        ),
];

/// Whether [`model_axis_param`] reads `v` as an edge or face of the model: `{edge: …}`,
/// `{face: …}`, or as saved (`{type: edge|face, at, name?}`), as an edit dialog gives back one it
/// kept.
pub(crate) fn is_model_axis(v: &Value) -> bool {
    v.get("edge").is_some() || v.get("face").is_some() || matches!(v.get("type").and_then(Value::as_str), Some("edge" | "face"))
}

/// The id or key that finds again a construction axis or a component origin axis given as a
/// design stores it (`{type: axis, feature}`, `{type: datum, …}`); `None` for any other form.
pub(crate) fn stored_axis_key(v: &Value) -> Option<String> {
    match serde_json::from_value::<GeoRef>(v.clone()).ok()? {
        GeoRef::Axis { feature } => Some(feature.0.to_string()),
        GeoRef::Datum { datum } if matches!(datum.item, DatumItem::X | DatumItem::Y | DatumItem::Z) => Some(datum.key()),
        _ => None,
    }
}

/// Whether `v` names a sketch curve as a line to place a plane on (#17274): `{sketch, …}` or as
/// saved (`{type: sketch_curve, …}`), and not an edge or face of the model.
pub(crate) fn is_sketch_curve_ref(v: &Value) -> bool {
    !is_model_axis(v) && (v.get("sketch").is_some() || v.get("type").and_then(Value::as_str) == Some("sketch_curve"))
}

/// An axis on an edge or round face of the model (`{edge: [x,y,z]}` or `{face: [x,y,z]}`, the
/// point on it), with the line it gives now (`solidcraft_doc::construct::model_axis`); `None`
/// for any other form of `axis`. The pick is named in the world, where the axis is found now and
/// on each evaluation: on a moved component, another edge can pass through the picked point
/// before the move (#20492).
pub(super) fn model_axis_param(s: &Session, v: Option<&Value>, cmd: &str) -> Result<Option<(GeoRef, Vec3, Vec3)>> {
    let Some(v) = v.filter(|v| is_model_axis(v)) else { return Ok(None) };
    let state = s.world_state()?;
    let (g, line) = if cmd == "solid.coil" {
        // A Coil finds its edge or face in the world as it evaluates, so its world pick is named
        // there too: an unplaced body's edge may pass through the pick where no placed one does.
        let g = geo_in(s, Some(v), cmd, "axis", &state)?;
        let line = solidcraft_doc::construct::coil_model_axis(&state, &g);
        (placed_edge_of_pick(s, &state, g), line)
    } else {
        let g = geo_in(s, Some(v), cmd, "axis", &state)?;
        let line = solidcraft_doc::construct::model_axis_in(Some(&s.doc), &state, &g, 0);
        (g, line)
    };
    let (o, d) = line.map_err(|e| bad(cmd, format!("`axis`: {e}")))?;
    Ok(Some((g, o, d)))
}

/// A Coil's named edge pick on a placed component, kept as that placement's edge as a dialog pick
/// is, so it follows the placement it was picked on when another placement shares its edge names.
/// An edge outside a placement keeps its world pick.
fn placed_edge_of_pick(s: &Session, world: &solidcraft_doc::ModelState, g: GeoRef) -> GeoRef {
    let GeoRef::Edge { at, name: Some(name) } = &g else { return g };
    let Some((world_body, ..)) = solidcraft_doc::construct::named_edge_pick(world, *at, name) else { return g };
    let doc = s.placed_document();
    let frames = doc.body_frames_with_source(&s.model.state());
    let Some((_, body, _, path, frame)) = frames.into_iter().find(|(placed, ..)| *placed == world_body) else { return g };
    let Some(inverse) = solidcraft_doc::mat_inverse(&frame).filter(|_| !path.is_empty()) else { return g };
    let at = solidcraft_doc::apply_point(&inverse, *at);
    GeoRef::PlacedEdge { body: body.into(), path, author_path: Vec::new(), at, name: name.clone() }
}

/// A reference as [`geo`] reads it before looking anything up in the design: which form it has.
pub(crate) enum GeoForm<'a> {
    /// As saved (`{type, …}`), read whole.
    Saved(GeoRef),
    Face(Vec3),
    Edge(Vec3),
    Vertex(Vec3),
    /// `{sketch, point|curve}`: the sketch as given, and the point or curve, when one is given.
    Sketch {
        sketch: &'a Value,
        part: Option<SketchPart<'a>>,
    },
    Point(Vec3),
    /// `{plane: …}`'s value, or a bare string: a plane, as `plane_param` reads it.
    Plane(&'a Value),
    /// `{axis: X|Y|Z|name}`.
    Axis(&'a str),
    /// `{construct_point: name}`.
    ConstructPoint(&'a str),
}

/// A sketch reference's point or curve id.
pub(crate) enum SketchPart<'a> {
    Point(&'a str),
    Curve(&'a str),
}

/// Why [`geo_form`] refuses a reference.
pub(crate) enum GeoFormError {
    /// A saved form serde refuses, with its message.
    Saved(String),
    /// None of the forms.
    Unknown,
}

/// What [`geo`] says when a sketch reference has neither `point` nor `curve`.
pub(crate) const SKETCH_PART: &str = "a sketch reference needs `point` or `curve`";

/// The form [`geo`] reads `v` as. The first that fits wins, in this order: `type` (read whole), a
/// point at `face`, `edge` or `vertex`, `sketch` (whatever else it has), a point at `point`,
/// `plane` (whatever it holds), `axis` and `construct_point` as text, and a bare string.
pub(crate) fn geo_form(v: &Value) -> std::result::Result<GeoForm<'_>, GeoFormError> {
    let p3 = |k: &str| v.get(k).and_then(vec3);
    Ok(if v.get("type").is_some() {
        GeoForm::Saved(serde_json::from_value::<GeoRef>(v.clone()).map_err(|e| GeoFormError::Saved(e.to_string()))?)
    } else if let Some(at) = p3("face") {
        GeoForm::Face(at)
    } else if let Some(at) = p3("edge") {
        GeoForm::Edge(at)
    } else if let Some(at) = p3("vertex") {
        GeoForm::Vertex(at)
    } else if let Some(sketch) = v.get("sketch") {
        let part = match (str_(v, "point"), str_(v, "curve")) {
            (Some(point), _) => Some(SketchPart::Point(point)),
            (None, Some(curve)) => Some(SketchPart::Curve(curve)),
            _ => None,
        };
        GeoForm::Sketch { sketch, part }
    } else if let Some(p) = p3("point") {
        GeoForm::Point(p)
    } else if let Some(plane) = v.get("plane") {
        GeoForm::Plane(plane)
    } else if let Some(a) = str_(v, "axis") {
        GeoForm::Axis(a)
    } else if let Some(n) = str_(v, "construct_point") {
        GeoForm::ConstructPoint(n)
    } else if v.is_string() {
        GeoForm::Plane(v)
    } else {
        return Err(GeoFormError::Unknown);
    })
}

/// A reference from its JSON form.
pub(super) fn geo(s: &Session, v: Option<&Value>, cmd: &str, what: &str) -> Result<GeoRef> {
    geo_in(s, v, cmd, what, &s.model.state())
}

/// [`geo`], its picked faces, edges and vertices named on the model body `body` alone: a body of
/// another placement with a face at the same point in its own frame is not named instead.
pub(super) fn geo_on_body(s: &Session, v: Option<&Value>, cmd: &str, what: &str, body: &str) -> Result<GeoRef> {
    let mut st = (*s.model.state()).clone();
    st.bodies.retain(|b| b.name == body);
    geo_in(s, v, cmd, what, &st)
}

/// [`geo`], with its picked faces and edges named in `st`: the state the reference is found in.
fn geo_in(s: &Session, v: Option<&Value>, cmd: &str, what: &str, st: &solidcraft_doc::ModelState) -> Result<GeoRef> {
    let v = v.ok_or_else(|| bad(cmd, format!("`{what}` is required: {REF}")))?;
    let mut g = match geo_form(v) {
        Ok(GeoForm::Saved(g)) => g,
        Ok(GeoForm::Face(at)) => GeoRef::Face { at, name: None, body: None },
        Ok(GeoForm::Edge(at)) => GeoRef::Edge { at, name: None },
        Ok(GeoForm::Vertex(at)) => GeoRef::Vertex { at, edges: None },
        Ok(GeoForm::Sketch { sketch, part }) => {
            let sketch = sketch_id(s, Some(sketch), cmd, what)?;
            match part {
                Some(SketchPart::Point(point)) => GeoRef::SketchPoint { sketch, point: point.to_string() },
                Some(SketchPart::Curve(curve)) => GeoRef::SketchCurve { sketch, curve: curve.to_string() },
                None => return Err(bad(cmd, format!("`{what}`: {SKETCH_PART}"))),
            }
        }
        Ok(GeoForm::Point(p)) => GeoRef::Point { p },
        Ok(GeoForm::Plane(plane)) => {
            // A bare component origin datum key (`o:2/origin/O`, `o:2/origin/X`, `o:2/origin/XY`)
            // names a point or an axis as often as a plane, and only the plane items reach
            // `plane_param`'s own datum branch. A feature of the same name still wins (the one
            // resolution order), so the string is left to `plane_param` then; the O, X, Y and Z
            // items are saved as their datum, so the reference follows the placement.
            let datum = plane
                .as_str()
                .map(str::trim)
                .filter(|k| s.doc.find_feature(k).is_none())
                .and_then(crate::origins::datum)
                .filter(|d| matches!(d.item, DatumItem::O | DatumItem::X | DatumItem::Y | DatumItem::Z));
            match datum {
                Some(datum) => GeoRef::Datum { datum },
                None => GeoRef::Plane { plane: plane_param(s, Some(plane), cmd)? },
            }
        }
        Ok(GeoForm::Axis(a)) => {
            if ["x", "y", "z"].contains(&a.to_ascii_lowercase().as_str()) {
                GeoRef::World { axis: a.to_ascii_uppercase() }
            } else {
                // Kept by its id (#28953): an id or a name finds the axis here, once.
                match construction_feature(s, a, "construction axis", cmd)? {
                    Some(f) if matches!(f.kind, FeatureKind::ConstructionAxis { .. }) => GeoRef::Axis { feature: f.id.into() },
                    // A component origin axis: saved as its datum, so it follows the placement.
                    _ => match crate::origins::datum(a).filter(|d| matches!(d.item, DatumItem::X | DatumItem::Y | DatumItem::Z)) {
                        Some(datum) => GeoRef::Datum { datum },
                        None => return Err(bad(cmd, format!("no axis `{a}`"))),
                    },
                }
            }
        }
        Ok(GeoForm::ConstructPoint(n)) => {
            match construction_feature(s, n, "construction point", cmd)? {
                Some(f) if matches!(f.kind, FeatureKind::ConstructionPoint { .. }) => GeoRef::ConstructPoint { feature: f.id.into() },
                // A component origin's O point: its datum, so it follows the placement.
                _ => match crate::origins::datum(n).filter(|d| d.item == DatumItem::O) {
                    Some(datum) => GeoRef::Datum { datum },
                    None => return Err(bad(cmd, format!("no construction point `{n}`"))),
                },
            }
        }
        Err(GeoFormError::Saved(e)) => return Err(bad(cmd, format!("`{what}`: {e}"))),
        Err(GeoFormError::Unknown) => return Err(bad(cmd, format!("`{what}` must be {REF}"))),
    };
    // A face picked on a body is named on that body: the cut faces of a split body share a
    // name, and the body says which half was picked (#31340).
    g.name_picks_on(st, v.get("body").and_then(Value::as_str));
    // Given no body, a face both halves of a split hold at the point is not guessed (#31340):
    // an offset or a midplane goes the way the half's face points. A tangent plane is the one
    // plane both halves' faces lie on, whichever is picked (#31138).
    if cmd != "construct.plane.tangent"
        && let [_, _, ..] = g.face_bodies(st).as_slice()
    {
        return Err(bad(cmd, format!("faces of several bodies meet at `{what}` ({}): name one with `body`", g.face_bodies(st).join(", "))));
    }
    // A construction's picks are read where the design places the bodies (`frames::pending_pick_frame`).
    if cmd.starts_with("construct.")
        && let GeoRef::Face { at, .. } | GeoRef::Edge { at, .. } | GeoRef::Vertex { at, .. } = &mut g
        && let Some(m) = crate::frames::pending_pick_frame(s, *at)
    {
        *at = solidcraft_doc::apply_point(&m, *at);
    }
    Ok(g)
}

/// The construction axis, point or plane (`what`) a command names by its id or its name (#28953):
/// a name that several construction features share is refused with their ids, for the caller to
/// give one. `None`: no construction feature has that id or name.
pub(crate) fn construction_feature<'a>(s: &'a Session, key: &str, what: &str, cmd: &str) -> Result<Option<&'a solidcraft_doc::Feature>> {
    let construction = |f: &solidcraft_doc::Feature| {
        matches!(f.kind, FeatureKind::ConstructionAxis { .. } | FeatureKind::ConstructionPoint { .. } | FeatureKind::ConstructionPlane { .. })
    };
    s.doc.find_one_feature_in(key, Some(s.active_component), construction).map_err(|ids| {
        let ids = ids.iter().map(u64::to_string).collect::<Vec<_>>().join(", ");
        bad(cmd, format!("several construction features are called `{key}` (ids {ids}): give the {what}'s id"))
    })
}

fn t_param(s: &Session, p: &Value, cmd: &str) -> Result<solidcraft_doc::Expr> {
    let t = if p.get("t").is_some() { req_expr(cmd, p, "t")? } else { "0.5".into() };
    check_expr(s, &t, solidcraft_doc::expr::Kind::Unitless, cmd, "t")?;
    Ok(t)
}

/// `chain` of an along-path command: whether an edge path takes its tangent chain (#26900).
fn chain_param(p: &Value, cmd: &str) -> Result<bool> {
    flag_param(p, "chain", cmd)
}

/// The yes or no parameter `key`, off when it is left out.
fn flag_param(p: &Value, key: &str, cmd: &str) -> Result<bool> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad(cmd, format!("`{key}` must be true or false"))),
    }
}

fn axis(s: &mut Session, p: &Value, def: AxisDef) -> Result<Value> {
    add_feature(s, p, FeatureKind::ConstructionAxis { def, reverse: false })
}

fn point(s: &mut Session, p: &Value, def: PointDef) -> Result<Value> {
    add_feature(s, p, FeatureKind::ConstructionPoint { def })
}

fn plane(s: &mut Session, p: &Value, plane: PlaneRef) -> Result<Value> {
    add_feature(s, p, FeatureKind::ConstructionPlane { plane })
}

/// A construction command's reference, as [`geo`] reads it, with its picks named in
/// [`pick_names`].
pub(super) fn pick_ref(s: &Session, v: Option<&Value>, cmd: &str, what: &str) -> Result<GeoRef> {
    geo_in(s, v, cmd, what, &*pick_names(s)?)
}

/// The model a construction command names its picks in. Where the feature goes into a moved
/// component's frame (`component::to_active_frame`), its picks are still in the world, so they
/// are named in the world, where they lie, and keep that name as they move (#30211). Named in
/// the unmoved model, a pick would take the name of whatever lies at its world position there:
/// another body of the component, or a root body.
pub(super) fn pick_names(s: &Session) -> Result<std::sync::Arc<solidcraft_doc::ModelState>> {
    if super::component::moves_into_active_frame(s) { s.world_state() } else { Ok(s.model.state()) }
}

fn axis_face(s: &mut Session, p: &Value) -> Result<Value> {
    let face = pick_ref(s, p.get("face"), "construct.axis.through_cylinder", "face")?;
    axis(s, p, AxisDef::ThroughFace { face })
}

fn axis_normal(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "construct.axis.normal_to_face";
    let face = pick_ref(s, p.get("face"), cmd, "face")?;
    let point = pick_ref(s, p.get("point"), cmd, "point")?;
    axis(s, p, AxisDef::NormalToFace { face, point })
}

fn axis_planes(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "construct.axis.two_planes";
    let (a, b) = (pick_ref(s, p.get("a"), cmd, "a")?, pick_ref(s, p.get("b"), cmd, "b")?);
    axis(s, p, AxisDef::TwoPlanes { a, b })
}

fn axis_points(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "construct.axis.two_points";
    let (a, b) = (pick_ref(s, p.get("a"), cmd, "a")?, pick_ref(s, p.get("b"), cmd, "b")?);
    axis(s, p, AxisDef::TwoPoints { a, b })
}

fn axis_edge(s: &mut Session, p: &Value) -> Result<Value> {
    let edge = pick_ref(s, p.get("edge"), "construct.axis.edge", "edge")?;
    axis(s, p, AxisDef::Edge { edge })
}

fn point_of_picks(s: &mut Session, p: &Value, cmd: &str) -> Result<Value> {
    let def = picked_point(s, cmd, p)?.ok_or_else(|| bad(cmd, "not a point made of picks"))?;
    point(s, p, def)
}

fn point_at(s: &mut Session, p: &Value) -> Result<Value> {
    point_of_picks(s, p, "construct.point.vertex")
}

fn point_edges(s: &mut Session, p: &Value) -> Result<Value> {
    point_of_picks(s, p, "construct.point.two_edges")
}

fn point_planes(s: &mut Session, p: &Value) -> Result<Value> {
    point_of_picks(s, p, "construct.point.three_planes")
}

fn point_center(s: &mut Session, p: &Value) -> Result<Value> {
    point_of_picks(s, p, "construct.point.center")
}

fn point_edge_plane(s: &mut Session, p: &Value) -> Result<Value> {
    point_of_picks(s, p, "construct.point.edge_plane")
}

fn point_along(s: &mut Session, p: &Value) -> Result<Value> {
    point_of_picks(s, p, "construct.point.along_path")
}

/// The most points a point at their average takes; the same number as the `max` of
/// `PointAverageParams::points` in `crate::schema::construct`.
const MAX_AVERAGE_POINTS: usize = 1000;

fn point_average(s: &mut Session, p: &Value) -> Result<Value> {
    point_of_picks(s, p, "construct.point.average")
}

/// The points of a point at their average, read and checked as `construct.point.average` reads
/// them, with their picks named in `st`.
fn average_points(s: &Session, cmd: &str, p: &Value, st: &solidcraft_doc::ModelState) -> Result<Vec<GeoRef>> {
    let Some(list) = p.get("points").and_then(Value::as_array) else {
        return Err(bad(cmd, format!("`points` is required: a list of two or more of {REF}")));
    };
    if list.len() < 2 {
        return Err(bad(cmd, "`points` needs two or more points"));
    }
    if list.len() > MAX_AVERAGE_POINTS {
        return Err(bad(cmd, format!("`points` takes at most {MAX_AVERAGE_POINTS} points")));
    }
    list.iter().map(|v| geo_in(s, Some(v), cmd, "points", st)).collect()
}

/// The extremum command a method of `construct.extremum` names.
fn extremum_method(method: &str) -> Option<&'static str> {
    Some(match method {
        "linear" => "construct.extremum.linear",
        "cylindrical" => "construct.extremum.cylindrical",
        "spherical" => "construct.extremum.spherical",
        _ => return None,
    })
}

/// `construct.extremum`: the method named, with `with`, as one undo step; the method in the reply.
fn extremum_tool(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "construct.extremum";
    let method = p
        .get("method")
        .and_then(Value::as_str)
        .and_then(extremum_method)
        .ok_or_else(|| bad(cmd, "`method` must be linear, cylindrical or spherical"))?;
    let with = p.get("with").cloned().unwrap_or_else(|| Value::Object(serde_json::Map::new()));
    let spec = super::find_command(method).ok_or_else(|| bad(cmd, format!("no command `{method}`")))?;
    let mut reply = spec.run_nested(s, &with)?;
    if let Value::Object(m) = &mut reply {
        m.insert("method".into(), Value::String(method.into()));
    }
    Ok(reply)
}

fn extremum_linear(s: &mut Session, p: &Value) -> Result<Value> {
    point_of_picks(s, p, "construct.extremum.linear")
}

fn extremum_cylindrical(s: &mut Session, p: &Value) -> Result<Value> {
    point_of_picks(s, p, "construct.extremum.cylindrical")
}

fn extremum_spherical(s: &mut Session, p: &Value) -> Result<Value> {
    point_of_picks(s, p, "construct.extremum.spherical")
}

/// The most parts an extremum searches; the same number as the `max` of each extremum
/// command's `of` in `crate::schema::construct`.
const MAX_EXTREMUM_PARTS: usize = 1000;

/// `end` of an extremum: max (the default) or min.
fn end_param(v: Option<&Value>, cmd: &str, what: &str) -> Result<End> {
    match v {
        None | Some(Value::Null) => Ok(End::Max),
        Some(v) => match v.as_str() {
            Some("max") => Ok(End::Max),
            Some("min") => Ok(End::Min),
            _ => Err(bad(cmd, format!("`{what}` must be max or min"))),
        },
    }
}

/// The way a direction pointed when it was picked, saved for a body edge or face, whose own
/// direction a rebuild can turn round; `None` for any other reference, which keeps its way.
fn sense_of(s: &Session, g: &GeoRef, st: &solidcraft_doc::ModelState, cmd: &str) -> Result<Option<Vec3>> {
    if !matches!(g, GeoRef::Edge { .. } | GeoRef::Face { .. } | GeoRef::PlacedEdge { .. }) {
        return Ok(None);
    }
    let vals = s.doc.evaluation_values();
    solidcraft_doc::construct::extremum_direction(&s.doc, &vals, st, g).map(Some).map_err(|e| bad(cmd, e.to_string()))
}

/// What an extremum searches, read from `of`: a body by name, or faces and edges.
fn extremum_parts(s: &Session, cmd: &str, p: &Value, st: &solidcraft_doc::ModelState) -> Result<Vec<GeoRef>> {
    let Some(list) = p.get("of").and_then(Value::as_array) else {
        return Err(bad(cmd, "`of` is required: a list of {body: name} or face and edge references, on one body"));
    };
    if list.is_empty() {
        return Err(bad(cmd, "`of` needs a body, or faces or edges of one"));
    }
    if list.len() > MAX_EXTREMUM_PARTS {
        return Err(bad(cmd, format!("`of` takes at most {MAX_EXTREMUM_PARTS} parts")));
    }
    list.iter()
        .map(|v| match crate::schema::types::ExtremumPartParam::body(v) {
            Some(name) => match st.body(name) {
                Some(b) if b.body.is_mesh() => {
                    Err(bad(cmd, format!("`{name}` is a mesh body, which has no faces; use Convert Mesh to make it a solid first")))
                }
                Some(_) => Ok(GeoRef::Body { body: solidcraft_doc::BodyName(name.to_string()) }),
                None => Err(bad(cmd, format!("no body `{name}`"))),
            },
            None => geo_in(s, Some(v), cmd, "of", st),
        })
        .collect()
}

/// An extremum point, read from an extremum command's parameters, with its picks named in `st`.
/// Edited from the feature `editing`, a direction it already took keeps the way it was picked.
fn extremum_def(s: &Session, cmd: &str, p: &Value, st: &solidcraft_doc::ModelState, editing: Option<u64>) -> Result<PointDef> {
    let of = extremum_parts(s, cmd, p, st)?;
    let pick = |key: &str| geo_in(s, p.get(key), cmd, key, st);
    let end = || end_param(p.get("end"), cmd, "end");
    let (measure, most) = match cmd {
        "construct.extremum.linear" => {
            let dir = pick("direction")?;
            let sense = sense_of(s, &dir, st, cmd)?;
            (Extremum::Along { dir, end: end()?, sense }, 2)
        }
        "construct.extremum.cylindrical" => (Extremum::FromAxis { axis: pick("axis")?, end: end()? }, 3),
        _ => (Extremum::FromPoint { centre: pick("centre")?, end: end()? }, 3),
    };
    let list = match p.get("then") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(list)) => list.clone(),
        Some(_) => return Err(bad(cmd, "`then` must be a list of {dir, end?}")),
    };
    if list.len() > most {
        return Err(bad(cmd, format!("`then` takes at most {most} directions here: after them one point is left")));
    }
    let then = list
        .iter()
        .map(|t| {
            let dir = geo_in(s, t.get("dir"), cmd, "then", st)?;
            let sense = sense_of(s, &dir, st, cmd)?;
            Ok(Toward { dir, end: end_param(t.get("end"), cmd, "then end")?, sense })
        })
        .collect::<Result<Vec<_>>>()?;
    let mut def = PointDef::Extremum { of, measure, then };
    if let Some(FeatureKind::ConstructionPoint { def: was, .. }) = editing.and_then(|id| s.doc.feature(id)).map(|f| &f.kind) {
        def.keep_senses(was);
    }
    Ok(def)
}

/// The construction points, read from `cmd`'s parameters as that command reads them (`None`:
/// `cmd` makes no point). Shared by the constructors and the world-to-authoring-frame boundary,
/// which maps an edit's saved references once (`frames`).
pub(crate) fn picked_point(s: &Session, cmd: &str, p: &Value) -> Result<Option<PointDef>> {
    picked_point_in(s, cmd, p, &*pick_names(s)?)
}

/// [`picked_point`], with its picked faces and edges named in `st`. The frame boundary names an
/// edit's world picks in the world, where they lie, before it moves them into the component's
/// frame ([`pick_names`]).
pub(crate) fn picked_point_in(s: &Session, cmd: &str, p: &Value, st: &solidcraft_doc::ModelState) -> Result<Option<PointDef>> {
    let pick = |key: &str| geo_in(s, p.get(key), cmd, key, st);
    Ok(Some(match cmd {
        "construct.point.vertex" => PointDef::At { point: pick("point")? },
        "construct.point.two_edges" => PointDef::TwoEdges { a: pick("a")?, b: pick("b")? },
        "construct.point.three_planes" => PointDef::ThreePlanes { a: pick("a")?, b: pick("b")?, c: pick("c")? },
        "construct.point.center" => PointDef::Center { of: pick("of")? },
        "construct.point.edge_plane" => {
            PointDef::EdgeAndPlane { edge: pick("edge")?, plane: pick("plane")?, other_side: flag_param(p, "other_side", cmd)? }
        }
        "construct.point.along_path" => PointDef::AlongPath { path: pick("path")?, t: t_param(s, p, cmd)?, chain: chain_param(p, cmd)? },
        "construct.point.average" => PointDef::Average { points: average_points(s, cmd, p, st)? },
        "construct.extremum.linear" | "construct.extremum.cylindrical" | "construct.extremum.spherical" => extremum_def(s, cmd, p, st, s.redefining)?,
        _ => return Ok(None),
    }))
}

/// Where an extremum command's point ties, as world geometry a form can show: the points that
/// tie, and the edges, the outlines of the faces and the circles that tie, each as a polyline.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExtremumTie {
    pub points: Vec<Vec3>,
    pub lines: Vec<Vec<Vec3>>,
}

/// What an extremum command's parameters ask, read from the design as it is: its own copy, so a
/// form can have it answered on another thread ([`ExtremumQuestion::tie`]).
#[derive(Clone)]
pub struct ExtremumQuestion {
    doc: std::sync::Arc<solidcraft_doc::Document>,
    state: std::sync::Arc<solidcraft_doc::ModelState>,
    def: PointDef,
}

/// The question an extremum command's parameters ask ([`ExtremumQuestion`]); `None` where they do
/// not make an extremum. `editing`: the extremum they edit.
pub fn extremum_question(s: &Session, cmd: &str, p: &Value, editing: Option<u64>) -> Option<ExtremumQuestion> {
    let state = pick_names(s).ok()?;
    let def = extremum_def(s, cmd, p, &state, editing).ok()?;
    Some(ExtremumQuestion { doc: s.doc.clone(), state, def })
}

impl ExtremumQuestion {
    /// The tie that is left ([`ExtremumTie`]); `None` where one point is, or where the model
    /// cannot answer.
    pub fn tie(&self) -> Option<ExtremumTie> {
        let vals = self.doc.evaluation_values();
        let reached = solidcraft_doc::construct::extremum_reach(&self.doc, &vals, &self.state, &self.def).ok()?;
        if reached.extreme.point().is_some() {
            return None;
        }
        let body = &reached.body.body;
        let size = body.size();
        let tol = if size.is_finite() { (size * 1e-3).max(1e-3) } else { 1e-3 };
        let edges = body.edge_polylines(tol).unwrap_or_default();
        let mut tie = ExtremumTie::default();
        for t in &reached.extreme.touches {
            use solidcraft_kernel::ExtremeTouch as T;
            match t {
                T::Vertex { point, .. } | T::EdgePoint { point, .. } | T::FacePoint { point, .. } => tie.points.push(*point),
                T::Edge { edge } => tie.lines.extend(edges.get(*edge).cloned()),
                T::Face { face } => {
                    tie.lines.extend(solidcraft_kernel::face_edge_indices(body, *face).into_iter().filter_map(|e| edges.get(e).cloned()));
                }
                T::Ring { face, centre, axis, radius } => {
                    tie.lines.extend(ring_on_face(body, *face, *centre, *axis, *radius));
                }
            }
        }
        Some(tie)
    }
}

/// How many steps a tied circle is drawn in: fine ones where its face holds too little of it for
/// the first.
const RING_STEPS: [u16; 2] = [180, 7200];

/// The stretches of the circle of `radius` about `centre` square to `axis` that lie on face
/// `face`, each a polyline: a circle ties only where its face is. The whole circle where even
/// the fine steps find none (a stretch under a tenth of a degree), so a tie is never left
/// unmarked.
fn ring_on_face(body: &solidcraft_kernel::Body, face: usize, centre: Vec3, axis: Vec3, radius: f64) -> Vec<Vec<Vec3>> {
    let near = (body.size() * 1e-6).clamp(1e-5, 1e-2);
    let on = |p: &Vec3| matches!(body.point_lies_on_face(face, *p, near), Ok(Some(_)));
    let circle = |steps: u16| cad_geom::circle_points::circle_outline(centre, axis, radius, steps);
    for steps in RING_STEPS {
        let there: Vec<(Vec3, bool)> = circle(steps).into_iter().map(|p| (p, on(&p))).collect();
        let stretches: Vec<Vec<Vec3>> =
            there.split(|(_, on)| !on).filter(|part| part.len() > 1).map(|part| part.iter().map(|(p, _)| *p).collect()).collect();
        if !stretches.is_empty() {
            return stretches;
        }
    }
    vec![circle(RING_STEPS[0])]
}

/// Whether the picks of `construct.point.edge_plane` in `p`, given in the world, cross at two
/// points, so that `other_side` chooses between them (#33741). `component` is the point's own: the
/// picks go into its frame, as they do when the point is made, so a plane by name is its plane.
pub fn point_has_other_side(s: &Session, p: &Value, component: u64) -> bool {
    crossing_twice(s, p, component).unwrap_or(false)
}

fn crossing_twice(s: &Session, p: &Value, component: u64) -> Option<bool> {
    use solidcraft_doc::construct::has_other_side;
    let world = s.world_state().ok()?;
    let def = picked_point_in(s, "construct.point.edge_plane", p, &world).ok()??;
    let doc = s.placed_document();
    if component == 0 {
        return Some(has_other_side(&doc, &world, 0, &def));
    }
    let frame = if component == s.active_component { s.active_component_frame() } else { doc.component_transform(component) };
    let mut kind = FeatureKind::ConstructionPoint { def };
    kind.transform_geometry(&solidcraft_doc::mat_inverse(&frame)?);
    let FeatureKind::ConstructionPoint { def } = &kind else { return None };
    let model = s.model.state();
    let seen = solidcraft_doc::state_in_frame_at(&doc, &model, component, frame).ok()?;
    Some(has_other_side(&doc, &seen, component, def))
}

/// A point made of picks as its command and saved references, each under the parameter of the
/// command that takes it ([`picked_point`] backwards). A point at the average of points gives
/// each of its points under `points`, in order: that parameter is a list. `None`: a point along
/// a path, which has its own form.
pub fn picked_point_refs(def: &PointDef) -> Option<(&'static str, Vec<(&'static str, &GeoRef)>)> {
    Some(match def {
        PointDef::At { point } => ("construct.point.vertex", vec![("point", point)]),
        PointDef::TwoEdges { a, b } => ("construct.point.two_edges", vec![("a", a), ("b", b)]),
        PointDef::ThreePlanes { a, b, c } => ("construct.point.three_planes", vec![("a", a), ("b", b), ("c", c)]),
        PointDef::Center { of } => ("construct.point.center", vec![("of", of)]),
        PointDef::EdgeAndPlane { edge, plane, .. } => ("construct.point.edge_plane", vec![("edge", edge), ("plane", plane)]),
        PointDef::Average { points } => ("construct.point.average", points.iter().map(|p| ("points", p)).collect()),
        PointDef::AlongPath { .. } | PointDef::Extremum { .. } => return None,
    })
}

fn plane_mid(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "construct.plane.midplane";
    let (a, b) = (pick_ref(s, p.get("a"), cmd, "a")?, pick_ref(s, p.get("b"), cmd, "b")?);
    plane(s, p, PlaneRef::Midplane { a: Box::new(a), b: Box::new(b), old_frame: false })
}

fn plane_edges(s: &mut Session, p: &Value) -> Result<Value> {
    plane_of_picks(s, p, "construct.plane.two_edges")
}

fn plane_axis_point(s: &mut Session, p: &Value) -> Result<Value> {
    plane_of_picks(s, p, "construct.plane.axis_point")
}

fn plane_points(s: &mut Session, p: &Value) -> Result<Value> {
    plane_of_picks(s, p, "construct.plane.three_points")
}

fn plane_of_picks(s: &mut Session, p: &Value, cmd: &str) -> Result<Value> {
    let made = picked_plane(s, cmd, p)?.ok_or_else(|| bad(cmd, "not a plane made of picks"))?;
    plane(s, p, made)
}

/// The construction planes made of picks alone, read from `cmd`'s parameters as that command
/// reads them (`None`: `cmd` makes no such plane). Shared by the constructors and the
/// world-to-authoring-frame boundary, which maps an edit's saved references once (`frames`).
pub(crate) fn picked_plane(s: &Session, cmd: &str, p: &Value) -> Result<Option<PlaneRef>> {
    picked_plane_in(s, cmd, p, &*pick_names(s)?)
}

/// [`picked_plane`], with its picks named in `st`, as [`picked_point_in`].
pub(crate) fn picked_plane_in(s: &Session, cmd: &str, p: &Value, st: &solidcraft_doc::ModelState) -> Result<Option<PlaneRef>> {
    let pick = |key: &str| geo_in(s, p.get(key), cmd, key, st).map(Box::new);
    Ok(Some(match cmd {
        "construct.plane.two_edges" => PlaneRef::TwoEdges { a: pick("a")?, b: pick("b")? },
        "construct.plane.axis_point" => PlaneRef::AxisPoint { axis: pick("axis")?, point: pick("point")? },
        "construct.plane.three_points" => PlaneRef::ThreePoints { a: pick("a")?, b: pick("b")?, c: pick("c")? },
        "construct.plane.perpendicular" => PlaneRef::Perpendicular { plane: pick("plane")?, line: pick("line")? },
        "construct.plane.square_to_line" => PlaneRef::SquareToLine { line: pick("line")?, point: pick("point")? },
        _ => return Ok(None),
    }))
}

/// A plane made of picks as its command and saved references, each under the parameter of
/// the command that takes it ([`picked_plane`] backwards; `None`: not such a plane). Edit
/// Feature fills the command's form from it.
pub fn picked_plane_refs(plane: &PlaneRef) -> Option<(&'static str, Vec<(&'static str, &GeoRef)>)> {
    Some(match plane {
        PlaneRef::TwoEdges { a, b } => ("construct.plane.two_edges", vec![("a", &**a), ("b", &**b)]),
        PlaneRef::AxisPoint { axis, point } => ("construct.plane.axis_point", vec![("axis", &**axis), ("point", &**point)]),
        PlaneRef::ThreePoints { a, b, c } => ("construct.plane.three_points", vec![("a", &**a), ("b", &**b), ("c", &**c)]),
        PlaneRef::Perpendicular { plane, line } => ("construct.plane.perpendicular", vec![("plane", &**plane), ("line", &**line)]),
        PlaneRef::SquareToLine { line, point } => ("construct.plane.square_to_line", vec![("line", &**line), ("point", &**point)]),
        _ => return None,
    })
}

/// The construction axes, read from `cmd`'s parameters as that command reads them, with their
/// picks named in `st` (`None`: `cmd` makes no axis). The world-to-authoring-frame boundary maps
/// an edit's saved references once with it (`frames`), as [`picked_point_in`] does.
pub(crate) fn picked_axis_in(s: &Session, cmd: &str, p: &Value, st: &solidcraft_doc::ModelState) -> Result<Option<AxisDef>> {
    let pick = |key: &str| geo_in(s, p.get(key), cmd, key, st);
    Ok(Some(match cmd {
        "construct.axis.through_cylinder" => AxisDef::ThroughFace { face: pick("face")? },
        "construct.axis.normal_to_face" => AxisDef::NormalToFace { face: pick("face")?, point: pick("point")? },
        "construct.axis.two_planes" => AxisDef::TwoPlanes { a: pick("a")?, b: pick("b")? },
        "construct.axis.two_points" => AxisDef::TwoPoints { a: pick("a")?, b: pick("b")? },
        "construct.axis.edge" => AxisDef::Edge { edge: pick("edge")? },
        _ => return Ok(None),
    }))
}

/// An axis as its command and saved references, each under the parameter of the command that
/// takes it. Edit Feature fills the command's form from it; every kind of axis is made of picks.
pub fn picked_axis_refs(def: &AxisDef) -> (&'static str, Vec<(&'static str, &GeoRef)>) {
    match def {
        AxisDef::ThroughFace { face } => ("construct.axis.through_cylinder", vec![("face", face)]),
        AxisDef::NormalToFace { face, point } => ("construct.axis.normal_to_face", vec![("face", face), ("point", point)]),
        AxisDef::TwoPlanes { a, b } => ("construct.axis.two_planes", vec![("a", a), ("b", b)]),
        AxisDef::TwoPoints { a, b } => ("construct.axis.two_points", vec![("a", a), ("b", b)]),
        AxisDef::Edge { edge } => ("construct.axis.edge", vec![("edge", edge)]),
    }
}

fn plane_tangent(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "construct.plane.tangent";
    let face = pick_ref(s, p.get("face"), cmd, "face")?;
    let at = match (opt_vec3(cmd, p, "at")?, &face) {
        // Where it touches is read where the face is, as the face pick is (`geo_in`).
        (Some(a), _) => match p.get("face").map(geo_form) {
            Some(Ok(GeoForm::Face(picked))) => crate::frames::pending_pick_frame(s, picked).map_or(a, |m| solidcraft_doc::apply_point(&m, a)),
            _ => a,
        },
        (None, GeoRef::Face { at, .. }) => *at,
        _ => return Err(bad(cmd, "`at` is required: where the plane touches the face")),
    };
    let reference = match p.get("reference").filter(|v| !v.is_null()) {
        Some(_) => Some(Box::new(pick_ref(s, p.get("reference"), cmd, "reference")?)),
        None => None,
    };
    let angle = match p.get("angle").filter(|v| !v.is_null()) {
        Some(_) if reference.is_none() => return Err(bad(cmd, "`angle` turns the plane from a `reference`: give one")),
        Some(_) => {
            let angle = req_expr(cmd, p, "angle")?;
            check_expr(s, &angle, solidcraft_doc::expr::Kind::Angle, cmd, "angle")?;
            Some(angle)
        }
        None => None,
    };
    // A point, found again on each evaluation, places the plane where it is (#26900).
    let point = match p.get("point").filter(|v| !v.is_null()) {
        Some(_) if reference.is_some() => {
            return Err(bad(
                cmd,
                "`point` (At point) places the plane where it touches and `reference` (Reference plane) turns it: give one or the other",
            ));
        }
        Some(_) => Some(Box::new(pick_ref(s, p.get("point"), cmd, "point")?)),
        None => None,
    };
    plane(s, p, PlaneRef::Tangent { face: Box::new(face), at, reference, angle, point })
}

fn plane_along(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "construct.plane.along_path";
    let path = pick_ref(s, p.get("path"), cmd, "path")?;
    let t = t_param(s, p, cmd)?;
    let chain = chain_param(p, cmd)?;
    let lie_along = match p.get("orientation") {
        None | Some(Value::Null) => false,
        Some(Value::String(o)) if o == "across" => false,
        Some(Value::String(o)) if o == "along" => true,
        Some(_) => return Err(bad(cmd, "`orientation` must be \"across\" or \"along\"")),
    };
    plane(s, p, PlaneRef::AlongPath { path: Box::new(path), t, chain, lie_along })
}

fn plane_perpendicular(s: &mut Session, p: &Value) -> Result<Value> {
    plane_of_picks(s, p, "construct.plane.perpendicular")
}

fn plane_square_to_line(s: &mut Session, p: &Value) -> Result<Value> {
    plane_of_picks(s, p, "construct.plane.square_to_line")
}
