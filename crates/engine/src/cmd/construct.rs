//! SOLID ▸ CONSTRUCT: construction axes, points and the planes built from model geometry.
//!
//! References are given as `{face: [x,y,z]}`, `{edge: [x,y,z]}`, `{vertex: [x,y,z]}`,
//! `{point: [x,y,z]}`, `{plane: XY|name|{origin, normal}}`, `{axis: X|Y|Z|name}`,
//! `{construct_point: name}`, `{sketch, point}` or `{sketch, curve}`, or as a tagged
//! `GeoRef` (`{"type": "edge", "at": …}`). Picked faces and edges are stored with their
//! persistent names.

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::construct::{AxisDef, DatumItem, DatumRef, GeoRef, PointDef};
use solidcraft_doc::{FeatureKind, PlaneRef};

use super::CommandSpec;
use super::features::{add_feature, check_expr, plane_param, sketch_id};
use crate::params::{bad, opt_vec3, req_expr, str_, vec3};
use crate::schema::construct::{
    AxisEdgeParams, AxisNormalToFaceParams, AxisThroughCylinderParams, AxisTwoPlanesParams, AxisTwoPointsParams, MidplaneParams,
    PlaneAlongPathParams, PlaneAxisPointParams, PlanePerpendicularParams, PlaneSquareToLineParams, PlaneTangentParams, PlaneThreePointsParams,
    PlaneTwoEdgesParams, PointAlongPathParams, PointAverageParams, PointCenterParams, PointEdgePlaneParams, PointThreePlanesParams,
    PointTwoEdgesParams, PointVertexParams,
};
use crate::schema::construct::{CoordinateSystemParams, CoordinateSystemResult};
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
const PLANE_THREE_POINTS_CONTRACT: TypedContract<PlaneThreePointsParams> = TypedContract::new();
const PLANE_TANGENT_CONTRACT: TypedContract<PlaneTangentParams> = TypedContract::new();
const PLANE_ALONG_PATH_CONTRACT: TypedContract<PlaneAlongPathParams> = TypedContract::new();
const PLANE_PERPENDICULAR_CONTRACT: TypedContract<PlanePerpendicularParams> = TypedContract::new();
const COORDINATE_SYSTEM_CONTRACT: TypedContract<CoordinateSystemParams> = TypedContract::new();
const PLANE_SQUARE_TO_LINE_CONTRACT: TypedContract<PlaneSquareToLineParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("construct.coordinate_system", "Coordinate System", crate::checked!("construct.coordinate_system", coordinate_system)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("coordinate_system")
        .contract(&COORDINATE_SYSTEM_CONTRACT)
        .output(output_schema_for::<CoordinateSystemResult>)
        .params(
            "origin: [x,y,z] | \"center\" | \"bottom\" (of the active placement's bodies, kept as that point) | ref (a vertex, a round \
             edge's or face's centre, a point on a face, a construction point); z?, x?: [x,y,z] | ref (an edge, axis, face or plane: \
             its direction or normal; X is laid square to Z; defaults: the component's Z and X); z_flip?, x_flip?: bool; name? → \
             feature, name, frame {origin, x, y, z}. A frame of the active component as a history step (#14644): nothing before \
             it changes and it follows the model it is built on. Its datums: `CS1` (or `CS1/XY`, `/XZ`, `/YZ`) as a sketch plane \
             or plane input, `CS1/X`, `/Y`, `/Z` as an axis, `CS1/O` as a point, and `CS1` as a joint side (its whole frame); \
             saved by id, so renaming it keeps them. Hidden until shown (browser.visibility)",
        ),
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
    CommandSpec::new("construct.plane.tangent", "Tangent Plane", crate::checked!("construct.plane.tangent", plane_tangent)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("plane_tangent")
        .contract(&PLANE_TANGENT_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("attachment?: as sketch.create (applied after reverse); face: ref (any face: a cylinder, cone, sphere or torus, or another curved face such as a loft's, a sweep's or a patch's); at?: [x,y,z] where it touches (the point of the face nearest it; default: the face pick; with `point`, only kept as the face pick); reference?: plane or planar face ref (on a cylinder, cone, sphere or torus only: the plane touches where the face turns towards it: parallel to it, on the side of `at`); angle?: expr (with reference, default 0 deg: turned that far about the face's axis; not on a sphere); point?: point ref (a construction point, sketch point or vertex, found again on each change: the plane touches where it is, on the face or a face joined smoothly to it, so it follows the point round a smooth side; a point off those faces is refused; not with reference); reverse?: bool (Reverse normal: the plane faces the other way, in the same place; default false); name?"),
    CommandSpec::new("construct.plane.along_path", "Plane Along Path", crate::checked!("construct.plane.along_path", plane_along)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("plane_along_path")
        .contract(&PLANE_ALONG_PATH_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("attachment?: as sketch.create (applied after reverse); path: edge or sketch curve ref; t: expr, 0…1 along it (default 0.5); chain?: bool (the path runs along its whole tangent chain, an edge's or a sketch curve's; default false); orientation?: \"across\" | \"along\" (across, the default, is square to the path there; along holds the path's tangent, square to the path's own plane, against an upright wall beside a body's edge); reverse?: bool (Reverse normal: the plane faces the other way, in the same place; default false); name?"),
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
            "attachment?: as sketch.create (applied after reverse); line: straight edge, sketch line or axis ref; point: vertex, sketch point, construction point or fixed point; reverse?: bool (Reverse normal: the plane faces the other way, in the same place; default false); name? The plane passes through the point and is square to the line",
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
        Ok(GeoForm::Axis(a)) if frame_datum_param(s, a, DatumItem::Z, cmd)?.is_some_and(|d| is_axis(d.item)) => {
            GeoRef::Datum { datum: frame_datum_param(s, a, DatumItem::Z, cmd)?.ok_or_else(|| bad(cmd, format!("no axis `{a}`")))? }
        }
        Ok(GeoForm::ConstructPoint(n)) if frame_datum_param(s, n, DatumItem::O, cmd)?.is_some_and(|d| d.item == DatumItem::O) => {
            GeoRef::Datum { datum: frame_datum_param(s, n, DatumItem::O, cmd)?.ok_or_else(|| bad(cmd, format!("no construction point `{n}`")))? }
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

/// Whether a datum item is an axis (X, Y or Z).
pub(crate) fn is_axis(item: DatumItem) -> bool {
    matches!(item, DatumItem::X | DatumItem::Y | DatumItem::Z)
}

/// Whether a datum item is a plane (XY, XZ or YZ).
pub(crate) fn is_plane(item: DatumItem) -> bool {
    matches!(item, DatumItem::XY | DatumItem::XZ | DatumItem::YZ)
}

/// A datum from what a call names (#14644): a datum key (`o:2/3/cs:17/XY`, `cs:17/Z`,
/// `o:2/origin/X`), or a coordinate system by name, alone (its `default` item) or with an item
/// (`CS1/XZ`). The name is looked up now and saved as the feature's id, so renaming it keeps
/// what uses it. `path` is the placement it is seen through (a joint side's); without one, the
/// active placement when its component is the active one, else that component's first.
///
/// A name is found by the one rule every name lookup follows (#11258, #28953): the component's own
/// first (`path`'s, else the active one), then any. One several coordinate systems share is refused.
pub(crate) fn datum_param(s: &Session, text: &str, default: DatumItem, path: Option<Vec<u64>>, cmd: &str) -> Result<Option<DatumRef>> {
    let text = text.trim();
    if let Some(d) = DatumRef::parse_key(text) {
        return Ok(Some(d));
    }
    let component = match path.as_deref() {
        None => s.active_component,
        Some([]) => 0,
        Some(path) => s.doc.path_placement(path).map_or(0, |(component, _)| component),
    };
    let is_frame = |f: &solidcraft_doc::Feature| matches!(f.kind, FeatureKind::CoordinateSystem { .. });
    let named = |name: &str| -> Result<Option<&solidcraft_doc::Feature>> {
        // Found among all the construction features: the component's own plane of this name comes
        // before another component's coordinate system.
        match s.doc.find_one_feature_in(name, Some(component), |f| f.kind.is_construction()) {
            Ok(f) => Ok(f.filter(|f| is_frame(f))),
            Err(ids) if ids.iter().any(|id| s.doc.feature(*id).is_some_and(is_frame)) => {
                let ids = ids.iter().map(u64::to_string).collect::<Vec<_>>().join(", ");
                Err(bad(cmd, format!("several construction features are called `{name}` (ids {ids}): rename one, or give its key, `cs:<id>/XY`")))
            }
            Err(_) => Ok(None),
        }
    };
    let (f, item) = match named(text)? {
        Some(f) => (f, default),
        None => {
            let Some((name, item)) = text.rsplit_once('/') else { return Ok(None) };
            let (Some(f), Some(item)) = (named(name.trim())?, DatumItem::parse(item.trim())) else { return Ok(None) };
            (f, item)
        }
    };
    let path = match path {
        Some(path) => path,
        None if f.component == 0 => Vec::new(),
        None if s.active_component == f.component => s.active_occurrence_path.clone().unwrap_or_else(|| s.doc.first_path(f.component)),
        None => s.doc.first_path(f.component),
    };
    Ok(Some(DatumRef::frame(path, f.id, item)))
}

/// [`datum_param`] for a coordinate system only: origin datums keep their own resolution order.
pub(crate) fn frame_datum_param(s: &Session, text: &str, default: DatumItem, cmd: &str) -> Result<Option<DatumRef>> {
    Ok(datum_param(s, text, default, None, cmd)?.filter(|d| matches!(d.source, solidcraft_doc::construct::DatumSource::Frame(_))))
}

/// The axis a name or key gives as a datum: a coordinate system's (`CS1` is its Z, `CS1/X`), or a
/// placement's origin axis (`o:2/origin/X`).
pub(crate) fn axis_datum(s: &Session, text: &str, cmd: &str) -> Result<Option<DatumRef>> {
    let datum = frame_datum_param(s, text, DatumItem::Z, cmd)?.or_else(|| crate::origins::datum(text));
    Ok(datum.filter(|d| is_axis(d.item)))
}

/// Gives a coordinate system the axes it takes from its component (none given) as directions, so
/// that it can go to a component turned another way and stay as it is: `x` is its X axis now.
pub(in crate::cmd) fn explicit_frame(kind: &mut FeatureKind, x_axis: Option<Vec3>) {
    if let FeatureKind::CoordinateSystem { z, z_dir, x, x_dir, x_flip, .. } = kind {
        if z.is_none() && z_dir.is_none() {
            *z_dir = Some(solidcraft_doc::Dir(Vec3::Z));
        }
        if x.is_none() && x_dir.is_none() {
            // The axis as it is before it is turned over.
            let axis = x_axis.map_or(Vec3::X, |x| if *x_flip { x * -1.0 } else { x });
            *x_dir = Some(solidcraft_doc::Dir(axis));
        }
    }
}

/// The X axis of coordinate system `feature` as it is evaluated now, in its component's frame.
pub(in crate::cmd) fn frame_x_axis(s: &Session, feature: u64) -> Option<Vec3> {
    let m = s.model.state().frame_of(feature)?;
    Some(Vec3::new(m[0][0], m[0][1], m[0][2]))
}

/// Whether `v` is a point or direction given by its numbers, `[x, y, z]` or `{x, y, z}`.
fn is_typed_point(v: &Value) -> bool {
    v.is_array() || ["x", "y", "z"].iter().all(|k| v.get(k).is_some())
}

/// A coordinate system's direction from a call: three numbers are a typed direction, anything
/// else a reference (an edge, axis, face or plane).
fn frame_direction(s: &Session, p: &Value, key: &str, cmd: &str) -> Result<(Option<GeoRef>, Option<solidcraft_doc::Dir>)> {
    match p.get(key) {
        None | Some(Value::Null) => Ok((None, None)),
        Some(v) if is_typed_point(v) => {
            let d = vec3(v).ok_or_else(|| bad(cmd, format!("`{key}` must be [x, y, z] (finite numbers) or a reference: {REF}")))?;
            if solidcraft_kernel::affine::directed_unit(d.into()).is_none() {
                return Err(bad(cmd, format!("`{key}` must not be zero")));
            }
            Ok((None, Some(solidcraft_doc::Dir(d))))
        }
        Some(v) => Ok((Some(geo(s, Some(v), cmd, key)?), None)),
    }
}

/// The middle of the box around the bodies of the active placement (the whole design at the
/// top), or of that box's bottom (lowest world Z): where a part bought as a mesh usually wants
/// a frame. Kept as the typed point it is now.
fn bounds_point(s: &Session, which: &str, cmd: &str) -> Result<Vec3> {
    let st = s.world_state()?;
    let names: Option<std::collections::BTreeSet<String>> = match s.active_occurrence_path.as_deref().filter(|p| !p.is_empty()) {
        Some(path) => Some(s.occurrence_bodies(path, true).map_err(|e| bad(cmd, e.to_string()))?.into_iter().collect()),
        None => None,
    };
    let mut bb = solidcraft_geom::Aabb3::EMPTY;
    for b in st.bodies.iter().filter(|b| names.as_ref().is_none_or(|n| n.contains(&b.name))) {
        bb = bb.union(&b.body.outline_bounds());
    }
    if bb.is_empty() {
        return Err(bad(cmd, "there are no bodies to measure for `center` or `bottom`"));
    }
    let c = (bb.min + bb.max) * 0.5;
    Ok(if which == "bottom" { Vec3::new(c.x, c.y, bb.min.z) } else { c })
}

/// `construct.coordinate_system` (#14644): a frame of the active component's as a history step.
fn coordinate_system(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "construct.coordinate_system";
    let origin = match p.get("origin") {
        None | Some(Value::Null) => return Err(bad(cmd, format!("`origin` is required: [x, y, z], \"center\", \"bottom\" or {REF}"))),
        Some(Value::String(k)) if k == "center" || k == "bottom" => GeoRef::Point { p: bounds_point(s, k, cmd)? },
        Some(v) if is_typed_point(v) => GeoRef::Point {
            p: vec3(v).ok_or_else(|| bad(cmd, "`origin` must be [x, y, z] (finite numbers), \"center\", \"bottom\" or a reference"))?,
        },
        Some(v) => geo(s, Some(v), cmd, "origin")?,
    };
    if let GeoRef::Point { p } = &origin
        && ![p.x, p.y, p.z].iter().all(|c| c.abs() < 1e9)
    {
        return Err(bad(cmd, "`origin` is out of range"));
    }
    let (z, z_dir) = frame_direction(s, p, "z", cmd)?;
    let (x, x_dir) = frame_direction(s, p, "x", cmd)?;
    let flip = |k: &str| match p.get(k) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        _ => Err(bad(cmd, format!("`{k}` must be true or false"))),
    };
    let (z_flip, x_flip) = (flip("z_flip")?, flip("x_flip")?);
    let mut out = add_feature(s, p, FeatureKind::CoordinateSystem { origin, z, z_dir, z_flip, x, x_dir, x_flip })?;
    // Shown when asked for, as an Origin folder's items are: hidden at first.
    let id = out.get("feature").and_then(Value::as_u64).or_else(|| s.doc.features.last().map(|f| f.id));
    if let Some(name) = id.and_then(|id| s.doc.feature(id)).map(|f| f.name.clone()) {
        let hidden = &mut s.visibility.hidden_origin;
        if !hidden.contains(&name) {
            hidden.push(name);
        }
    }
    // Its frame in the world, where the active placement shows it.
    if let Some(id) = id
        && let Some((_, _, o, x, y, z)) = crate::view::construction_frames(s).into_iter().find(|f| f.0 == id)
    {
        out["frame"] = serde_json::json!({"origin": [o.x, o.y, o.z], "x": [x.x, x.y, x.z], "y": [y.x, y.y, y.z], "z": [z.x, z.y, z.z]});
    }
    Ok(out)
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
