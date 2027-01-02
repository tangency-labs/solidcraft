//! SOLID ▸ CONSTRUCT: construction axes, points and the planes built from model geometry.
//!
//! References are given as `{face: [x,y,z]}`, `{edge: [x,y,z]}`, `{vertex: [x,y,z]}`,
//! `{point: [x,y,z]}`, `{plane: XY|name|{origin, normal}}`, `{axis: X|Y|Z|name}`,
//! `{construct_point: name}`, `{sketch, point}` or `{sketch, curve}`, or as a tagged
//! `GeoRef` (`{"type": "edge", "at": …}`). Picked faces and edges are stored with their
//! persistent names.

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::construct::{AxisDef, DatumItem, GeoRef, PointDef};
use solidcraft_doc::{FeatureKind, PlaneRef};

use super::CommandSpec;
use super::features::{add_feature, check_expr, plane_param, sketch_id};
use crate::params::{bad, opt_vec3, req_expr, str_, vec3};
use crate::schema::construct::{
    AxisEdgeParams, AxisNormalToFaceParams, AxisThroughCylinderParams, AxisTwoPlanesParams, AxisTwoPointsParams, MidplaneParams,
    PlaneAlongPathParams, PlaneAxisPointParams, PlaneBestFitParams, PlaneBestFitResult, PlanePerpendicularParams, PlaneSquareToLineParams,
    PlaneTangentParams, PlaneThreePointsParams, PlaneTwoEdgesParams, PointAlongPathParams, PointAverageParams, PointCenterParams,
    PointEdgePlaneParams, PointThreePlanesParams, PointTwoEdgesParams, PointVertexParams,
};
use crate::schema::features::FeatureResult;
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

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
const PLANE_TWO_EDGES_CONTRACT: TypedContract<PlaneTwoEdgesParams> = TypedContract::new();
const PLANE_AXIS_POINT_CONTRACT: TypedContract<PlaneAxisPointParams> = TypedContract::new();
const PLANE_BEST_FIT_CONTRACT: TypedContract<PlaneBestFitParams> = TypedContract::new();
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
        .params("face: ref (a face, or a construction or origin plane, #23006); point?: ref (the axis goes through it, square to the face or plane; default: the middle of the face, for a flat face of a body); reverse?: bool (Reverse direction: the axis points the other way; default false); name?"),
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
        .params("of: ref (circular edge, sketch circle or arc, sphere or torus face, or a flat face whose outer edge is one circle); name?"),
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
    CommandSpec::new("construct.plane.midplane", "Midplane", crate::checked!("construct.plane.midplane", plane_mid)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("plane_midplane")
        .contract(&PLANE_MIDPLANE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("attachment?: as sketch.create (applied after reverse); a, b: plane or planar face refs (halfway between; bisecting when they meet at an angle); other_bisector?: bool (planes that meet: halve the larger angle between them, not the smaller; default false); reverse?: bool (Reverse normal: the plane faces the other way, in the same place; default false); name?"),
    CommandSpec::new("construct.plane.two_edges", "Plane Through Two Edges", crate::checked!("construct.plane.two_edges", plane_edges)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("plane_two_edges")
        .contract(&PLANE_TWO_EDGES_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("attachment?: as sketch.create (applied after reverse); a, b: straight edge or line refs in one plane; reverse?: bool (Reverse normal: the plane faces the other way, in the same place; default false); name?"),
    CommandSpec::new("construct.plane.axis_point", "Plane Through Axis And Point", crate::checked!("construct.plane.axis_point", plane_axis_point)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("plane_axis_point")
        .contract(&PLANE_AXIS_POINT_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("attachment?: as sketch.create (applied after reverse); axis: origin axis, construction axis, straight edge or sketch line ref; point: off-axis point ref; reverse?: bool (Reverse normal: the plane faces the other way, in the same place; default false); name?"),
    CommandSpec::new("construct.plane.three_points", "Plane Through Three Points", crate::checked!("construct.plane.three_points", plane_points)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("plane_three_points")
        .contract(&PLANE_THREE_POINTS_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("attachment?: as sketch.create (applied after reverse); a, b, c: point refs; reverse?: bool (Reverse normal: the plane faces the other way, in the same place; default false); name?"),
    CommandSpec::new("construct.plane.best_fit", "Best-Fit Plane", crate::checked!("construct.plane.best_fit", plane_best_fit)).begins_edit()
        .icon("plane_three_points")
        .contract(&PLANE_BEST_FIT_CONTRACT)
        .output(output_schema_for::<PlaneBestFitResult>)
        .params("attachment?: as sketch.create (applied after reverse); points: three or more scan points {cloud: id or name, point: [x,y,z]} (the shown point nearest there) or point refs, not all on one line; reverse?: bool (Reverse normal: the plane faces the other way, in the same place; default false); name? → also points, rms, largest: how many points, and the root mean square and the largest of their distances from the plane in mm"),
    CommandSpec::new("construct.plane.tangent", "Tangent Plane", crate::checked!("construct.plane.tangent", plane_tangent)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("plane_tangent")
        .contract(&PLANE_TANGENT_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("attachment?: as sketch.create (applied after reverse); face: ref (any face: a cylinder, cone, sphere or torus, or another curved face such as a loft's, a sweep's or a patch's); at?: [x,y,z] where it touches (the point of the face nearest it; default: the face pick; with `point`, only kept as the face pick); reference?: plane or planar face ref (on a cylinder, cone, sphere or torus only: the plane touches where the face turns towards it: parallel to it, on the side of `at`; or, for a cylinder, the face of a second cylinder with a parallel axis: the plane touches both, on the picked sides); angle?: expr (with a plane or planar face as reference, default 0 deg: turned that far about the face's axis; not on a sphere); point?: point ref (a construction point, sketch point or vertex, found again on each change: the plane touches where it is, on the face or a face joined smoothly to it, so it follows the point round a smooth side; a point off those faces is refused; not with reference); reverse?: bool (Reverse normal: the plane faces the other way, in the same place; default false); name?"),
    CommandSpec::new("construct.plane.along_path", "Plane Along Path", crate::checked!("construct.plane.along_path", plane_along)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("plane_along_path")
        .contract(&PLANE_ALONG_PATH_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("attachment?: as sketch.create (applied after reverse); path: edge or sketch curve ref; t: expr, 0…1 along it (default 0.5); distance?: length expr (goes on from t by this length along the path; negative: back towards its start); chain?: bool (the path runs along its whole tangent chain, an edge's or a sketch curve's; default false); orientation?: \"across\" | \"along\" (across, the default, is square to the path there; along holds the path's tangent, square to the path's own plane, against an upright wall beside a body's edge); reverse?: bool (Reverse normal: the plane faces the other way, in the same place; default false); name?"),
    CommandSpec::new("construct.plane.perpendicular", "Perpendicular Plane", crate::checked!("construct.plane.perpendicular", plane_perpendicular)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("plane_perpendicular")
        .contract(&PLANE_PERPENDICULAR_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(
            "attachment?: as sketch.create (applied after reverse); plane: plane or planar face ref; line: straight edge, sketch line or axis ref; reverse?: bool (Reverse normal: the plane faces the other way, in the same place; default false); name? The plane holds the line and is square to the plane",
        ),
    CommandSpec::new("construct.plane.square_to_line", "Plane Through Point, Square To Line", crate::checked!("construct.plane.square_to_line", plane_square_to_line))
        .at("SOLID", "CONSTRUCT")
        .icon("plane_square_to_line")
        .contract(&PLANE_SQUARE_TO_LINE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(
            "attachment?: as sketch.create (applied after reverse); line: straight edge, sketch line or axis ref; point: vertex, sketch point, construction point or fixed point; distance?: length expr (moves the plane from the point along the line; negative: the other way); reverse?: bool (Reverse normal: the plane faces the other way, in the same place; default false); name? The plane passes through the point and is square to the line",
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
        let g = read_geo(s, Some(v), cmd, "axis", &state, true)?;
        let line = solidcraft_doc::construct::coil_model_axis(&state, &g);
        (placed_edge_of_pick(s, &state, g), line)
    } else {
        let g = read_geo(s, Some(v), cmd, "axis", &state, true)?;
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

/// Refuse a saved reference whose point (or any other real number) a design file cannot hold: more
/// than [`solidcraft_doc::format::MAX_REAL`] either way. A reference finds its face or edge by its
/// name wherever the point is, so such a reference was taken, saved into the feature, and the
/// design then did not open again. Whole numbers (ids, paths) are not real numbers and are left.
fn refuse_point_beyond_the_file(g: &GeoRef) -> std::result::Result<(), String> {
    fn walk(v: &Value, at: &mut String) -> std::result::Result<(), String> {
        match v {
            Value::Number(n) => match n.as_f64().filter(|x| n.is_f64() && !(x.is_finite() && x.abs() <= solidcraft_doc::format::MAX_REAL)) {
                Some(x) => Err(format!(
                    "`{}` is {x:e}, past what a design file holds ({:e} either way); a design with it would not open again",
                    at.trim_start_matches('.'),
                    solidcraft_doc::format::MAX_REAL
                )),
                None => Ok(()),
            },
            Value::Array(a) => a.iter().enumerate().try_for_each(|(i, x)| {
                let n = at.len();
                at.push_str(&format!("[{i}]"));
                let r = walk(x, at);
                at.truncate(n);
                r
            }),
            Value::Object(o) => o.iter().try_for_each(|(k, x)| {
                let n = at.len();
                at.push('.');
                at.push_str(k);
                let r = walk(x, at);
                at.truncate(n);
                r
            }),
            _ => Ok(()),
        }
    }
    walk(&serde_json::to_value(g).map_err(|e| e.to_string())?, &mut String::new())
}

/// The form [`geo`] reads `v` as. The first that fits wins, in this order: `type` (read whole), a
/// point at `face`, `edge` or `vertex`, `sketch` (whatever else it has), a point at `point`,
/// `plane` (whatever it holds), `axis` and `construct_point` as text, and a bare string.
pub(crate) fn geo_form(v: &Value) -> std::result::Result<GeoForm<'_>, GeoFormError> {
    let p3 = |k: &str| v.get(k).and_then(vec3);
    Ok(if v.get("type").is_some() {
        let saved = serde_json::from_value::<GeoRef>(v.clone()).map_err(|e| GeoFormError::Saved(e.to_string()))?;
        if matches!(saved, GeoRef::CloudPoint { .. }) {
            return Err(GeoFormError::Saved("only construct.plane.best_fit takes a scan point".into()));
        }
        refuse_point_beyond_the_file(&saved).map_err(GeoFormError::Saved)?;
        GeoForm::Saved(saved)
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
pub(super) fn geo_in(s: &Session, v: Option<&Value>, cmd: &str, what: &str, st: &solidcraft_doc::ModelState) -> Result<GeoRef> {
    read_geo(s, v, cmd, what, st, false)
}

/// [`geo_in`]; with `keep_shared`, a picked edge keeps a name that other placements of its part
/// share too: the caller tells them apart, or always has gone by the name.
fn read_geo(s: &Session, v: Option<&Value>, cmd: &str, what: &str, st: &solidcraft_doc::ModelState, keep_shared: bool) -> Result<GeoRef> {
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
    let new_pick = g.is_unnamed_edge_or_corner();
    // A face picked on a body is named on that body: the cut faces of a split body share a
    // name, and the body says which half was picked (#31340).
    g.name_picks_on(st, v.get("body").and_then(Value::as_str));
    // The placements of a component share their edge names: a pick its names would not keep on its
    // own placement goes by its place. Names saved before stay: their pick may have moved since.
    if new_pick && !keep_shared && !s.doc.occurrences.is_empty() && solidcraft_doc::is_identity(&s.active_component_frame()) {
        g.drop_names_of_another_placement(st, &s.model.state());
    }
    // Given no body, a face both halves of a split hold at the point is not guessed (#31340):
    // an offset or a midplane goes the way the half's face points. A tangent plane is the one
    // plane both halves' faces lie on, whichever is picked (#31138).
    let meeting = g.face_bodies(st);
    if let [first, _, ..] = meeting.as_slice() {
        let source = |body: &str| st.body(body).map(solidcraft_doc::ModelBody::definition_name);
        let one_part = meeting.iter().all(|body| source(body) == source(first));
        if one_part && (cmd == "construct.plane.tangent" || g.faces_point_one_way(st, &meeting)) {
            // Placements of one component lie on each other with the same face: it goes by its
            // place, which is right on whichever of them stays there.
            let face = match &mut g {
                GeoRef::Snap { of, .. } => &mut **of,
                picked => picked,
            };
            if let GeoRef::Face { name, .. } = face {
                *name = None;
            }
        } else if cmd != "construct.plane.tangent" {
            return Err(bad(cmd, format!("faces of several bodies meet at `{what}` ({}): name one with `body`", meeting.join(", "))));
        }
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

/// `distance` of a plane along a path or square to a line: how far on it goes, when given (#14695).
fn distance_param(s: &Session, p: &Value, cmd: &str) -> Result<Option<solidcraft_doc::Expr>> {
    if p.get("distance").is_none_or(Value::is_null) {
        return Ok(None);
    }
    let distance = req_expr(cmd, p, "distance")?;
    check_expr(s, &distance, solidcraft_doc::expr::Kind::Length, cmd, "distance")?;
    Ok(Some(distance))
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

/// Attach to a support already in the author's coordinates. As with other construction
/// geometry, name the picks where they were made before moving them into that frame.
pub(super) fn attach(s: &Session, p: &Value, cmd: &str, plane: &mut PlaneRef) -> Result<()> {
    use crate::schema::construct::{AttachmentAxis, AttachmentParams};
    use solidcraft_doc::construct::{AttachmentDirection, PlaneAttachment};
    let Some(value) = p.get("attachment").filter(|v| !v.is_null()) else { return Ok(()) };
    let input: AttachmentParams = crate::schema::path_de::deserialize_value(value).map_err(|e| {
        let at = if e.path().is_empty() { String::new() } else { format!("{}: ", e.path()) };
        bad(cmd, format!("attachment: {at}{}", e.inner()))
    })?;
    // frames maps the support of a sketch or edited plane, but never these independent picks.
    let frame = s.active_component_frame();
    let moved = s.active_component != 0 && !solidcraft_doc::is_identity(&frame);
    let names = if moved { s.world_state()? } else { s.model.state() };
    let pick = |g: &crate::schema::types::GeoRefParam, key: &str| geo_in(s, Some(&g.0), cmd, key, &names);
    let direction = match (&input.along, &input.toward) {
        (Some(_), Some(_)) => return Err(bad(cmd, "choose either attachment.along or attachment.toward")),
        (Some(g), None) => Some(AttachmentDirection::Along(pick(g, "attachment.along")?)),
        (None, Some(g)) => Some(AttachmentDirection::Toward(pick(g, "attachment.toward")?)),
        (None, None) if input.axis.is_some() => return Err(bad(cmd, "attachment.axis needs along or toward")),
        (None, None) => None,
    };
    let mut attachment = PlaneAttachment {
        origin: input.origin.as_ref().map(|g| pick(g, "attachment.origin")).transpose()?,
        direction,
        align_y: input.axis == Some(AttachmentAxis::Y),
        offset: input.offset.map(|xyz| xyz.map(|e| s.doc.with_design_unit(&e.0, solidcraft_doc::expr::Kind::Length).into())),
        rotation: input.rotation.map(|xyz| xyz.map(|e| e.0)),
    };
    if attachment.refs().next().is_none() && attachment.offset.is_none() && attachment.rotation.is_none() {
        return Err(bad(cmd, "give an attachment origin, direction, offset or rotation"));
    }
    if moved {
        let inv = solidcraft_doc::mat_inverse(&frame).ok_or_else(|| bad(cmd, "invalid component frame"))?;
        attachment.transform_geometry(&inv);
    }
    *plane = PlaneRef::Attached { base: Box::new(plane.clone()), attachment: Box::new(attachment) };
    Ok(())
}

/// A construction command's reference, as [`geo`] reads it, with its picks named in
/// [`pick_names`].
pub(super) fn pick_ref(s: &Session, v: Option<&Value>, cmd: &str, what: &str) -> Result<GeoRef> {
    geo_in(s, v, cmd, what, &*pick_names(s)?)
}

/// The model a construction command names its picks in: the world, where they lie, whichever
/// component is active. They keep that name where the feature then goes into a moved component's
/// frame (`component::to_active_frame`, #30211). Named in the unmoved model, a pick would take the
/// name of whatever lies at its world position there, another part's too, or get none on a moved
/// part. Only picks already in a moved component's own frame (`frames::mapped`) are named in it.
///
/// A feature of a component sees every other component at one placement
/// (`solidcraft_doc::state_in_frame`), so there the bodies of further placements name nothing:
/// their names would find the one it sees. Nor does a body that stands in a pose, which a feature
/// reads where its design has it (`frames::refuse_posed_picks`).
pub(super) fn pick_names(s: &Session) -> Result<std::sync::Arc<solidcraft_doc::ModelState>> {
    if crate::frames::mapped() && !solidcraft_doc::is_identity(&s.active_component_frame()) {
        return Ok(s.model.state());
    }
    let world = s.world_state()?;
    let posed = !s.doc.assembly.poses.is_empty() || s.pending_poses.is_some();
    if s.doc.occurrences.is_empty() || (s.active_component == 0 && !posed) {
        return Ok(world);
    }
    let placed = s.placed_document();
    let (active, own_first) = (s.active_path(), placed.first_path(s.active_component));
    let seen = |component: u64, path: &[u64]| {
        if posed && placed.path_is_posed(path) {
            return false;
        }
        if s.active_component == 0 {
            return true;
        }
        let first = placed.first_path(component);
        // What is inside the active component is seen inside the placement that is active.
        match first.strip_prefix(own_first.as_slice()) {
            Some(inside) => path.strip_prefix(active.as_slice()) == Some(inside),
            None => path == first,
        }
    };
    let frames = placed.body_frames(&s.model.state());
    let hidden: std::collections::HashSet<&str> =
        frames.iter().filter(|(_, component, path, _)| !seen(*component, path)).map(|(name, ..)| name.as_str()).collect();
    if hidden.is_empty() {
        return Ok(world);
    }
    let mut st = (*world).clone();
    st.bodies.retain(|b| !hidden.contains(b.name.as_str()));
    Ok(std::sync::Arc::new(st))
}

fn axis_face(s: &mut Session, p: &Value) -> Result<Value> {
    let face = pick_ref(s, p.get("face"), "construct.axis.through_cylinder", "face")?;
    axis(s, p, AxisDef::ThroughFace { face })
}

fn axis_normal(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "construct.axis.normal_to_face";
    let face = pick_ref(s, p.get("face"), cmd, "face")?;
    let point = given(p, "point").map(|v| pick_ref(s, Some(v), cmd, "point")).transpose()?;
    axis(s, p, square_to(cmd, face, point)?)
}

/// A parameter that is there and not null.
fn given<'a>(p: &'a Value, key: &str) -> Option<&'a Value> {
    p.get(key).filter(|v| !v.is_null())
}

/// The axis square to `face` through `point`, or without one through the middle of the face (#11065).
fn square_to(cmd: &str, face: GeoRef, point: Option<GeoRef>) -> Result<AxisDef> {
    match (point, &face) {
        (Some(point), _) => Ok(AxisDef::NormalToFace { face, point }),
        (None, GeoRef::Face { .. }) => Ok(AxisDef::normal_at_middle(face)),
        (None, _) => Err(bad(cmd, "`point` is required: only a flat face of a body has a middle to go through")),
    }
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
        _ => return Ok(None),
    }))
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
        PointDef::AlongPath { .. } => return None,
    })
}

fn plane_mid(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "construct.plane.midplane";
    let (a, b) = (pick_ref(s, p.get("a"), cmd, "a")?, pick_ref(s, p.get("b"), cmd, "b")?);
    let other_bisector = flag_param(p, "other_bisector", cmd)?;
    plane(s, p, PlaneRef::Midplane { a: Box::new(a), b: Box::new(b), old_frame: false, other_bisector })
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

/// The most points a best-fit plane takes; the same number as the `max` of
/// `PlaneBestFitParams::points` in `crate::schema::construct`.
const MAX_FIT_POINTS: usize = 1000;

/// A point of a point cloud, as `construct.plane.best_fit` takes one.
pub(crate) enum ScanPointForm<'a> {
    /// As saved.
    Saved(GeoRef),
    /// The shown point of `cloud` nearest `near`, in the design.
    Near { cloud: &'a Value, near: Vec3 },
}

/// `v` read as a point of a point cloud, before anything is looked up in the design; `None` when
/// it is another kind of reference.
pub(crate) fn scan_point_form(v: &Value) -> Option<std::result::Result<ScanPointForm<'_>, String>> {
    if let Some(kind) = v.get("type") {
        return (kind == "cloud_point").then(|| {
            let saved = serde_json::from_value::<GeoRef>(v.clone()).map_err(|e| e.to_string())?;
            refuse_point_beyond_the_file(&saved)?;
            Ok(ScanPointForm::Saved(saved))
        });
    }
    let cloud = v.get("cloud")?;
    Some(match v.get("point").and_then(vec3) {
        Some(near) if cloud.is_u64() || cloud.is_string() => Ok(ScanPointForm::Near { cloud, near }),
        _ => Err("a scan point is {\"cloud\": id or name, \"point\": [x, y, z]}".into()),
    })
}

/// The points of `construct.plane.best_fit`, read and checked, with their picks named in `st`.
fn fit_points(s: &Session, cmd: &str, p: &Value, st: &solidcraft_doc::ModelState) -> Result<Vec<GeoRef>> {
    let Some(list) = p.get("points").and_then(Value::as_array) else {
        return Err(bad(cmd, format!("`points` is required: a list of three or more scan points {{cloud, point: [x,y,z]}} or {REF}")));
    };
    if list.len() < 3 {
        return Err(bad(cmd, "`points` needs three or more points"));
    }
    if list.len() > MAX_FIT_POINTS {
        return Err(bad(cmd, format!("`points` takes at most {MAX_FIT_POINTS} points")));
    }
    // The scan points are looked up a cloud at a time: a cloud can hold millions of points.
    let mut near: std::collections::BTreeMap<usize, Vec<(usize, Vec3)>> = std::collections::BTreeMap::new();
    let mut out: Vec<Option<GeoRef>> = Vec::with_capacity(list.len());
    for (slot, v) in list.iter().enumerate() {
        out.push(match scan_point_form(v) {
            Some(Ok(ScanPointForm::Saved(saved))) => Some(saved),
            Some(Ok(ScanPointForm::Near { cloud, near: at })) => {
                let index = super::point_cloud::index_of(s, cloud, cmd)?.ok_or_else(|| bad(cmd, format!("no point cloud `{cloud}`")))?;
                near.entry(index).or_default().push((slot, at));
                None
            }
            Some(Err(why)) => return Err(bad(cmd, format!("`points`: {why}"))),
            None => Some(geo_in(s, Some(v), cmd, "points", st)?),
        });
    }
    for (index, picks) in near {
        let cloud = s.doc.point_clouds.get(index).ok_or_else(|| bad(cmd, "point cloud"))?;
        let at: Vec<Vec3> = picks.iter().map(|(_, at)| *at).collect();
        for ((slot, _), found) in picks.iter().zip(cloud.nearest_shown(&at)) {
            let place = found.and_then(|i| Some((cloud.file_place(i)?, cloud.world_point(i)?)));
            let ((at, within), seen) = place.ok_or_else(|| bad(cmd, format!("point cloud `{}` shows no points", cloud.name)))?;
            if let Some(out) = out.get_mut(*slot) {
                *out = Some(GeoRef::CloudPoint { cloud: cloud.id, at, within, seen });
            }
        }
    }
    let points: Vec<GeoRef> = out.into_iter().flatten().collect();
    // Once a scan point is gone the plane stays where it was, which it could not on points that
    // follow the model.
    let scan = |g: &GeoRef| matches!(g, GeoRef::CloudPoint { .. });
    if points.iter().any(scan) && !points.iter().all(|g| scan(g) || matches!(g, GeoRef::Point { .. })) {
        return Err(bad(cmd, "scan points go together with other scan points and fixed points {point: [x,y,z]}, not with points of the model"));
    }
    Ok(points)
}

fn plane_best_fit(s: &mut Session, p: &Value) -> Result<Value> {
    let mut out = plane_of_picks(s, p, "construct.plane.best_fit")?;
    // Kept although it failed: its reply says why, and there is no plane to measure from.
    if out.get("error").is_some_and(|e| !e.is_null()) {
        return Ok(out);
    }
    if let Some(feature) = out.get("feature").and_then(Value::as_u64)
        && let Some(fit) = s.doc.plane_fit(&s.model.state(), feature)?
        && let Some(out) = out.as_object_mut()
    {
        out.insert("points".into(), fit.points.into());
        out.insert("rms".into(), fit.rms.into());
        out.insert("largest".into(), fit.largest.into());
    }
    Ok(out)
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
        "construct.plane.best_fit" => PlaneRef::BestFit { points: fit_points(s, cmd, p, st)? },
        "construct.plane.perpendicular" => PlaneRef::Perpendicular { plane: pick("plane")?, line: pick("line")? },
        "construct.plane.square_to_line" => {
            PlaneRef::SquareToLine { line: pick("line")?, point: pick("point")?, distance: distance_param(s, p, cmd)? }
        }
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
        PlaneRef::SquareToLine { line, point, .. } => ("construct.plane.square_to_line", vec![("line", &**line), ("point", &**point)]),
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
        "construct.axis.normal_to_face" => square_to(cmd, pick("face")?, given(p, "point").map(|_| pick("point")).transpose()?)?,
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
        // Through the middle of its own face: made with no point.
        AxisDef::NormalToFace { face, point } if AxisDef::is_middle(face, point) => ("construct.axis.normal_to_face", vec![("face", face)]),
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
    let sides = match &reference {
        Some(r) => solidcraft_doc::construct::two_cylinder_tangent(&*pick_names(s)?, (&face, at), r, None).map(|(_, sides)| sides),
        None => None,
    };
    plane(s, p, PlaneRef::Tangent { face: Box::new(face), at, reference, angle, point, sides })
}

fn plane_along(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "construct.plane.along_path";
    let path = pick_ref(s, p.get("path"), cmd, "path")?;
    let t = t_param(s, p, cmd)?;
    let distance = distance_param(s, p, cmd)?;
    let chain = chain_param(p, cmd)?;
    let lie_along = match p.get("orientation") {
        None | Some(Value::Null) => false,
        Some(Value::String(o)) if o == "across" => false,
        Some(Value::String(o)) if o == "along" => true,
        Some(_) => return Err(bad(cmd, "`orientation` must be \"across\" or \"along\"")),
    };
    plane(s, p, PlaneRef::AlongPath { path: Box::new(path), t, distance, chain, lie_along })
}

fn plane_perpendicular(s: &mut Session, p: &Value) -> Result<Value> {
    plane_of_picks(s, p, "construct.plane.perpendicular")
}

fn plane_square_to_line(s: &mut Session, p: &Value) -> Result<Value> {
    plane_of_picks(s, p, "construct.plane.square_to_line")
}
