use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::Vec3Geom;

use super::{
    BodyFeaturesParams, BodyListParams, ClassifyPointsParams, ClassifyPointsReply, ClassifyPointsResult, ColoredComponentsParams,
    ColoredComponentsResult, CommandEntry, CommandsParams, DescribeParams, DistanceToBodyParams, DistanceToBodyResult, DocInfoParams, DocInfoResult,
    DocumentInspectParams, DocumentInspectResult, DocumentRevisionParams, MaterialAssignParams, MaterialAssignResult, MaterialListParams,
    MaterialListResult, MeasureParams, MeasureResult, ModelBodyFeatures, ModelEdges, ModelFaces, ModelThreads, ModelThreadsParams, RevisionResult,
    SketchInspectParams, SketchInspected, ValueAtParams, ValueAtResult,
};
use crate::Session;
use crate::schema::check_body::{CheckBodyParams, CheckBodyResult};
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<DescribeParams>(), &["command"]);
    assert_keys(input_schema_for::<BodyListParams>(), &["at", "body"]);
    assert_keys(input_schema_for::<ClassifyPointsParams>(), &["body", "classes_only", "face", "points"]);
    assert_keys(input_schema_for::<DistanceToBodyParams>(), &["body", "points"]);
    assert_keys(
        input_schema_for::<ValueAtParams>(),
        &["angle", "angle_tolerance_deg", "at", "body", "direction", "edge_margin", "method", "pull", "values"],
    );
    assert_keys(input_schema_for::<ModelThreadsParams>(), &[]);
    assert_keys(input_schema_for::<BodyFeaturesParams>(), &["body"]);
    assert_keys(input_schema_for::<ColoredComponentsParams>(), &["enabled"]);
    assert_keys(input_schema_for::<DocInfoParams>(), &[]);
}

#[test]
fn strict_keeps_todays_errors() {
    assert_strict_keeps_todays_errors(&[
        ("engine.describe", json!({"command": 5})),
        ("engine.describe", json!({"command": null})),
        ("engine.describe", json!({"command": "solid.extrud"})),
        ("model.edges", json!({})),
        ("model.edges", json!({"body": "Nope"})),
        ("model.faces", json!({})),
        ("model.faces", json!({"body": "Nope"})),
        ("model.body_features", json!({"body": "Nope"})),
    ]);
}

/// #10942: a body's edges and faces and the design's threads reply as their output schemas say,
/// in Warn without warnings for good calls and with them for a misspelt key. A cylindrical face
/// carries `cylinder`, and a folded sheet's faces are named by the model; strict refuses a `body`
/// that isn't text, which the handlers read as no body.
#[test]
fn model_lists_reply_with_their_schemas() {
    let (edges, faces, threads) = (output_schema_for::<ModelEdges>(), output_schema_for::<ModelFaces>(), output_schema_for::<ModelThreads>());
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    let matches = |schema: &schemars::Schema, r: &Value, warned: bool| {
        let schema = schema.as_value();
        assert!(conforms(schema, schema, r), "{r} doesn't match {schema}");
        assert_eq!(r.get("param_warnings").is_some(), warned, "{r}");
    };
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 20, "body_name": "Shaft"}));
    run(&mut s, "solid.thread", json!({"face": [4, 0, 10], "designation": "M8"}));
    run(&mut s, "sheet.manage_rules", json!({"name": "R1", "thickness": "1 mm", "bend_radius": "1 mm", "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 0], "p1": [60, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    let sheet = s.model.state().bodies.iter().map(|b| b.name.clone()).find(|n| n != "Shaft").unwrap_or_default();

    let r = run(&mut s, "model.edges", json!({"body": "Shaft"}));
    matches(&edges, &r, false);
    assert!(r["edges"].as_array().is_some_and(|e| !e.is_empty()), "{r}");
    let r = run(&mut s, "model.faces", json!({"body": "Shaft"}));
    matches(&faces, &r, false);
    assert!(r["faces"].as_array().into_iter().flatten().any(|f| f["cylinder"]["radius"].as_f64().is_some_and(|r| (r - 4.0).abs() < 1e-9)), "{r}");
    let r = run(&mut s, "model.faces", json!({"body": sheet}));
    matches(&faces, &r, false);
    // A sheet's faces are named by the model, after what made each (#7990).
    assert!(
        r["faces"].as_array().into_iter().flatten().any(|f| f["name"].as_str().is_some_and(|n| n.starts_with('F') && n.ends_with(":top"))),
        "{r}"
    );
    let r = run(&mut s, "model.threads", json!({}));
    matches(&threads, &r, false);
    assert_eq!((r["threads"][0]["designation"].as_str(), r["threads"][0]["hand"].as_str()), (Some("M8"), Some("right")), "{r}");

    matches(&edges, &run(&mut s, "model.edges", json!({"body": "Shaft", "bdy": 1})), true);
    matches(&faces, &run(&mut s, "model.faces", json!({"body": "Shaft", "bdy": 1})), true);
    matches(&threads, &run(&mut s, "model.threads", json!({"body": "Shaft"})), true);
    let mut strict = Session { param_check: ParamCheck::Strict, ..Session::default() };
    strict.execute("solid.cylinder", &json!({"radius": 4, "height": 20, "body_name": "Shaft"})).unwrap_or_else(|e| panic!("{e}"));
    for id in ["model.edges", "model.faces"] {
        let error = strict.execute(id, &json!({"body": 5})).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(error.contains("`body` must be text"), "{id}: {error}");
    }
}

/// The faces of `body` as `model.faces` lists them, each checked against the reply schema.
fn listed_faces(s: &mut Session, body: &str) -> Vec<Value> {
    let r = s.execute("model.faces", &json!({ "body": body })).unwrap_or_else(|e| panic!("model.faces {body}: {e}"));
    let schema = output_schema_for::<ModelFaces>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    r["faces"].as_array().cloned().unwrap_or_default()
}

fn kinds(faces: &[Value]) -> Vec<&str> {
    let mut kinds: Vec<&str> = faces.iter().map(|f| f["surface_type"].as_str().unwrap_or("missing")).collect();
    kinds.sort_unstable();
    kinds
}

fn triple(v: &Value) -> [f64; 3] {
    [0, 1, 2].map(|i| v[i].as_f64().unwrap_or(f64::NAN))
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * (1.0 + b.abs())
}

fn close3(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| close(*x, y))
}

/// A face carries the data field of its own surface type and of no other (#24340): a
/// `cylinder` face has `cylinder`, a `cone` face `cone`, and so on; a plane, spline or other
/// face has none of them.
fn kind_and_data_agree(f: &Value) {
    let kind = f["surface_type"].as_str().unwrap_or("missing");
    for field in ["cylinder", "cone", "sphere", "torus"] {
        assert_eq!(f.get(field).is_some(), kind == field, "a {kind} face and its `{field}`: {f}");
    }
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

/// The one face of `faces` whose surface type is `kind`.
fn the_face<'a>(faces: &'a [Value], kind: &str) -> &'a Value {
    let found: Vec<&Value> = faces.iter().filter(|f| f["surface_type"] == kind).collect();
    assert_eq!(found.len(), 1, "one {kind} face: {faces:?}");
    found[0]
}

/// #24340: every face of a box, cylinder, cone, sphere and torus says which surface it lies on,
/// and a cone's, sphere's and torus's data are the primitive's inputs; the fields a caller read
/// before are unchanged (a plane's `plane_normal`, a cylinder's `cylinder`), and a face carries
/// only its own kind's data.
#[test]
fn model_faces_report_each_primitive_surface_type_and_data() {
    let mut s = Session::default();
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run(&mut s, "solid.box", json!({"length": 20, "width": 30, "height": 40, "body_name": "Box"}));
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 20, "base": [100, 0, 0], "body_name": "Shaft"}));
    run(&mut s, "solid.cone", json!({"radius": 10, "height": 15, "base": [0, 100, 0], "body_name": "Cone"}));
    run(&mut s, "solid.sphere", json!({"radius": 5, "center": [1, 2, 300], "body_name": "Ball"}));
    run(&mut s, "solid.torus", json!({"major": 10, "minor": 2, "center": [0, 0, -200], "body_name": "Ring"}));
    run(&mut s, "solid.cone", json!({"radius": 10, "top_radius": 4, "height": 12, "base": [0, -100, 0], "body_name": "Frustum"}));
    run(&mut s, "solid.cone", json!({"radius": 4, "top_radius": 10, "height": 12, "base": [0, -200, 0], "body_name": "Funnel"}));

    let faces = listed_faces(&mut s, "Box");
    assert_eq!(kinds(&faces), ["plane"; 6], "{faces:?}");
    for f in &faces {
        let n = triple(&f["plane_normal"]);
        let along = n.iter().filter(|c| close(c.abs(), 1.0)).count();
        assert!(along == 1 && n.iter().filter(|c| close(**c, 0.0)).count() == 2, "an axis normal: {f}");
        kind_and_data_agree(f);
    }

    // The cylinder's axis is the line x = 100, y = 0; its sign is not defined (FaceCylinder's
    // axis is "a unit vector"), so only |z| is pinned, and the origin is a point on the axis.
    let faces = listed_faces(&mut s, "Shaft");
    assert_eq!(kinds(&faces), ["cylinder", "plane", "plane"], "{faces:?}");
    let side = the_face(&faces, "cylinder");
    assert!(close(num(&side["cylinder"]["radius"]), 4.0), "{side}");
    let (origin, axis) = (triple(&side["cylinder"]["origin"]), triple(&side["cylinder"]["axis"]));
    assert!(close(origin[0], 100.0) && close(origin[1], 0.0) && close3(axis.map(f64::abs), [0.0, 0.0, 1.0]), "{side}");
    assert!(side["plane_normal"].is_null(), "{side}");

    // A cone of base radius 10 and height 15 on Z: its apex 15 above the base's centre, its axis
    // from the apex down into it, its half-angle atan(10 / 15) = 33.690067525979785°.
    let faces = listed_faces(&mut s, "Cone");
    assert_eq!(kinds(&faces), ["cone", "plane"], "{faces:?}");
    let side = the_face(&faces, "cone");
    assert!(close3(triple(&side["cone"]["apex"]), [0.0, 100.0, 15.0]), "{side}");
    assert!(close3(triple(&side["cone"]["axis"]), [0.0, 0.0, -1.0]), "{side}");
    assert!(close(num(&side["cone"]["half_angle_deg"]), 33.690067525979785), "{side}");
    assert!(side["plane_normal"].is_null(), "{side}");

    // Frustums of radii 10 and 4, 12 apart, so the radius changes 6 in 12 and the half-angle is
    // atan(1 / 2) = 26.56505117707799°. Narrowing upwards, the apex is 10 · 2 = 20 above the
    // base and the axis points down; widening upwards, it is 4 · 2 = 8 below the base and the
    // axis points up. Both apexes are off the face.
    for (body, apex, axis) in [("Frustum", [0.0, -100.0, 20.0], [0.0, 0.0, -1.0]), ("Funnel", [0.0, -200.0, -8.0], [0.0, 0.0, 1.0])] {
        let faces = listed_faces(&mut s, body);
        assert_eq!(kinds(&faces), ["cone", "plane", "plane"], "{body}: {faces:?}");
        let side = the_face(&faces, "cone");
        assert!(close3(triple(&side["cone"]["apex"]), apex) && close3(triple(&side["cone"]["axis"]), axis), "{body}: {side}");
        assert!(close(num(&side["cone"]["half_angle_deg"]), 26.56505117707799), "{body}: {side}");
        faces.iter().for_each(kind_and_data_agree);
    }

    let faces = listed_faces(&mut s, "Ball");
    assert!(!faces.is_empty() && kinds(&faces).iter().all(|k| *k == "sphere"), "{faces:?}");
    for f in &faces {
        assert!(close3(triple(&f["sphere"]["center"]), [1.0, 2.0, 300.0]) && close(num(&f["sphere"]["radius"]), 5.0), "{f}");
        kind_and_data_agree(f);
    }

    // A torus's axis sign is not defined (FaceTorus's doc), so only |axis| is pinned.
    let faces = listed_faces(&mut s, "Ring");
    assert!(!faces.is_empty() && kinds(&faces).iter().all(|k| *k == "torus"), "{faces:?}");
    for f in &faces {
        let t = &f["torus"];
        assert!(close3(triple(&t["center"]), [0.0, 0.0, -200.0]) && close3(triple(&t["axis"]).map(f64::abs), [0.0, 0.0, 1.0]), "{f}");
        assert!(close(num(&t["major"]), 10.0) && close(num(&t["minor"]), 2.0), "{f}");
        kind_and_data_agree(f);
    }
    for body in ["Shaft", "Cone"] {
        listed_faces(&mut s, body).iter().for_each(kind_and_data_agree);
    }
}

/// #24340: a hole and a countersink cut into a plate are a `cylinder` and a `cone` read from
/// the inside: the hole of radius 3 on the line x = 10, y = 10; the countersink cut by a
/// frustum of radii 10 and 2, 15 apart, along -Z from z = 25, whose radius changes 8 in 15,
/// so its apex is 10 · 15 / 8 = 18.75 below z = 25 (z = 6.25, below the pit's flat bottom at
/// z = 10), its axis from there up into it, its half-angle atan(8 / 15) = 28.072486935852954°.
/// A round of radius 1 on the top rim of a post of radius 4 is a torus of major radius 3 and
/// minor radius 1 centred 1 below the top, its area a quarter of the tube's outer half,
/// 2π · 1 · (3 · π/2 + 1) = 3π² + 2π. A mesh body is listed as one face, `other`, with no
/// data of its own.
#[test]
fn model_faces_report_holes_countersinks_rim_rounds_and_mesh_faces() {
    let mut s = Session::default();
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 22, "base": [10, 10, -1], "operation": "cut", "targets": ["Plate"]}));
    run(
        &mut s,
        "solid.cone",
        json!({"radius": 10, "top_radius": 2, "height": 15, "base": [30, 30, 25], "axis": [0, 0, -1], "operation": "cut", "targets": ["Plate"]}),
    );
    let faces = listed_faces(&mut s, "Plate");
    faces.iter().for_each(kind_and_data_agree);
    assert_eq!(kinds(&faces), [["cone", "cylinder"].as_slice(), &["plane"; 7]].concat(), "{faces:?}");
    let hole = the_face(&faces, "cylinder");
    let (origin, axis) = (triple(&hole["cylinder"]["origin"]), triple(&hole["cylinder"]["axis"]));
    assert!(close(num(&hole["cylinder"]["radius"]), 3.0) && close(origin[0], 10.0) && close(origin[1], 10.0), "{hole}");
    assert!(close3(axis.map(f64::abs), [0.0, 0.0, 1.0]), "{hole}");
    let sink = the_face(&faces, "cone");
    assert!(close3(triple(&sink["cone"]["apex"]), [30.0, 30.0, 6.25]) && close3(triple(&sink["cone"]["axis"]), [0.0, 0.0, 1.0]), "{sink}");
    assert!(close(num(&sink["cone"]["half_angle_deg"]), 28.072486935852954), "{sink}");

    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 20, "base": [0, 200, 0], "body_name": "Post"}));
    run(&mut s, "solid.fillet", json!({"edges": [[4, 200, 20]], "radius": 1, "body": "Post"}));
    let faces = listed_faces(&mut s, "Post");
    faces.iter().for_each(kind_and_data_agree);
    assert_eq!(kinds(&faces), ["cylinder", "plane", "plane", "torus"], "{faces:?}");
    let round = the_face(&faces, "torus");
    let t = &round["torus"];
    assert!(close3(triple(&t["center"]), [0.0, 200.0, 19.0]) && close3(triple(&t["axis"]).map(f64::abs), [0.0, 0.0, 1.0]), "{round}");
    assert!(close(num(&t["major"]), 3.0) && close(num(&t["minor"]), 1.0), "{round}");
    let pi = std::f64::consts::PI;
    assert!((num(&round["area"]) - (3.0 * pi * pi + 2.0 * pi)).abs() < 1e-6, "{round}");

    // A mesh body is one face: the whole 10 × 20 × 30 box, of area 2 · (200 + 300 + 600).
    let mut s = mesh_box_session();
    let faces = listed_faces(&mut s, "Mesh");
    assert_eq!(kinds(&faces), ["other"], "{faces:?}");
    kind_and_data_agree(&faces[0]);
    assert!(faces[0]["plane_normal"].is_null() && (num(&faces[0]["area"]) - 2200.0).abs() < 1e-9, "{faces:?}");
}

/// A design whose only feature imports the 10 × 20 × 30 mm box from the origin, meshed at a
/// 0.01 mm chord, as the one mesh body `Mesh`.
fn mesh_box_session() -> Session {
    let solid = solidcraft_kernel::box_solid([0.0; 3].into(), [10.0, 20.0, 30.0].into()).unwrap();
    let mesh = solid.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
    let mut doc = solidcraft_doc::Document::default();
    doc.add_feature(
        solidcraft_doc::FeatureKind::MeshImport {
            file: "box.stl".into(),
            meshes: vec![solidcraft_doc::MeshData {
                name: "Mesh".into(),
                positions: mesh.positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect::<Vec<f64>>().into(),
                triangles: mesh.triangles.iter().flatten().copied().collect::<Vec<u32>>().into(),
                color: None,
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            }],
        },
        Some("Imported mesh"),
    )
    .unwrap();
    Session::new(doc)
}

/// #24340: a box corner rounded on its three edges with radius 2 has three cylinder faces of
/// radius 2 and one sphere patch of radius 2 centred 2 in from the corner, whose area is an
/// eighth of the sphere's, π·2²/2; a loft from a square to a circle reports its four sides
/// (one from each side of the square) as `spline` and its two flat ends as `plane`.
#[test]
fn model_faces_report_rounds_corner_patches_and_spline_faces() {
    let mut s = Session::default();
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.fillet", json!({"edges": [[20, 20, 10], [20, 10, 20], [10, 20, 20]], "radius": 2, "body": "Block"}));
    let faces = listed_faces(&mut s, "Block");
    assert_eq!(kinds(&faces), [["cylinder"; 3].as_slice(), &["plane"; 6], &["sphere"]].concat(), "{faces:?}");
    faces.iter().for_each(kind_and_data_agree);
    for f in faces.iter().filter(|f| f["surface_type"] == "cylinder") {
        assert!(close(num(&f["cylinder"]["radius"]), 2.0), "{f}");
    }
    let corner = the_face(&faces, "sphere");
    assert!(close3(triple(&corner["sphere"]["center"]), [18.0, 18.0, 18.0]), "{corner}");
    assert!(close(num(&corner["sphere"]["radius"]), 2.0), "{corner}");
    // `area` is not new here; it shows the patch is the eighth of the sphere its data says.
    assert!((num(&corner["area"]) - std::f64::consts::PI * 2.0).abs() < 1e-6, "{corner}");

    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Square"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [90, -10], "p1": [110, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 15], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Round"}));
    run(&mut s, "sketch.circle.center", json!({"center": [100, 0], "radius": 6}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Square"}, {"sketch": "Round"}], "operation": "new", "body_name": "Transition"}));
    let faces = listed_faces(&mut s, "Transition");
    faces.iter().for_each(kind_and_data_agree);
    assert_eq!(kinds(&faces), [["plane"; 2].as_slice(), &["spline"; 4]].concat(), "{faces:?}");
}

/// A plate 40 × 10 × 3 whose top edge carries an arc bump of radius `r` and sweep `theta`
/// about the middle of that edge, so `model.edges` lists the bump's arc twice (bottom and top).
fn plate_with_arc_bump(r: f64, theta: f64) -> Session {
    let half = 0.5 * theta;
    let (reach, sagitta) = (r * half.det_sin(), r * (1.0 - half.det_cos()));
    let top = 10.0;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Bump"}));
    run(&mut s, "sketch.line", json!({"points": [[-20.0, 0.0], [20.0, 0.0]]}));
    run(&mut s, "sketch.line", json!({"points": [[20.0, 0.0], [20.0, top]]}));
    run(&mut s, "sketch.line", json!({"points": [[20.0, top], [reach, top]]}));
    run(
        &mut s,
        "sketch.arc.center_point",
        json!({"center": [0.0, top + sagitta - r], "start": [reach, top], "end": [-reach, top], "clockwise": false}),
    );
    run(&mut s, "sketch.line", json!({"points": [[-reach, top], [-20.0, top]]}));
    run(&mut s, "sketch.line", json!({"points": [[-20.0, top], [-20.0, 0.0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 3, "body_name": "Bump"}));
    s
}

/// #25739: `model.edges` gives an arc's length and its `mid` from the arc, not from a polyline
/// that left it as a chord. The expected values are closed forms: L = rθ, and `mid` stands
/// r(1 − cos(θ/2)) off the chord's midpoint, on the arc. The first sweep is the issue's clipped
/// 0.1 mm fillet (2·asin(0.0312/0.1) ≈ 36.4°), the second its 90° corner arc, and the third a
/// sweep under a display facet's turn.
#[test]
fn model_edges_report_a_short_arc_by_its_radius_and_sweep() {
    const R: f64 = 0.1;
    for theta in [2.0 * (0.0312_f64 / R).det_asin(), std::f64::consts::FRAC_PI_2, 10.0_f64.to_radians()] {
        let degrees = theta.to_degrees();
        let mut s = plate_with_arc_bump(R, theta);
        let edges = run(&mut s, "model.edges", json!({"body": "Bump"}));
        let edges = edges["edges"].as_array().cloned().unwrap_or_default();
        let arcs: Vec<&Value> = edges.iter().filter(|e| num(&e["length"]) < 1.0).collect();
        assert_eq!(arcs.len(), 2, "{degrees}°: the bump's arc on each face: {edges:?}");
        let sagitta = R * (1.0 - (0.5 * theta).det_cos());
        for e in arcs {
            let (start, end, mid) = (triple(&e["start"]), triple(&e["end"]), triple(&e["mid"]));
            let off = [0, 1, 2].map(|i| mid[i] - 0.5 * (start[i] + end[i]));
            let off = (off[0] * off[0] + off[1] * off[1] + off[2] * off[2]).sqrt();
            assert!((num(&e["length"]) - R * theta).abs() < 1e-6, "{degrees}°: length {} is not rθ = {}: {e}", num(&e["length"]), R * theta);
            assert!((off - sagitta).abs() < 1e-6, "{degrees}°: mid {mid:?} is {off} off the chord, not {sagitta}: {e}");
            assert!(mid[0].abs() < 1e-6 && (mid[1] - (10.0 + sagitta)).abs() < 1e-6, "{degrees}°: mid {mid:?} is not the arc's middle: {e}");
        }
    }
}

#[test]
fn describe_returns_both_schemas() {
    let mut s = Session::default();
    let d = s.execute("engine.describe", &json!({"command": "solid.box"})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(d["id"], "solid.box");
    assert_eq!(d["state"], json!({"checked": null, "pressed": false}));
    assert!(d["input"]["properties"].get("length").is_some());
    assert!(d["output"]["properties"].get("created_bodies").is_some());
    // Its own output schema lists the warnings warn mode can add.
    let own = s.execute("engine.describe", &json!({"command": "engine.describe"})).unwrap_or_else(|e| panic!("{e}"));
    assert!(own["output"]["properties"].get("param_warnings").is_some(), "{own}");
    // Any command still on the unconverted list will do; the list only shrinks.
    if let Some(id) = include_str!("unconverted.txt").lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')) {
        let d = s.execute("engine.describe", &json!({"command": id})).unwrap_or_else(|e| panic!("{e}"));
        assert!(d["input"].is_null() && d["output"].is_null(), "unconverted commands have no schemas yet: {id}");
    }
    let e = s.execute("engine.describe", &json!({"command": "solid.extrud"})).err().map(|e| e.to_string());
    assert!(e.as_deref().is_some_and(|e| e.contains("did you mean `solid.extrude`")), "{e:?}");
}

#[test]
fn inspect_schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<DocumentInspectParams>(), &["bodies", "history", "limit", "measure", "offset", "sketch_counts", "timeline"]);
    assert_keys(input_schema_for::<CheckBodyParams>(), &["bodies", "tiny_mm", "tolerance_mm"]);
    assert_keys(
        input_schema_for::<MeasureParams>(),
        &["bodies", "body", "count_only", "items", "limit", "mode", "names_only", "offset", "summary", "within"],
    );
    assert_keys(input_schema_for::<CommandsParams>(), &[]);
    assert_keys(input_schema_for::<MaterialListParams>(), &[]);
    assert_keys(input_schema_for::<MaterialAssignParams>(), &["bodies", "entry", "follow", "material"]);
    assert_keys(input_schema_for::<SketchInspectParams>(), &["sketch"]);
    assert_keys(input_schema_for::<DocumentRevisionParams>(), &[]);
}

#[test]
fn strict_keeps_todays_errors_of_the_inspect_commands() {
    assert_strict_keeps_todays_errors(&[
        ("inspect.colored_components", json!({"enabled": "yes"})),
        ("inspect.colored_components", json!({"enabled": null})),
        ("material.assign", json!({})),
        ("material.assign", json!({"bodies": ["A"]})),
        ("material.assign", json!({"bodies": ["A"], "material": 4})),
        ("material.assign", json!({"bodies": ["A"], "material": null})),
        ("material.assign", json!({"bodies": ["A"], "material": ["Steel"]})),
        ("material.assign", json!({"bodies": 5, "material": "Steel"})),
        ("material.assign", json!({"bodies": [5], "material": "Steel"})),
        ("material.assign", json!({"bodies": [], "material": "Steel"})),
        ("material.assign", json!({"bodies": null, "material": "Steel"})),
        ("material.assign", json!({"material": "Steel"})),
        ("material.assign", json!({"bodies": ["Nope"], "material": "Steel"})),
        ("material.assign", json!({"bodies": ["Nope"], "material": "Unobtainium"})),
        ("inspect.measure", json!({"bodies": 5})),
        ("inspect.measure", json!({"bodies": [5]})),
        ("inspect.measure", json!({"bodies": ["Nope"]})),
        ("inspect.measure", json!({"body": 5})),
        ("inspect.measure", json!({"body": ["Block"]})),
        ("inspect.measure", json!({"body": "Nope"})),
        ("inspect.measure", json!({"body": "Block", "bodies": ["Block"]})),
        ("inspect.measure", json!({"items": null})),
        ("inspect.measure", json!({"items": "x"})),
        ("inspect.measure", json!({"items": {}})),
        ("inspect.measure", json!({"items": []})),
        ("inspect.measure", json!({"items": "x", "bodies": 5})),
        ("inspect.measure", json!({"items": [1], "bodies": 5, "names_only": "yes"})),
        ("inspect.measure", json!({"items": [{"type": "body", "name": "Nope"}]})),
        ("sketch.inspect", json!({"sketch": true})),
        ("sketch.inspect", json!({"sketch": -1})),
        ("sketch.inspect", json!({"sketch": 1.5})),
        ("sketch.inspect", json!({"sketch": [1]})),
        ("sketch.inspect", json!({"sketch": {}})),
        ("sketch.inspect", json!({"sketch": "Nope"})),
        ("sketch.inspect", json!({"sketch": 99999})),
    ]);
}

/// #16752: Component Colors answers the setting it is on. Left out it toggles, `true` and
/// `false` set it, and every reply matches the published output schema; the colours are a view
/// setting, so the design is not touched.
#[test]
fn colored_components_answers_the_setting_it_is_on() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let shown = run(&mut s, "inspect.colored_components", json!({}));
    matches::<ColoredComponentsResult>("inspect.colored_components", &shown, false);
    assert_eq!(shown["enabled"], true, "{shown}");
    let hidden = run(&mut s, "inspect.colored_components", json!({}));
    matches::<ColoredComponentsResult>("inspect.colored_components", &hidden, false);
    assert_eq!(hidden["enabled"], false, "{hidden}");
    for (p, want) in [(json!({"enabled": true}), true), (json!({"enabled": false}), false)] {
        let r = run(&mut s, "inspect.colored_components", p.clone());
        matches::<ColoredComponentsResult>("inspect.colored_components", &r, false);
        assert_eq!(r["enabled"], want, "{p}: {r}");
    }
    // The handler refuses what is not a boolean itself, with the check off as well.
    let mut off = Session::default();
    for p in [json!({"enabled": "yes"}), json!({"enabled": null})] {
        let e = off.execute("inspect.colored_components", &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains("enabled must be a boolean"), "{p}: {e}");
    }
}

/// Each type reads a key as its handler does: with `items` only `items` is read, without it
/// `bodies` and `names_only`; `material.assign` leaves a missing or empty `bodies` and a missing
/// `material` to the handler's own message; `sketch` is an id, a name or `null`.
#[test]
fn the_types_read_each_key_as_the_handler_does() {
    let issues = |id: &str, p: Value| crate::schema::issues(id, &p).into_iter().map(|i| i.message).collect::<Vec<_>>();
    let none = Vec::<String>::new();
    // inspect.measure: the keys read depend on the form.
    let pick = json!([{"type": "face", "body": "A", "point": [1, 2, 3]}]);
    assert_eq!(issues("inspect.measure", json!({})), none);
    assert_eq!(issues("inspect.measure", json!({"bodies": ["A"], "names_only": true})), none);
    assert_eq!(issues("inspect.measure", json!({"summary": true})), none);
    assert_eq!(issues("inspect.measure", json!({"summary": false})), none);
    assert_eq!(issues("inspect.measure", json!({"summary": null})), none);
    assert_eq!(issues("inspect.measure", json!({"summary": "yes"})), ["`summary` must be true or false"]);
    assert_eq!(issues("inspect.measure", json!({"bodies": null, "names_only": null})), none);
    assert_eq!(issues("inspect.measure", json!({"items": pick})), none);
    assert_eq!(issues("inspect.measure", json!({"items": pick, "bodies": 5, "names_only": "yes"})), none);
    assert_eq!(issues("inspect.measure", json!({"bodies": 5})), ["`bodies` must be a list of names; it is 5"]);
    assert_eq!(issues("inspect.measure", json!({"bodies": ["A", 7]})), ["`bodies` must list names; the entry 2 is 7"]);
    assert_eq!(issues("inspect.measure", json!({"names_only": "yes"})), ["`names_only` must be true or false"]);
    assert_eq!(issues("inspect.measure", json!({"items": null})), ["`items` must be a list of selections"]);
    assert_eq!(issues("inspect.measure", json!({"items": "x", "bodies": 5})), ["`items` must be a list of selections"]);
    assert_eq!(
        issues("inspect.measure", json!({"items": []})),
        ["measure one or two items, three or more round edges or holes, or the edges of one closed flat loop"]
    );
    // Three or more are taken (round ones measure as a row or a bolt circle, #10170), up to 64.
    assert_eq!(issues("inspect.measure", json!({"items": vec![pick[0].clone(); 64]})), none);
    assert_eq!(issues("inspect.measure", json!({"items": vec![json!({}); 65]})), ["measure at most 64 items"]);
    // material.assign.
    assert_eq!(issues("material.assign", json!({"bodies": ["A"], "material": "Steel"})), none);
    assert_eq!(issues("material.assign", json!({"bodies": "A", "material": " steel "})), none);
    assert_eq!(issues("material.assign", json!({"material": "Steel"})), none);
    assert_eq!(issues("material.assign", json!({"bodies": [], "material": "Steel"})), none);
    assert_eq!(issues("material.assign", json!({"bodies": null})), none);
    assert_eq!(issues("material.assign", json!({"bodies": 5, "material": "Steel"})), ["`bodies` must be a list of names; it is 5"]);
    assert_eq!(issues("material.assign", json!({"bodies": ["A"], "material": 4})), ["`material` must be a material name"]);
    assert_eq!(issues("material.assign", json!({"bodies": ["A"], "material": null})), ["`material` must be a material name"]);
    // sketch.inspect.
    for ok in [json!({}), json!({"sketch": null}), json!({"sketch": 3}), json!({"sketch": "Base"}), json!({"sketch": "7"})] {
        assert_eq!(issues("sketch.inspect", ok.clone()), none, "{ok}");
    }
    for bad in [json!(true), json!(-1), json!(1.5), json!([1]), json!({"id": 1})] {
        assert_eq!(issues("sketch.inspect", json!({ "sketch": bad.clone() })), ["`sketch` must be an id or a name"], "{bad}");
    }
    // document.inspect's flags are plain booleans, `null` is left out.
    assert_eq!(issues("document.inspect", json!({"measure": true, "sketch_counts": null})), none);
    assert_eq!(issues("document.inspect", json!({"measure": "yes"})), ["`measure` must be true or false"]);
    for ok in
        [json!({"timeline": "summary", "bodies": "names"}), json!({"timeline": false, "bodies": false}), json!({"timeline": true, "bodies": null})]
    {
        assert_eq!(issues("document.inspect", ok.clone()), none, "{ok}");
    }
    for bad in [json!("full"), json!(1), json!(["Box"])] {
        assert_eq!(issues("document.inspect", json!({ "timeline": bad.clone() })), ["`timeline` must be true, false or \"summary\""], "{bad}");
        assert_eq!(issues("document.inspect", json!({ "bodies": bad.clone() })), ["`bodies` must be true, false or \"names\""], "{bad}");
    }
    // inspect.colored_components: one optional flag; anything but true or false, `null` included,
    // is the handler's own message.
    assert_eq!(issues("inspect.colored_components", json!({})), none);
    assert_eq!(issues("inspect.colored_components", json!({"enabled": true})), none);
    assert_eq!(issues("inspect.colored_components", json!({"enabled": false})), none);
    for bad in [json!(null), json!("yes"), json!(1), json!([])] {
        assert_eq!(issues("inspect.colored_components", json!({"enabled": bad.clone()})), ["enabled must be a boolean"], "{bad}");
    }
    assert_eq!(issues("inspect.colored_components", json!({"on": true})), ["unknown key `on`"]);
    // Neither list command takes a key.
    assert_eq!(issues("engine.commands", json!({"x": 1})), ["unknown key `x`"]);
    assert_eq!(issues("material.list", json!({"x": 1})), ["unknown key `x`"]);
}

/// The schemas say what the handlers need: `material.assign` can't do without `bodies` and
/// `material` or `entry` (one of them), though its type leaves them to the handler's message; `inspect.measure` takes
/// bodies or items.
#[test]
fn the_schemas_take_what_the_handlers_read() {
    let takes = |schema: schemars::Schema, cases: &[(Value, bool)]| {
        let schema = schema.as_value();
        for (p, takes) in cases {
            assert_eq!(conforms(schema, schema, p), *takes, "{p}");
        }
    };
    takes(
        input_schema_for::<MaterialAssignParams>(),
        &[
            (json!({"bodies": ["A"], "material": "Steel"}), true),
            (json!({"bodies": "A", "material": "Steel"}), true),
            (json!({"material": "Steel"}), false),
            (json!({"bodies": ["A"]}), false),
            (json!({"bodies": [], "material": "Steel"}), false),
            (json!({"bodies": ["A"], "material": 4}), false),
            (json!({"bodies": ["A"], "entry": "user.shop/material-steel"}), true),
            (json!({"bodies": ["A"], "material": "Steel", "entry": "user.shop/material-steel"}), false),
            (json!({"bodies": ["A"], "entry": 4}), false),
            (json!({"bodies": ["A"], "follow": true}), true),
            (json!({"bodies": ["A"], "follow": "yes"}), false),
            (json!({"bodies": ["A"], "follow": false}), false),
            (json!({"bodies": ["A"], "follow": false, "material": "Steel"}), true),
            (json!({"bodies": ["A"], "follow": false, "entry": "user.shop/material-steel"}), true),
            (json!({"bodies": ["A"], "follow": true, "material": "Steel"}), false),
            (json!({"bodies": ["A"], "follow": true, "entry": "user.shop/material-steel"}), false),
        ],
    );
    takes(
        input_schema_for::<MeasureParams>(),
        &[
            (json!({}), true),
            (json!({"bodies": ["A"], "names_only": true}), true),
            (json!({"bodies": "A"}), true),
            (json!({"bodies": null}), true),
            (json!({"items": [{"type": "body", "name": "A"}]}), true),
            (json!({"items": []}), false),
            (json!({"items": "x"}), false),
            (json!({"bodies": 5}), false),
            (json!({"names_only": "yes"}), false),
        ],
    );
    takes(
        input_schema_for::<SketchInspectParams>(),
        &[
            (json!({}), true),
            (json!({"sketch": 3}), true),
            (json!({"sketch": "Base"}), true),
            (json!({"sketch": null}), true),
            (json!({"sketch": -1}), false),
            (json!({"sketch": true}), false),
        ],
    );
    takes(
        input_schema_for::<DocumentInspectParams>(),
        &[
            (json!({"measure": true, "sketch_counts": false}), true),
            (json!({"measure": 1}), false),
            (json!({"timeline": "summary", "bodies": "names"}), true),
            (json!({"timeline": false, "bodies": true}), true),
            (json!({"timeline": "names"}), false),
            (json!({"bodies": ["Block"]}), false),
        ],
    );
    takes(input_schema_for::<CommandsParams>(), &[(json!({}), true), (json!({"x": 1}), false)]);
    takes(input_schema_for::<DocumentRevisionParams>(), &[(json!({}), true), (json!({"x": 1}), false)]);
    takes(
        input_schema_for::<ColoredComponentsParams>(),
        &[
            (json!({}), true),
            (json!({"enabled": true}), true),
            (json!({"enabled": false}), true),
            (json!({"enabled": null}), false),
            (json!({"enabled": "yes"}), false),
            (json!({"on": true}), false),
        ],
    );
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// A reply matches its output schema and, in Warn, carries `param_warnings` only when told to.
fn matches<T: schemars::JsonSchema>(id: &str, reply: &Value, warned: bool) {
    let schema = output_schema_for::<T>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, reply), "{id}: {reply} doesn't match {schema}");
    assert_eq!(reply.get("param_warnings").is_some(), warned, "{id}: {reply}");
}

/// A design with a box, a cylinder, a sheet metal body, a sketch of every curve kind with a
/// dimension, and a sketch that projects a face: returns the first sketch's feature id.
fn design(s: &mut Session) -> u64 {
    run(s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Block"}));
    run(s, "solid.cylinder", json!({"radius": 4, "height": 20, "base": [40, 0, 0], "body_name": "Shaft"}));
    run(s, "material.create", json!({"name": "Alloy", "density_g_cm3": 2.5, "color": "#ff0000"}));
    run(
        s,
        "material.create",
        json!({"name": "Painted", "density_g_cm3": 1.5, "color": "#00ff00", "pbr": {"metallic": 0.5, "roughness": 0.5, "dielectric_ior": 1.5}}),
    );
    run(s, "sheet.manage_rules", json!({"name": "R1", "thickness": "1 mm", "bend_radius": "1 mm", "active": true}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [60, 0], "p1": [100, 30]}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"sketch": "Base"}));
    run(s, "sketch.create", json!({"plane": "XZ", "name": "Shapes"}));
    run(s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 20]]}));
    run(s, "sketch.circle.center", json!({"center": [10, 10], "radius": 3}));
    run(s, "sketch.circle.center", json!({"center": [10, 10], "radius": 1}));
    run(s, "sketch.arc.three_point", json!({"start": [50, 0], "end": [60, 10], "through": [58, 3]}));
    run(s, "sketch.ellipse", json!({"center": [-30, 0], "major": [-20, 0], "minor_radius": 5}));
    run(s, "sketch.spline.fit_point", json!({"points": [[0, 40], [10, 50], [20, 40], [30, 50]]}));
    run(s, "sketch.spline.control_point", json!({"points": [[0, 60], [10, 70], [20, 60], [30, 70]]}));
    run(s, "sketch.conic", json!({"start": [0, 80], "end": [30, 80], "apex": [15, 100], "rho": 0.4}));
    run(s, "sketch.dimension", json!({"entities": ["c1"]}));
    run(s, "sketch.dimension", json!({"entities": ["l1"], "value": 40}));
    run(s, "sketch.construction", json!({"curves": ["l2"]}));
    let id = run(s, "sketch.inspect", json!({}))["id"].as_u64().unwrap_or_default();
    run(s, "sketch.finish", json!({}));
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Top"}));
    run(s, "sketch.project", json!({"refs": [{"face": [5, 10, 30], "body": "Block"}]}));
    run(s, "sketch.finish", json!({}));
    id
}

/// Real calls of `document.inspect` in Warn, each form: the replies match the output schema
/// without `param_warnings`, and say what the design has.
#[test]
fn document_inspect_replies_match_its_schema() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let shapes = design(&mut s);
    run(&mut s, "sketch.edit", json!({"sketch": shapes}));
    for p in [
        json!({}),
        json!({"measure": true}),
        json!({"sketch_counts": true}),
        json!({"measure": true, "sketch_counts": true}),
        json!({"measure": false, "sketch_counts": null}),
    ] {
        let r = run(&mut s, "document.inspect", p.clone());
        matches::<DocumentInspectResult>("document.inspect", &r, false);
        assert_eq!(r["active_sketch"], json!(shapes), "{r}");
        assert_eq!(r["bodies"].as_array().map(Vec::len), Some(3), "{p}: {r}");
        assert_eq!(r["bodies"][0].get("area_mm2").is_some(), p["measure"] == true, "{p}: {r}");
        assert_eq!(r["bodies"][0].get("feature").is_some(), p["measure"] != true, "{p}: {r}");
        assert_eq!(r["sketches"][0].get("plane").is_some(), p["sketch_counts"] == true, "{p}: {r}");
    }
    let r = run(&mut s, "document.inspect", json!({"measure": true}));
    assert!(r["params"].as_array().is_some_and(|p| p.iter().any(|x| x["name"].is_string() && x["model"] == true)), "{r}");
    assert!(r["timeline"].as_array().is_some_and(|t| t.iter().any(|x| x["type"].is_string() && x["ms"].is_number())), "{r}");
    run(&mut s, "browser.visibility", json!({"items": ["Shaft"], "visible": false}));
    let r = run(&mut s, "document.inspect", json!({}));
    matches::<DocumentInspectResult>("document.inspect", &r, false);
    assert_eq!(r["bodies"][1]["visible"], false, "{r}");
    // A body that a rolled-back later feature deletes says so.
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.remove", json!({"bodies": ["Shaft"]}));
    run(&mut s, "timeline.roll_to", json!({"feature": "Shapes"}));
    run(&mut s, "sketch.edit", json!({"sketch": shapes}));
    let r = run(&mut s, "document.inspect", json!({}));
    matches::<DocumentInspectResult>("document.inspect", &r, false);
    assert!(r["bodies"].as_array().is_some_and(|b| b.iter().any(|b| b["removed_later"] == true)), "{r}");
}

/// A parameter's `value` in `document.inspect` means what it means in `parameters.list`: mm
/// for a length and degrees for an angle, not the radians it is stored in; `display_value` is
/// in its own unit (#33364).
#[test]
fn document_inspect_reports_parameters_as_parameters_list_does() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    run(&mut s, "parameters.add", json!({"name": "head_phi", "expression": "10 deg"}));
    run(&mut s, "parameters.add", json!({"name": "width", "expression": "2 in", "unit": "in"}));
    let r = run(&mut s, "document.inspect", json!({}));
    matches::<DocumentInspectResult>("document.inspect", &r, false);
    let listed = run(&mut s, "parameters.list", json!({}));
    for (name, unit, value, shown) in [("head_phi", "deg", 10.0, 10.0), ("width", "in", 50.8, 2.0)] {
        let p = r["params"].as_array().and_then(|ps| ps.iter().find(|p| p["name"] == name)).cloned().unwrap_or_default();
        assert_eq!(p["unit"], unit, "{r}");
        assert_eq!(p["value"].as_f64(), Some(value), "{name}: {r}");
        assert_eq!(p["display_value"].as_f64(), Some(shown), "{name}: {r}");
        let l = listed["parameters"].as_array().and_then(|ps| ps.iter().find(|p| p["name"] == name)).cloned().unwrap_or_default();
        assert_eq!((&p["value"], &p["display_value"]), (&l["value"], &l["display_value"]), "{name}: {listed}");
    }
}

/// `history` names the steps `edit.undo` and `edit.redo` would take, the next one first, without
/// playing them; without it the reply is as it was.
#[test]
fn document_inspect_names_the_undo_and_redo_steps_without_playing_them() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0], "body_name": "Second"}));
    run(&mut s, "parameters.add", json!({"name": "t", "expression": "3 mm"}));
    let plain = run(&mut s, "document.inspect", json!({}));
    assert!(plain.get("undo_history").is_none() && plain.get("redo_history").is_none(), "{plain}");
    let labels = |r: &Value, key: &str| -> Vec<String> {
        r[key].as_array().map(|a| a.iter().map(|x| x["label"].as_str().unwrap_or_default().to_string()).collect()).unwrap_or_default()
    };

    let (undo, redo) = (s.undo.len(), s.redo.len());
    let r = run(&mut s, "document.inspect", json!({"history": true}));
    matches::<DocumentInspectResult>("document.inspect", &r, false);
    assert_eq!((s.undo.len(), s.redo.len()), (undo, redo), "nothing is played");
    let steps = labels(&r, "undo_history");
    assert_eq!(steps.len() as u64, r["undo"].as_u64().unwrap(), "{r}");
    assert!(steps.iter().all(|l| !l.is_empty()), "{r}");
    assert!(r["undo_history"][0]["steps"].as_u64().is_some_and(|n| n >= 1), "{r}");
    assert!(r.get("redo_history").is_none(), "no redo step yet: {r}");

    // The first label is the one `edit.undo` answers, and it moves to the redo list.
    let undone = run(&mut s, "edit.undo", json!({}));
    assert_eq!(undone["undone"], json!(steps[0]), "{undone}");
    let r = run(&mut s, "document.inspect", json!({"history": true}));
    assert_eq!(labels(&r, "undo_history"), steps[1..], "{r}");
    assert_eq!(labels(&r, "redo_history"), [steps[0].clone()], "{r}");
    assert_eq!(r["redo"], json!(1));
    // Without `history` the counts are all there is.
    let r = run(&mut s, "document.inspect", json!({"history": false}));
    assert!(r.get("undo_history").is_none() && r.get("redo_history").is_none(), "{r}");
}

/// `timeline` and `bodies` make a large design's reply small (#14162): a summary row has only
/// what the feature is and the states it has, `"names"` lists only body names and measures
/// nothing, `false` leaves either out. The default reply is as it was; a bad value is refused
/// by the handler too, with the check off.
#[test]
fn document_inspect_gives_a_short_timeline_and_body_names_when_asked() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    design(&mut s);
    // A feature that fails: a box whose length goes to zero.
    run(&mut s, "parameters.change", json!({"name": "t", "expression": "5 mm"}));
    run(&mut s, "solid.box", json!({"length": "t", "width": 5, "height": 5, "corner": [80, 0, 0], "body_name": "Broken"}));
    run(&mut s, "parameters.change", json!({"name": "t", "expression": "0 mm"}));
    let keys = |row: &Value| -> Vec<String> {
        let mut k: Vec<String> = row.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
        k.sort();
        k
    };
    let full = run(&mut s, "document.inspect", json!({"measure": true}));
    for row in full["timeline"].as_array().unwrap() {
        assert_eq!(keys(row), ["error", "id", "ms", "name", "rolled_back", "suppressed", "type", "warning"], "the default row: {row}");
    }
    assert_eq!(run(&mut s, "document.inspect", json!({"measure": true, "timeline": true, "bodies": true})), full);
    let failing = full["timeline"].as_array().unwrap().iter().filter(|f| !f["error"].is_null()).count();
    assert_eq!(failing, 1, "the zero-length box fails: {full}");

    let short = run(&mut s, "document.inspect", json!({"measure": true, "timeline": "summary", "bodies": "names"}));
    matches::<DocumentInspectResult>("document.inspect", &short, false);
    let rows = short["timeline"].as_array().unwrap();
    assert_eq!(rows.len(), full["timeline"].as_array().unwrap().len(), "{short}");
    for (row, was) in rows.iter().zip(full["timeline"].as_array().unwrap()) {
        let mut want = vec!["id", "name", "type"];
        if !was["error"].is_null() {
            want.push("error");
        }
        if !was["warning"].is_null() {
            want.push("warning");
        }
        want.sort();
        assert_eq!(keys(row), want, "{row} from {was}");
        assert_eq!(
            (&row["id"], &row["name"], &row["type"], &row.get("error")),
            (&was["id"], &was["name"], &was["type"], &was.get("error").filter(|e| !e.is_null()))
        );
    }
    let names: Vec<&Value> = full["bodies"].as_array().unwrap().iter().map(|b| &b["name"]).collect();
    assert_eq!(short["bodies"].as_array().unwrap().iter().collect::<Vec<_>>(), names, "names only, nothing measured: {short}");
    let size = |r: &Value| r["timeline"].to_string().len() + r["bodies"].to_string().len();
    assert!(size(&short) * 3 < size(&full), "timeline and bodies: {} vs {} bytes", size(&short), size(&full));
    // Everything else is as it was.
    for key in ["params", "sketches", "undo", "marker", "selection"] {
        assert_eq!(short[key], full[key], "{key}");
    }

    let none = run(&mut s, "document.inspect", json!({"timeline": false, "bodies": false}));
    matches::<DocumentInspectResult>("document.inspect", &none, false);
    assert!(none.get("timeline").is_none() && none.get("bodies").is_none(), "{none}");
    assert_eq!(none["params"], full["params"]);

    // A rolled-back or suppressed feature says so in its summary row.
    run(&mut s, "timeline.roll_to", json!({"feature": "Shapes"}));
    let rolled = run(&mut s, "document.inspect", json!({"timeline": "summary"}));
    assert!(rolled["timeline"].as_array().unwrap().iter().any(|f| f["rolled_back"] == true), "{rolled}");
    assert!(rolled["timeline"].as_array().unwrap().iter().all(|f| f.get("rolled_back").is_none_or(|r| r == true)), "{rolled}");

    // The handler refuses a bad value itself (with the check off as well).
    let mut off = Session { param_check: ParamCheck::Off, ..Session::default() };
    for (p, want) in [
        (json!({"timeline": "full"}), "`timeline` must be true, false or \"summary\""),
        (json!({"bodies": ["Block"]}), "`bodies` must be true, false or \"names\""),
    ] {
        let e = off.execute("document.inspect", &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains(want), "{p}: {e}");
    }
}

#[test]
fn document_inspect_lists_timeline_folders_and_their_direct_members() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let initial = run(&mut s, "document.inspect", json!({"bodies": false}));
    assert_eq!(initial["timeline_folders"], json!([]));

    run(&mut s, "solid.box", json!({"name": "Box", "length": 10, "width": 10, "height": 10}));
    let feature = s.doc.features[0].id;
    run(&mut s, "component.create", json!({"name": "Part"}));
    let hinge = run(&mut s, "joint.as_built", json!({"type": "revolute", "a": 0, "b": "Part", "name": "Hinge"}));
    let joint = hinge["joint"].as_u64().unwrap();
    let parent = run(&mut s, "timeline.group", json!({"name": "Parent"}))["group"].as_u64().unwrap();
    let child = run(&mut s, "timeline.group", json!({"name": "Features", "features": [feature], "parent": parent}))["group"].as_u64().unwrap();
    let empty = run(&mut s, "timeline.group", json!({"name": "Empty"}))["group"].as_u64().unwrap();
    let joint_folder = run(&mut s, "timeline.group", json!({"name": "Joints", "joints": [joint]}))["group"].as_u64().unwrap();
    let expected = [
        json!({"id": parent, "name": "Parent", "parent": null, "features": [], "joints": []}),
        json!({"id": child, "name": "Features", "parent": parent, "features": [feature], "joints": []}),
        json!({"id": empty, "name": "Empty", "parent": null, "features": [], "joints": []}),
        json!({"id": joint_folder, "name": "Joints", "parent": null, "features": [], "joints": [joint]}),
    ];

    for params in [json!({"bodies": false}), json!({"timeline": "summary", "bodies": false})] {
        let reply = run(&mut s, "document.inspect", params);
        matches::<DocumentInspectResult>("document.inspect", &reply, false);
        let folders = reply["timeline_folders"].as_array().unwrap();
        assert_eq!(folders.len(), expected.len(), "{reply}");
        for folder in &expected {
            assert!(folders.contains(folder), "{folder} missing from {reply}");
        }
        assert!(reply["timeline"].as_array().unwrap().iter().any(|row| row["id"] == feature), "{reply}");
    }

    let reply = run(&mut s, "document.inspect", json!({"timeline": false, "bodies": false}));
    matches::<DocumentInspectResult>("document.inspect", &reply, false);
    assert!(reply.get("timeline_folders").is_none(), "{reply}");
}

/// #16740: `document.revision` answers the design's id and the revision its contents were last
/// seen under: the same pair while nothing changes, the same id and another number after an
/// edit, and a reply that matches the published output schema in both cases.
#[test]
fn document_revision_replies_match_its_schema() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let first = run(&mut s, "document.revision", json!({}));
    matches::<RevisionResult>("document.revision", &first, false);
    assert!(first["document_id"].as_str().is_some_and(|id| !id.is_empty()), "{first}");
    assert!(first["revision"].is_number(), "{first}");
    let again = run(&mut s, "document.revision", json!({}));
    assert_eq!(again, first, "the same design answers the same revision twice: {first} {again}");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let after = run(&mut s, "document.revision", json!({}));
    matches::<RevisionResult>("document.revision", &after, false);
    assert_eq!(after["document_id"], first["document_id"], "{first} {after}");
    assert_ne!(after["revision"], first["revision"], "{first} {after}");
}

#[test]
fn doc_info_answers_for_the_open_designs_file() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let untitled = run(&mut s, "doc.info", json!({}));
    matches::<DocInfoResult>("doc.info", &untitled, false);
    matches::<DocInfoResult>("doc.info", &run(&mut s, "doc.info", json!({"pth": "a.sc"})), true);
    let id = s.document_id.clone();
    assert_eq!(
        untitled,
        json!({"path": null, "read_only": false, "unsaved": false, "disk": null, "document_id": id, "version": env!("CARGO_PKG_VERSION")})
    );
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    assert_eq!(run(&mut s, "doc.info", json!({}))["unsaved"], true);
    let dir = std::env::temp_dir().join(format!("solidcraft-doc-info-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("Bracket.sc").to_string_lossy().into_owned();
    run(&mut s, "file.save_as", json!({"path": file}));
    let saved = run(&mut s, "doc.info", json!({}));
    matches::<DocInfoResult>("doc.info", &saved, false);
    assert_eq!(
        (saved["path"].as_str(), saved["read_only"].as_bool(), saved["unsaved"].as_bool()),
        (Some(file.as_str()), Some(false), Some(false)),
        "{saved}"
    );
    assert_eq!(saved["document_id"], untitled["document_id"], "a save keeps the id");
    assert_eq!(saved["disk"]["len"].as_u64(), std::fs::metadata(&file).ok().map(|m| m.len()), "{saved}");
    let ns = saved["disk"]["modified_ns"].as_str().unwrap_or_default();
    assert!(!ns.is_empty() && ns.bytes().all(|b| b.is_ascii_digit()), "{saved}");
    assert_eq!(run(&mut s.scratch().scratch(), "doc.info", json!({})), saved, "a copy of a copy has no path and still names the file");
    // As in a plugin run: the snapshot answers while the copy is that design, however it changes...
    let mut in_run = s.scratch();
    in_run.plugin_state.caller_design = Some(s.doc_info());
    run(&mut in_run, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
    assert_eq!(run(&mut in_run, "doc.info", json!({})), saved, "the design as it was before the run");
    // ...and a design the run opens answers for itself.
    run(&mut in_run, "doc.open", json!({"path": file, "read_only": true}));
    let reopened = run(&mut in_run, "doc.info", json!({}));
    assert_eq!((reopened["read_only"].as_bool(), reopened["unsaved"].as_bool()), (Some(true), Some(false)), "{reopened}");
    assert_ne!(reopened["document_id"], saved["document_id"], "{reopened}");
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": file, "read_only": true}));
    let read_only = run(&mut opened, "doc.info", json!({}));
    assert_eq!(
        (read_only["path"].as_str(), read_only["read_only"].as_bool(), read_only["unsaved"].as_bool()),
        (opened.path.as_deref(), Some(true), Some(false)),
        "{read_only}"
    );
    assert_ne!(read_only["document_id"], saved["document_id"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `inspect.measure` in each form: bodies (with sheet metal and a material), names only, one
/// item and two, in Warn without warnings. Everything it ignores with `items` is ignored.
#[test]
fn measure_replies_match_its_schema() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let shapes = design(&mut s);
    run(&mut s, "material.assign", json!({"bodies": ["Block"], "material": "Alloy"}));
    let id = "inspect.measure";
    let all = run(&mut s, id, json!({}));
    matches::<MeasureResult>(id, &all, false);
    assert_eq!(all["body_count"], 3, "{all}");
    assert_eq!(all["bodies"][0]["material"], "Alloy", "{all}");
    assert!((all["bodies"][0]["mass_g"].as_f64().unwrap_or_default() - 15.0).abs() < 1e-6, "{all}");
    assert!(all["bodies"].as_array().is_some_and(|b| b.iter().any(|b| b["sheet_metal"] == true)), "{all}");
    assert_eq!(all["total"]["open_bodies_skipped"], 0, "{all}");
    for p in [json!({"bodies": ["Block"]}), json!({"bodies": "Shaft", "names_only": false}), json!({"bodies": null})] {
        matches::<MeasureResult>(id, &run(&mut s, id, p), false);
    }
    // #40224: `body` measures that body alone, as `bodies` with its one name does. The block is
    // 10 × 20 × 30.
    let one = run(&mut s, id, json!({"body": "Block", "bodies": null}));
    matches::<MeasureResult>(id, &one, false);
    assert_eq!(one, run(&mut s, id, json!({"bodies": ["Block"]})));
    assert_eq!(one["body_count"], 1, "{one}");
    assert!((one["total"]["volume_mm3"].as_f64().unwrap_or_default() - 6000.0).abs() < 1e-6, "{one}");
    assert_eq!(run(&mut s, id, json!({"body": "Block", "count_only": true})), json!({"body_count": 1}));
    assert_eq!(run(&mut s, id, json!({"body": null}))["body_count"], 3);
    let names = run(&mut s, id, json!({"names_only": true}));
    assert_eq!(names["bodies"][0], json!({"name": "Block", "definition": "Block"}), "{names}");
    matches::<MeasureResult>(id, &names, false);
    matches::<MeasureResult>(id, &run(&mut s, id, json!({"bodies": ["Block"], "names_only": true})), false);
    let summary = run(&mut s, id, json!({"summary": true}));
    matches::<MeasureResult>(id, &summary, false);
    assert_eq!(summary["body_count"], 3, "{summary}");
    assert_eq!(summary["total"]["volume_mm3"], all["total"]["volume_mm3"], "{summary}");
    assert_eq!(summary["total"]["bbox"], all["total"]["bbox"], "{summary}");
    assert!(summary["total"]["bbox"]["min"].is_array() && summary["total"]["bbox"]["max"].is_array(), "{summary}");
    assert!(summary["bodies"][0].get("material").is_none(), "summary drops full-only fields: {summary}");

    let face = |body: &str, p: [i32; 3]| json!({"type": "face", "body": body, "point": p});
    let curve = |c: &str| json!({"type": "sketch_curve", "id": c, "sketch": shapes});
    for items in [
        json!([face("Block", [5, 10, 30])]),
        json!([face("Shaft", [44, 0, 10])]),
        json!([face("Block", [5, 10, 30]), face("Block", [5, 10, 0])]),
        json!([face("Block", [5, 10, 30]), face("Block", [10, 10, 15])]),
        json!([face("Shaft", [44, 0, 10]), face("Block", [5, 10, 30])]),
        json!([{"type": "edge", "body": "Block", "point": [5, 0, 30]}, {"type": "edge", "body": "Block", "point": [5, 20, 30]}]),
        json!([{"type": "body", "name": "Block"}]),
        json!([{"type": "body", "name": "Block"}, {"type": "body", "name": "Shaft"}]),
        json!([{"type": "vertex", "body": "Block", "point": [0, 0, 0]}, {"type": "vertex", "body": "Block", "point": [10, 20, 30]}]),
        json!([curve("c1")]),
        json!([curve("a1")]),
        json!([curve("l1")]),
        json!([curve("c1"), curve("c2")]),
        json!([curve("l1"), curve("l2")]),
        json!([curve("c1"), curve("l1")]),
        json!([curve("a1"), face("Block", [5, 10, 30])]),
    ] {
        let r = run(&mut s, id, json!({ "items": items }));
        matches::<MeasureResult>(id, &r, false);
        assert!(r["items"].as_array().is_some_and(|i| i.len() == items.as_array().map_or(0, Vec::len)), "{r}");
    }
    let one = run(&mut s, id, json!({"items": [curve("c1")]}));
    assert!(one["diameter"] == 6.0 && one["circumference"].is_number() && one["center"].is_array(), "{one}");
    let arc = run(&mut s, id, json!({"items": [curve("a1")]}));
    assert!(arc["arc_length"].is_number() && arc["angle_deg"].is_number() && arc.get("circumference").is_none(), "{arc}");
    let two = run(&mut s, id, json!({"items": [face("Block", [5, 10, 30]), face("Block", [5, 10, 0])]}));
    assert!(two["distance_mm"] == 30.0 && two["min"] == 30.0 && two["measure"] == "min" && two["angle_deg"].is_number(), "{two}");
    let pair = run(&mut s, id, json!({"items": [curve("c1"), curve("c2")]}));
    assert!(pair["measure"] == "center" && pair["center_distance"].is_number(), "{pair}");
    // With `items`, `bodies` and `names_only` are not read at all.
    let r = run(&mut s, id, json!({"items": [face("Block", [5, 10, 30])], "bodies": 7, "names_only": "yes"}));
    matches::<MeasureResult>(id, &r, false);
}

/// `sketch.inspect` of every curve kind, a dimension and a projected link, by id, by name and as
/// the sketch being edited, in Warn without warnings.
#[test]
fn sketch_inspect_replies_match_its_schema() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let shapes = design(&mut s);
    let id = "sketch.inspect";
    for p in [json!({"sketch": shapes}), json!({"sketch": "Shapes"}), json!({"sketch": "Top"}), json!({"sketch": "Base"})] {
        matches::<SketchInspected>(id, &run(&mut s, id, p), false);
    }
    let r = run(&mut s, id, json!({"sketch": "Shapes"}));
    let kinds: Vec<&str> = r["curves"].as_array().into_iter().flatten().filter_map(|c| c["type"].as_str()).collect();
    for kind in ["line", "circle", "arc", "ellipse", "spline", "conic"] {
        assert!(kinds.contains(&kind), "{kind} in {kinds:?}");
    }
    assert!(
        r["constraints"].as_array().is_some_and(|c| c.iter().any(|c| c["param"].is_string() && c["expression"].is_string() && c["type"].is_string())),
        "{r}"
    );
    assert!(r["profiles"][0]["holes"].is_array() && r["points"][0]["link"].is_null(), "{r}");
    assert!(r["profiles"][0]["outer_pieces"].is_array() && r["profiles"][0]["hole_pieces"].is_array(), "{r}");
    let top = run(&mut s, id, json!({"sketch": "Top"}));
    assert!(top["links"][0]["id"].is_string() && top["curves"][0]["link"].is_string(), "{top}");
    run(&mut s, "sketch.edit", json!({"sketch": "Shapes"}));
    for p in [json!({}), json!({"sketch": null}), json!({"sketch": shapes.to_string()})] {
        let r = run(&mut s, id, p);
        matches::<SketchInspected>(id, &r, false);
        assert_eq!(r["name"], "Shapes", "{r}");
    }
}

#[test]
fn sketch_inspect_reports_ordered_trimmed_profile_pieces() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Two"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 20], [0, 20], [0, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[20, 10], [60, 10], [60, 30], [20, 30], [20, 10]]}));
    let r = run(&mut s, "sketch.inspect", json!({}));
    matches::<SketchInspected>("sketch.inspect", &r, false);
    let profiles = r["profiles"].as_array().unwrap();
    assert_eq!(profiles.len(), 3, "{r}");
    let piece = |profile: &Value, curve: &str| profile["outer_pieces"].as_array().unwrap().iter().find(|pc| pc["curve"] == curve).cloned().unwrap();
    let p0 =
        profiles.iter().find(|p| (p["area_mm2"].as_f64().unwrap() - 600.0).abs() < 1e-6 && p["centroid_sketch"][0].as_f64().unwrap() < 30.0).unwrap();
    let p2 = profiles.iter().find(|p| (p["area_mm2"].as_f64().unwrap() - 200.0).abs() < 1e-6).unwrap();
    assert_eq!(piece(p0, "l2")["start"], json!([40.0, 0.0]));
    assert_eq!(piece(p0, "l2")["end"], json!([40.0, 10.0]));
    assert_eq!(piece(p0, "l2")["params"], json!([0.0, 0.5]));
    assert_eq!(piece(p0, "l5")["start"], json!([40.0, 10.0]));
    assert_eq!(piece(p0, "l5")["end"], json!([20.0, 10.0]));
    assert_eq!(piece(p0, "l5")["params"], json!([0.5, 0.0]));
    assert_eq!(piece(p2, "l2")["start"], json!([40.0, 10.0]));
    assert_eq!(piece(p2, "l2")["end"], json!([40.0, 20.0]));
    assert_eq!(piece(p2, "l2")["params"], json!([0.5, 1.0]));
    // Verify the loop is closed in order.
    for profile in profiles {
        let pcs = profile["outer_pieces"].as_array().unwrap();
        assert!(!pcs.is_empty(), "{profile}");
        for i in 0..pcs.len() {
            let end = &pcs[i]["end"];
            let next_start = &pcs[(i + 1) % pcs.len()]["start"];
            assert_eq!(end, next_start, "open loop in {profile}");
        }
    }
    // Circle hole inside a rectangle populates hole_pieces in CW order.
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    run(&mut s, "sketch.line", json!({"points": [[-20, -20], [20, -20], [20, 20], [-20, 20], [-20, -20]]}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5, "id": "hole"}));
    let plate_r = run(&mut s, "sketch.inspect", json!({}));
    matches::<SketchInspected>("sketch.inspect", &plate_r, false);
    let plate = plate_r["profiles"].as_array().unwrap().iter().find(|p| p["holes"].as_array().unwrap().len() == 1).unwrap();
    let hole_pieces = plate["hole_pieces"].as_array().unwrap();
    assert_eq!(hole_pieces.len(), 1);
    assert_eq!(hole_pieces[0].as_array().unwrap().len(), 1);
    assert_eq!(hole_pieces[0][0]["curve"], "hole");
    assert_eq!(hole_pieces[0][0]["params"], json!([1.0, 0.0]));
}

#[test]
fn sketch_inspect_world_plane_follows_occurrence_context() {
    use solidcraft_geom::prelude::*;

    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let parent = run(&mut s, "component.create", json!({"name": "Assembly", "grounded": false}));
    let leaf = run(&mut s, "component.create", json!({"name": "Carrier", "grounded": false}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Mount"}))["sketch"].clone();
    run(&mut s, "sketch.circle.center", json!({"center": [10, 20], "radius": 1, "id": "mount"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "occurrence.move", json!({"occurrence": leaf["occurrence"], "translate": [5, 0, 0]}));
    let copy = run(&mut s, "occurrence.copy", json!({"component": parent["component"], "parent": 0}));
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": copy["occurrence"], "to_matrix": [[0, 0, 1, 100], [0, 1, 0, 50], [-1, 0, 0, 30]], "capture": false}),
    );
    let local = json!({"origin": [0.0, 0.0, 0.0], "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, 1.0, 0.0]});
    for (activation, origin, x_dir, normal, center) in [
        (
            json!({"component": leaf["component"], "occurrence": leaf["occurrence"], "path": [copy["occurrence"], leaf["occurrence"]]}),
            [100.0, 50.0, 25.0],
            [0.0, 0.0, -1.0],
            [1.0, 0.0, 0.0],
            [100.0, 70.0, 15.0],
        ),
        (json!({"component": leaf["component"]}), [5.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [15.0, 20.0, 0.0]),
        // Inspecting another component's repeated sketch uses its first placement too.
        (json!({"component": 0}), [5.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [15.0, 20.0, 0.0]),
    ] {
        run(&mut s, "component.activate", activation);
        let context = (s.active_component, s.active_occurrence_path.clone(), s.active_sketch, s.revision, s.pending_moves.clone());
        let doc = s.doc.clone();
        let model = s.model.state();
        let inspected = run(&mut s, "sketch.inspect", json!({"sketch": sketch}));
        assert_eq!(
            (s.active_component, s.active_occurrence_path.clone(), s.active_sketch, s.revision, s.pending_moves.clone()),
            context,
            "inspection leaves authoring context and pending moves unchanged"
        );
        assert!(std::sync::Arc::ptr_eq(&s.doc, &doc), "inspection does not change the document");
        assert!(std::sync::Arc::ptr_eq(&s.model.state(), &model), "inspection does not rebuild the model");
        matches::<SketchInspected>("sketch.inspect", &inspected, false);
        assert_eq!(inspected["plane"], local, "the evaluated plane keeps its component-local frame");
        assert_eq!(inspected["world_plane"], json!({"origin": origin, "x_dir": x_dir, "y_dir": [0.0, 1.0, 0.0]}));
        let plane: cad_values::Plane = serde_json::from_value(inspected["world_plane"].clone()).unwrap();
        assert_eq!(<[f64; 3]>::from(plane.normal()), normal);
        let point = inspected["points"].as_array().unwrap().iter().find(|p| p["id"] == "mount.center").unwrap();
        assert_eq!(point["world"], json!(center));
        assert_eq!(<[f64; 3]>::from(plane.to_world(cad_values::Vec2::new(10.0, 20.0))), center);
        let schema = output_schema_for::<SketchInspected>();
        let mut missing = inspected.clone();
        missing.as_object_mut().unwrap().remove("world_plane");
        assert!(!conforms(schema.as_value(), schema.as_value(), &missing), "world_plane must always be present");
    }
}

/// `material.assign` (a name, a list, the default material) and `material.list` (built-in
/// materials and the design's, with and without a look) in Warn without warnings.
#[test]
fn material_replies_match_their_schemas() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    design(&mut s);
    let id = "material.assign";
    let r = run(&mut s, id, json!({"bodies": ["Block"], "material": "alloy"}));
    assert_eq!(r, json!({"bodies": ["Block"], "material": "Alloy"}));
    matches::<MaterialAssignResult>(id, &r, false);
    let r = run(&mut s, id, json!({"bodies": "Shaft", "material": " steel "}));
    assert_eq!(r["material"], "Steel", "{r}");
    matches::<MaterialAssignResult>(id, &r, false);
    matches::<MaterialAssignResult>(id, &run(&mut s, id, json!({"bodies": ["Block", "Shaft"], "material": "Painted"})), false);
    matches::<MaterialAssignResult>(id, &run(&mut s, id, json!({"bodies": ["Block"], "material": "Steel"})), false);

    let listed = run(&mut s, "material.list", json!({}));
    matches::<MaterialListResult>("material.list", &listed, false);
    let materials = listed["materials"].as_array().cloned().unwrap_or_default();
    assert_eq!(materials[0].as_object().map(|m| m.len()), Some(2), "{listed}");
    let mine = |name: &str| materials.iter().find(|m| m["name"] == name).cloned().unwrap_or_default();
    assert!(mine("Alloy")["user"] == true && mine("Alloy")["appearance"]["color"] == "#ff0000", "{listed}");
    assert!(mine("Painted")["appearance"]["pbr"]["metallic"] == 0.5, "{listed}");
    assert!(mine("Steel").get("user").is_none() && mine("Steel").get("appearance").is_none(), "{listed}");
    run(&mut s, "material.create", json!({"name": "Bare", "density_g_cm3": 1.0}));
    let listed = run(&mut s, "material.list", json!({}));
    matches::<MaterialListResult>("material.list", &listed, false);
    let bare = listed["materials"].as_array().into_iter().flatten().find(|m| m["name"] == "Bare").cloned().unwrap_or_default();
    assert!(bare["appearance"].is_null() && bare["user"] == true, "{listed}");
}

/// `engine.commands` replies with a list, which carries no `param_warnings`: Strict is where a
/// stray key is refused. The list has every command, and each entry matches its schema.
#[test]
fn the_command_list_matches_its_schema() {
    let mut strict = Session { param_check: ParamCheck::Strict, ..Session::default() };
    run(&mut strict, "inspect.colored_components", json!({"enabled": true}));
    let list = run(&mut strict, "engine.commands", json!({}));
    let schema = output_schema_for::<Vec<CommandEntry>>();
    assert!(conforms(schema.as_value(), schema.as_value(), &list), "{list}");
    assert_eq!(list.as_array().map(Vec::len), Some(crate::command_specs().len()));
    let colors = list.as_array().unwrap().iter().find(|c| c["id"] == "inspect.colored_components").unwrap();
    assert_eq!(colors["state"], json!({"checked": true, "pressed": true}));
    assert_eq!(run(&mut strict, "engine.describe", json!({"command": "INSPECT.COLORED_COMPONENTS"}))["state"], colors["state"]);
    assert!(list.as_array().is_some_and(|l| l.iter().any(|c| c["id"] == "engine.commands" && c["enabled"] == true && c["shortcut"].is_null())));
    assert!(list.as_array().is_some_and(|l| l.iter().any(|c| c["id"] == "inspect.measure" && c["shortcut"] == "I")));
    let error = strict.execute("engine.commands", &json!({"lst": 1})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(error.contains("unknown key `lst`"), "{error}");
    let mut warn = Session { param_check: ParamCheck::Warn, ..Session::default() };
    assert!(run(&mut warn, "engine.commands", json!({"lst": 1})).is_array());
}

#[test]
fn command_list_reports_default_ribbon_placements() {
    let list = run(&mut Session::default(), "engine.commands", json!({}));
    let entries = list.as_array().unwrap();
    let entry = |id: &str| entries.iter().find(|c| c["id"] == id).unwrap();
    assert!(entry("sketch.create")["ribbon"].as_array().unwrap().contains(&json!({
        "tab": "Model", "group": "Sketch", "label": "New Sketch", "in_menu": false
    })));
    assert_eq!(entry("sketch.create")["label"], "Create Sketch");
    assert!(entry("parameters.change")["ribbon"].as_array().unwrap().iter().any(|p| p["group"] == "Configure"));
    assert_eq!(entry("sketch.solve")["ribbon"], json!([]));
}

#[test]
fn every_default_ribbon_button_is_in_the_command_list() {
    let list = run(&mut Session::default(), "engine.commands", json!({}));
    let specs = crate::command_specs();
    for section in crate::ribbon::SECTIONS {
        let (commands, promoted) = crate::ribbon::layout(section.tab, section.panel, &specs).unwrap();
        for command in commands.iter().take(promoted) {
            let entry = list.as_array().unwrap().iter().find(|c| c["id"] == command.id).unwrap();
            let placements = entry["ribbon"].as_array().unwrap();
            assert!(
                placements.iter().any(|p| {
                    p["tab"].as_str().unwrap().eq_ignore_ascii_case(match section.tab {
                        "DRAWING PARTS" => "Parts & Tables",
                        tab => tab.strip_prefix("DRAWING ").unwrap_or(tab),
                    }) && p["group"].as_str().unwrap().eq_ignore_ascii_case(section.panel)
                        && p["label"] == crate::ribbon::ribbon_button_label(command)
                        && p["in_menu"] == false
                }),
                "{} in {}/{}: {placements:?}",
                command.id,
                section.tab,
                section.panel
            );
        }
    }
}

/// A misspelt key runs in Warn and is reported, with a reply that still matches its schema.
#[test]
fn a_misspelt_key_is_reported_in_warn() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let shapes = design(&mut s);
    let schemas = |id: &str| match id {
        "document.inspect" => output_schema_for::<DocumentInspectResult>(),
        "inspect.measure" => output_schema_for::<MeasureResult>(),
        "material.assign" => output_schema_for::<MaterialAssignResult>(),
        "material.list" => output_schema_for::<MaterialListResult>(),
        "document.revision" => output_schema_for::<RevisionResult>(),
        "inspect.colored_components" => output_schema_for::<ColoredComponentsResult>(),
        _ => output_schema_for::<SketchInspected>(),
    };
    for (id, p, suggestion) in [
        ("document.inspect", json!({"mesure": true}), "measure"),
        ("document.inspect", json!({"sketch_count": true}), "sketch_counts"),
        ("inspect.measure", json!({"bodes": ["Block"]}), "bodies"),
        ("inspect.measure", json!({"name_only": true}), "names_only"),
        ("material.assign", json!({"bodies": ["Block"], "materal": "Steel", "material": "Steel"}), "material"),
        ("material.list", json!({"materials": true}), ""),
        ("document.revision", json!({"revison": 1}), ""),
        ("inspect.colored_components", json!({"enable": true}), "enabled"),
        ("sketch.inspect", json!({"sketch": shapes, "sketchs": 1}), "sketch"),
    ] {
        let r = run(&mut s, id, p.clone());
        let warnings: Vec<&str> = r["param_warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        assert_eq!(warnings.len(), 1, "{id} {p}: {r}");
        assert!(warnings[0].starts_with("unknown key `") && warnings[0].contains(suggestion), "{id}: {warnings:?}");
        let schema = schemas(id);
        assert!(conforms(schema.as_value(), schema.as_value(), &r), "{id}: {r}");
    }
}

/// Shapes the real designs above don't reach: a body whose measurement failed with a partial
/// count, and the null coordinates of two planes that meet.
#[test]
fn rare_reply_shapes_serialize_as_before_and_match_the_schema() {
    use super::{BodyFailure, BodyMeasurement, BodyOutcome, Measured, MeasuredItems};
    let failed = BodyMeasurement {
        name: "B".into(),
        outcome: BodyOutcome::Failed(BodyFailure { error: "boom".into(), faces: Some(2), edges: None, vertices: None }),
    };
    assert_eq!(serde_json::to_value(&failed).unwrap_or_default(), json!({"name": "B", "error": "boom", "faces": 2}));
    let items = MeasuredItems { from: Some([f64::NAN, 0.0, 0.0]), distance_mm: Some(0.0), ..MeasuredItems::default() };
    let reply = serde_json::to_value(MeasureResult { measured: Measured::Items(Box::new(items)), param_warnings: Vec::new() }).unwrap_or_default();
    assert_eq!(reply["from"], json!([null, 0.0, 0.0]));
    let schema = output_schema_for::<MeasureResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
}

/// #11945: each body lists the features that built it, in timeline order: its own box, the fillet
/// that changed it, and the cutting box a Combine consumed into it with that Combine. Another body
/// keeps only its own. Rolled back before the Combine, neither it nor the tool's box are listed.
#[test]
fn body_features_list_what_built_each_body() {
    let schema = output_schema_for::<ModelBodyFeatures>();
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    let id = |r: Value| r["feature"].as_u64().unwrap_or_else(|| panic!("{r}"));
    let a = id(run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "A"})));
    let b =
        id(run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [50, 0, 0], "operation": "new", "body_name": "B"})));
    let fillet = id(run(&mut s, "solid.fillet", json!({"body": "A", "edges": [[10, 0, 10]], "radius": 1})));
    let tool =
        id(run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 20, "corner": [5, 5, -5], "operation": "new", "body_name": "T"})));
    let combine = id(run(&mut s, "solid.combine", json!({"target": "A", "tools": ["T"], "operation": "cut"})));

    let listed = |r: &Value, body: &str| -> Vec<u64> {
        let entry = r["bodies"].as_array().into_iter().flatten().find(|e| e["body"] == body).unwrap_or_else(|| panic!("no {body} in {r}"));
        entry["features"].as_array().into_iter().flatten().filter_map(|f| f["id"].as_u64()).collect()
    };
    let r = run(&mut s, "model.body_features", json!({}));
    assert!(conforms(schema.as_value(), schema.as_value(), &r), "{r}");
    assert!(r.get("param_warnings").is_none(), "{r}");
    assert_eq!(listed(&r, "A"), vec![a, fillet, tool, combine], "{r}");
    assert_eq!(listed(&r, "B"), vec![b], "{r}");
    assert_eq!(r["bodies"].as_array().map(Vec::len), Some(2), "the consumed tool is gone: {r}");
    assert_eq!(r["bodies"][0]["features"][1]["name"], s.doc.feature(fillet).map(|f| f.name.clone()).unwrap_or_default().as_str());

    // One body, and the Session data the browser reads agree.
    let one = run(&mut s, "model.body_features", json!({"body": "B"}));
    assert_eq!((one["bodies"].as_array().map(Vec::len), listed(&one, "B")), (Some(1), vec![b]), "{one}");
    assert_eq!(s.body_features().get("A"), Some(&vec![a, fillet, tool, combine]));

    run(&mut s, "timeline.rollback", json!({"position": 3}));
    assert_eq!(s.body_features().get("A"), Some(&vec![a, fillet]));
    assert_eq!(s.body_features().get("B"), Some(&vec![b]));

    // A misspelt key warns; an unknown body is refused.
    let warned = run(&mut s, "model.body_features", json!({"bdy": "A"}));
    assert!(warned.get("param_warnings").is_some(), "{warned}");
    assert!(s.execute("model.body_features", &json!({"body": "Nope"})).is_err());
}

fn setback_bend(relief: &str, setback: &str) -> Session {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"active":true,"bend_radius":"1 mm","k_factor":0.3,"name":"R","thickness":"1 mm"}));
    run(&mut s, "sketch.create", json!({"name":"S","plane":{"origin":[0,0,0],"x_dir":[1,0,0],"y_dir":[0,1,0]},"project_edges":false}));
    run(&mut s, "sketch.line", json!({"points":[[0,0],[0,40],[40,40]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"curves":["l1","l2"],"distance":"50 mm","name":"Base","orientation":"side1","sketch":"S","type":"contour"}));
    run(
        &mut s,
        "sheet.flange",
        json!({
            "type":"edge","edges":[[20,39,0]],"angle":"90 deg","height":"15 mm","height_from":"inner",
            "position":"inside","bend_relief_shape":relief,"start_setback":setback,"end_setback":setback,"name":"End"
        }),
    );
    s
}

/// At a zero-width tear the end of the bend lies against the unbent strip.
/// The first three +X rays meet both, the last two only the bend end.
#[test]
fn classify_points_inside_setback_bend() {
    for (relief, setback) in [("tear", "1 mm"), ("tear", "0 mm"), ("rectangular", "1 mm")] {
        let mut s = setback_bend(relief, setback);
        let points: [[f64; 3]; 9] = [
            [20., 39.494, 1.869],
            [20., 39.299, 1.25],
            [20., 39.061, 0.9390000000000001],
            [20., 38.75, 0.7010000000000001],
            [20., 38.131, 0.506],
            // Along (4/5, -3/5), radii 0.75, 1, 2 and 2.25 mm.
            [20., 38.6, 1.55],
            [20., 38.8, 1.4],
            [20., 39.6, 0.8],
            [20., 39.8, 0.65],
        ];
        let params = json!({"body":"Body1","points":points});
        let classes = run(&mut s, "inspect.classify_points", params.clone());
        let distances = run(&mut s, "inspect.distance_to_body", params);
        let expected_classes = ["inside", "inside", "inside", "inside", "inside", "outside", "on", "on", "outside"];
        for (i, [_, y, z]) in points.into_iter().enumerate() {
            // Signed distance to the nearer of the two cylinders, radii 1 and 2 mm.
            let r = cad_geom::det::hypot(y - 38., z - 2.);
            let expected = -(r - 1.).min(2. - r);
            assert_eq!(classes["results"][i]["class"], expected_classes[i], "{relief} {setback} {i}");
            assert!((num(&distances["results"][i]["distance_mm"]) - expected).abs() < 1e-9, "{relief} {setback} {i}");
        }
    }
}

/// #42329: the end strip and the curved flange meet at a tear. A ray out of the
/// strip can meet both at once. The point test and the cut must agree on which
/// side holds the material, also after exporting and reopening the sheet.
#[test]
fn classify_points_in_a_ball_cut_beside_a_tear() {
    let cases = [
        // The reported rotation, the same cut before rotation and a mirrored strip.
        (false, false, [410.639499, 415.996199, 1.], 0.616),
        (true, false, [-415.996199, 410.639499, 1.], 0.616),
        (true, true, [17.003, 409.51, 1.], 0.34),
        // The ball ends 0.044 mm below the sheet.
        (true, false, [-415.996199, 410.639499, -0.66], 0.616),
    ];
    for (rotate, mirror, center @ [x, y, z], radius) in cases {
        let mut s = Session::default();
        run(
            &mut s,
            "sheet.manage_rules",
            json!({
                "name":"R", "thickness":2, "bend_radius":3, "k_factor":0.4, "relief_width":1,
                "relief_depth":0.5, "bend_relief_shape":"tear", "active":true
            }),
        );
        run(&mut s, "sketch.create", json!({"plane":"XY","name":"B"}));
        run(&mut s, "sketch.line", json!({"points":[[0,0],[413.4,0],[413.4,434],[0,434]],"closed":true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch":"B","name":"Base"}));
        run(
            &mut s,
            "sheet.flange",
            json!({
                "type":"edge", "edges":[[413.4,260.4,2]], "height":165, "angle":"90 deg", "position":"inside",
                "start_setback":34.7, "end_setback":34.7, "name":"F"
            }),
        );
        if rotate {
            run(&mut s, "solid.move", json!({"bodies":["Body1"],"axis":[0,0,1],"angle":90}));
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Body1.step");
        let mut export = json!({"path":path});
        if mirror {
            let copy = run(&mut s, "solid.mirror", json!({"bodies":["Body1"],"plane":"YZ"}));
            export["bodies"] = copy["created_bodies"].clone();
        }
        run(&mut s, "file.export_step", export);

        let mut part = Session::default();
        let opened = run(&mut part, "doc.open", json!({"path":path}));
        let body = &opened["bodies"][0];
        let probe = json!({"body":body,"points":[center,[x,y,1.8]]});
        let before = run(&mut part, "inspect.measure", json!({}));
        let initial = run(&mut part, "inspect.classify_points", probe.clone());
        // Both strips span z = 0 to 2. A ball centred at 1 is clear of all six sides.
        let enclosed = z == 1.;
        assert_eq!(initial["results"][0]["class"], if enclosed { "inside" } else { "outside" }, "{center:?}");
        run(&mut part, "solid.sphere", json!({"center":center,"radius":radius,"operation":"cut","targets":[body]}));
        let after = run(&mut part, "inspect.measure", json!({}));
        assert_eq!(after["bodies"].as_array().unwrap().len(), 1, "{center:?}");
        assert_eq!(after["bodies"][0]["kernel"]["shells"], if enclosed { 2 } else { 1 }, "{center:?}");
        let loss = num(&before["bodies"][0]["volume_mm3"]) - num(&after["bodies"][0]["volume_mm3"]);
        let expected = if enclosed { 4. * std::f64::consts::PI * radius * radius * radius / 3. } else { 0. };
        assert!((loss - expected).abs() < 1e-7, "{center:?}: {loss}");
        let cut = run(&mut part, "inspect.classify_points", probe);
        assert_eq!(cut["results"][0]["class"], "outside", "{center:?}");
        assert_eq!(cut["results"][1]["class"], "inside", "{center:?}");
    }
}

/// A 40 mm cube with a radius-3 through bore and a radius-4 boss: a hole is void,
/// its wall points toward its axis, and the boss wall points away from its axis.
#[test]
fn classify_points_reads_material_and_outward_normals_without_editing() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    run(&mut s, "solid.box", json!({"length":40, "width":40, "height":40, "body_name":"Block"}));
    run(&mut s, "solid.cylinder", json!({"radius":3, "height":40, "base":[10,20,0], "operation":"cut", "targets":["Block"]}));
    run(&mut s, "solid.cylinder", json!({"radius":4, "height":10, "base":[28,20,40], "operation":"join", "targets":["Block"]}));
    let before = s.doc.clone();
    let revision = s.design_token();
    let id = "inspect.classify_points";
    let r = run(&mut s, id, json!({"body":"Block", "points":[[5,5,5], [50,5,5], [10,20,20], [28,20,45], [10,23,20], [28,24,45]]}));
    matches::<ClassifyPointsResult>(id, &r, false);
    assert_eq!(r["body"], "Block");
    assert_eq!(r["results"].as_array().unwrap().len(), 6);
    for (i, class) in ["inside", "outside", "outside", "inside", "on", "on"].into_iter().enumerate() {
        assert_eq!(r["results"][i]["class"], class, "{r}");
    }
    let faces = run(&mut s, "model.faces", json!({"body":"Block"}));
    for (i, expected) in [(4, [0., -1., 0.]), (5, [0., 1., 0.])] {
        let row = &r["results"][i];
        let n = crate::params::vec3(&row["normal"]).unwrap();
        let want = cad_values::Vec3::from(expected);
        assert!((n - want).len() < 1e-9, "{row}");
        assert!((n.len() - 1.0).abs() < 1e-12, "{row}");
        assert!(faces["faces"].as_array().unwrap().iter().any(|f| f["name"] == row["face"]), "{row}");
    }
    for face in [r["results"][4]["face"].clone(), json!({"point":[10,23,25]})] {
        let selected = run(&mut s, id, json!({"body":"Block", "points":[[10,23,20]], "face":face}));
        matches::<ClassifyPointsResult>(id, &selected, false);
        assert_eq!(selected["results"][0], r["results"][4]);
    }
    let warned = run(&mut s, id, json!({"body":"Block", "points":[[5,5,5]], "poins":[]}));
    matches::<ClassifyPointsResult>(id, &warned, true);
    assert_eq!(s.doc, before);
    assert_eq!(s.design_token(), revision);
}

/// `model.faces` lists a flat face's normal with plain zeros in the axes it does not run along.
#[test]
fn model_faces_plane_normals_have_no_negative_zero() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10, "width":10, "height":10, "body_name":"Block"}));
    run(&mut s, "solid.cylinder", json!({"radius":2, "height":10, "base":[5,5,0], "operation":"cut", "targets":["Block"]}));
    let r = run(&mut s, "model.faces", json!({"body":"Block"}));
    let mut signed = Vec::new();
    for face in r["faces"].as_array().unwrap() {
        let Some(n) = face["plane_normal"].as_array() else { continue };
        if n.iter().any(|c| c.as_f64().is_some_and(|x| x == 0.0 && x.is_sign_negative())) {
            signed.push(format!("{}: {}", face["name"], face["plane_normal"]));
        }
    }
    assert!(signed.is_empty(), "negative zero in plane_normal: {signed:?}");
}

/// A flat face's outward normal has plain zeros in its other two slots: the reply never
/// reads `-0.0`, which prints as a signed zero a client has to special-case.
#[test]
fn classify_points_normals_of_flat_faces_have_no_negative_zero() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10, "width":10, "height":10, "body_name":"Block"}));
    let id = "inspect.classify_points";
    let points = [[0, 5, 5], [10, 5, 5], [5, 0, 5], [5, 10, 5], [5, 5, 0], [5, 5, 10]];
    let r = run(&mut s, id, json!({"body":"Block", "points":points}));
    let mut seen = 0;
    for (i, row) in r["results"].as_array().unwrap().iter().enumerate() {
        assert_eq!(row["class"], "on", "{r}");
        for c in row["normal"].as_array().unwrap() {
            let x = c.as_f64().unwrap();
            assert!(!(x == 0.0 && x.is_sign_negative()), "point {i} has a -0.0 in its normal: {row}");
            seen += 1;
        }
    }
    assert_eq!(seen, 18);
}

#[cfg(feature = "solidcore")]
/// The body's tolerance defines `on`; a face's trim excludes its hole, and an edge's
/// two normals can be requested by selecting either adjacent face.
#[test]
fn classify_points_honours_tolerance_trim_and_face_selection() {
    let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
    run(&mut s, "solid.box", json!({"length":10, "width":10, "height":10, "body_name":"Block"}));
    run(&mut s, "solid.hole", json!({"position":[5,5,10], "diameter":2}));
    let tolerance = s.model.state().body("Block").unwrap().body.record().tolerance;
    let id = "inspect.classify_points";
    let r = run(
        &mut s,
        id,
        json!({"body":"Block", "points":[[-tolerance*0.25,2,5], [tolerance*0.25,2,5], [-tolerance*1000.,2,5], [tolerance*1000.,2,5], [5,5,10]]}),
    );
    matches::<ClassifyPointsResult>(id, &r, false);
    for (i, class) in ["on", "on", "outside", "inside", "outside"].into_iter().enumerate() {
        assert_eq!(r["results"][i]["class"], class, "{r}");
    }
    for (face, expected) in [([0, 2, 5], [-1., 0., 0.]), ([2, 0, 5], [0., -1., 0.])] {
        let edge = run(&mut s, id, json!({"body":"Block", "points":[[0,0,5]], "face":face}));
        matches::<ClassifyPointsResult>(id, &edge, false);
        let normal = crate::params::vec3(&edge["results"][0]["normal"]).unwrap();
        assert!((normal - cad_values::Vec3::from(expected)).len() < 1e-12, "{edge}");
    }
    // The top plane extends over the hole; its trimmed face does not.
    assert!(s.execute(id, &json!({"body":"Block", "points":[[6,5,5]], "face":[2,2,10]})).is_err());
    assert!(s.execute(id, &json!({"body":"Block", "points":[[2,2,10]], "face":[5,5,10]})).is_err());
}

/// Both sides of the boundary use the sum of the point and face tolerances (#32803).
/// Here each is 1e-5 mm. Keep a little clear of the cutoff on curved faces where
/// adding a tiny displacement to a large radius can round either way.
#[cfg(feature = "solidcore")]
#[test]
fn classify_points_counts_both_tolerances_at_a_plane_bore_and_ball() {
    for scale in [1.0, 1000.0] {
        let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
        run(&mut s, "solid.box", json!({"length":60.*scale, "width":40.*scale, "height":25.*scale, "body_name":"Block"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius":8.*scale, "height":25.*scale, "base":[30.*scale,20.*scale,0], "operation":"cut", "targets":["Block"]}),
        );
        run(&mut s, "solid.sphere", json!({"radius":20.*scale, "center":[0,0,0], "operation":"new", "body_name":"Ball"}));

        // Positive distances point out of the material, towards the axis for the bore.
        let mut check = |body: &str, points: [[f64; 3]; 4]| {
            let r = run(&mut s, "inspect.classify_points", json!({"body":body, "points":points}));
            for (i, expected) in ["inside", "on", "on", "outside"].into_iter().enumerate() {
                assert_eq!(r["results"][i]["class"], expected, "{body} at {:?}: {r}", points[i]);
            }
        };
        check("Block", [-2.1e-5, -2e-5, 2e-5, 2.1e-5].map(|d| [-d, 20. * scale, 12.5 * scale]));
        let offsets = [-2.1e-5, -1.9e-5, 1.9e-5, 2.1e-5];
        check("Block", offsets.map(|d| [38. * scale - d, 20. * scale, 12.5 * scale]));
        check("Ball", offsets.map(|d| [12. * scale + 0.6 * d, 16. * scale + 0.8 * d, 0.]));
    }
}

#[cfg(feature = "solidcore")]
/// A hollow rectangular tube (60x25x238 mm, 2.5 mm walls) with a batch containing points
/// squarely on outer/inner planar faces, edges, vertices and within the `(tol, 2*tol)`
/// B-rep classification band must classify every point cleanly when `face` is omitted,
/// while still rejecting points off an explicitly selected face.
#[test]
fn classify_points_handles_hollow_tube_boundary_grid_and_tolerance_band() {
    let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
    run(&mut s, "solid.box", json!({"corner": [1000.0, 360.0, 0.0], "length": 60.0, "width": 25.0, "height": 238.0, "body_name": "Tube"}));
    run(
        &mut s,
        "solid.box",
        json!({
            "corner": [1002.5, 362.5, 0.0],
            "length": 55.0,
            "width": 20.0,
            "height": 238.0,
            "operation": "cut",
            "targets": ["Tube"],
        }),
    );
    let tol = s.model.state().body("Tube").unwrap().body.record().tolerance;
    let id = "inspect.classify_points";
    let points = vec![
        [1001.25, 372.5, 119.0],
        [1030.0, 372.5, 119.0],
        [990.0, 372.5, 119.0],
        [1000.0, 372.5, 119.0],
        [1060.0, 372.5, 119.0],
        [1002.5, 372.5, 119.0],
        [1057.5, 372.5, 119.0],
        [1030.0, 362.5, 119.0],
        [1030.0, 382.5, 119.0],
        [1001.25, 372.5, 0.0],
        [1002.5, 362.5, 119.0],
        [1000.0, 360.0, 119.0],
        [1002.5, 372.5, 0.0],
        [1002.5, 362.5, 0.0],
        [1000.0, 360.0, 238.0],
        [1002.5 + tol * 0.4, 372.5, 119.0],
        [1000.0 - tol * 0.7, 360.0 - tol * 0.7, -tol * 0.7],
        [1002.5 + tol * 0.7, 362.5 + tol * 0.7, -tol * 0.7],
    ];
    let expected_classes = ["inside", "outside", "outside", "on", "on", "on", "on", "on", "on", "on", "on", "on", "on", "on", "on", "on", "on", "on"];
    let r = run(&mut s, id, json!({"body": "Tube", "points": points}));
    matches::<ClassifyPointsResult>(id, &r, false);
    assert_eq!(r["results"].as_array().unwrap().len(), expected_classes.len());
    let faces = run(&mut s, "model.faces", json!({"body": "Tube"}));
    for (i, class) in expected_classes.into_iter().enumerate() {
        let row = &r["results"][i];
        assert_eq!(row["class"], class, "point {i}: {row}");
        if class == "on" {
            let n = crate::params::vec3(&row["normal"]).unwrap();
            assert!((n.len() - 1.0).abs() < 1e-12, "point {i}: {row}");
            assert!(faces["faces"].as_array().unwrap().iter().any(|f| f["name"] == row["face"]), "point {i}: {row}");
        }
    }
    for (i, expected) in [
        (3, [-1.0_f64, 0.0, 0.0]),
        (4, [1.0, 0.0, 0.0]),
        (5, [1.0, 0.0, 0.0]),
        (6, [-1.0, 0.0, 0.0]),
        (7, [0.0, 1.0, 0.0]),
        (8, [0.0, -1.0, 0.0]),
        (9, [0.0, 0.0, -1.0]),
        (15, [1.0, 0.0, 0.0]),
    ] {
        let row = &r["results"][i];
        let n = crate::params::vec3(&row["normal"]).unwrap();
        let want = cad_values::Vec3::from(expected);
        assert!((n - want).len() < 1e-12, "point {i}: {row}");
    }
    // Selecting the matching inner face works for a point on it, including a vertex hit within
    // the per-axis box band whose Euclidean distance exceeds `tol`.
    let inner_x_face = r["results"][5]["face"].clone();
    let on_inner = run(&mut s, id, json!({"body": "Tube", "points": [[1002.5 + tol * 0.4, 372.5, 119.0]], "face": inner_x_face}));
    matches::<ClassifyPointsResult>(id, &on_inner, false);
    assert_eq!(on_inner["results"][0], r["results"][5]);
    // Selecting an unrelated face still rejects a boundary point on a different face.
    assert!(s.execute(id, &json!({"body": "Tube", "points": [[1002.5, 372.5, 119.0]], "face": [1000.0, 372.5, 119.0]})).is_err());
}

/// Below a blind hole (#44841). Plate 40 x 40 x 20 with a pocket 20 x 20 x 4 from below; a drill of
/// 10 mm goes 12 mm deep from the top at the centre. Its cylinder ends at z = 20 - 12 = 8, and a
/// 118 degree point goes 5 / tan(59 degrees) further, to a tip with no single normal. The classes alone
/// name it as on the boundary, whatever is asked with it and in which order. A flat bottom has a
/// normal, straight up out of the material, and its full reply stays as it was.
#[cfg(feature = "solidcore")]
#[test]
fn classify_points_names_a_drill_tip_without_a_normal() {
    let id = "inspect.classify_points";
    let tip = 8.0 - 5.0 / 59f64.to_radians().det_tan();
    for (hole, z) in [(json!({"type":"drilled", "tip_angle":"118 deg"}), tip), (json!({}), 8.0)] {
        let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
        run(&mut s, "solid.box", json!({"length":40, "width":40, "height":20, "body_name":"Plate"}));
        run(&mut s, "solid.box", json!({"corner":[10,10,0], "length":20, "width":20, "height":4, "operation":"cut", "targets":["Plate"]}));
        let mut hole = hole;
        for (key, value) in [("position", json!([20, 20, 20])), ("diameter", json!(10)), ("depth", json!(12))] {
            hole[key] = value;
        }
        run(&mut s, "solid.hole", hole);
        let before = s.design_token();
        let mut classes = |points: &[f64]| {
            let points: Vec<_> = points.iter().map(|z| json!([20, 20, z])).collect();
            let r = run(&mut s, id, json!({"body":"Plate", "points":points, "classes_only":true}));
            matches::<ClassifyPointsReply>(id, &r, false);
            assert_eq!(r["classes_only"], true);
            r["results"].clone()
        };
        let (inside, on, outside) = (json!({"class":"inside"}), json!({"class":"on"}), json!({"class":"outside"}));
        assert_eq!(classes(&[z - 1e-3, z, z + 1e-3]), json!([inside, on, outside]));
        assert_eq!(classes(&[z + 1e-3, z, z - 1e-3]), json!([outside, on, inside]));
        for (z, class) in [(z - 1e-3, &inside), (z, &on), (z + 1e-3, &outside)] {
            assert_eq!(classes(&[z]), json!([class]));
        }
        let full = s.execute(id, &json!({"body":"Plate", "points":[[20, 20, z]]}));
        if z < 8.0 {
            let refused = full.unwrap_err().to_string();
            assert!(refused.contains("no single outward normal"), "{refused}");
        } else {
            let r = full.unwrap();
            matches::<ClassifyPointsReply>(id, &r, false);
            assert_eq!(r["results"][0]["class"], "on");
            assert!(r["results"][0]["face"].is_string() && r.get("classes_only").is_none(), "{r}");
            let normal = crate::params::vec3(&r["results"][0]["normal"]).unwrap();
            assert!((normal - cad_values::Vec3::Z).len() < 1e-12, "{r}");
        }
        assert_eq!(s.design_token(), before);
    }
}

/// A class that cannot be decided is a word of its own, never "outside".
#[test]
fn an_undecided_point_class_has_its_own_name() {
    use solidcraft_kernel::points::PointLocation;
    let name = |location| serde_json::to_value(super::PointClassName::from(location)).unwrap();
    let all = [PointLocation::Inside, PointLocation::Outside, PointLocation::On, PointLocation::Undecided];
    assert_eq!(all.map(name), ["inside", "outside", "on", "undecided"]);
}

#[test]
fn classify_points_refuses_hostile_inputs_in_every_check_mode() {
    let schema = input_schema_for::<ClassifyPointsParams>();
    assert_eq!(schema.as_value()["properties"]["points"]["maxItems"], 256);
    let bad = [
        json!({}),
        json!({"body":5, "points":[[0,0,0]]}),
        json!({"body":"Block", "points":null}),
        json!({"body":"Block", "points":[]}),
        json!({"body":"Block", "points":vec![[0,0,0]; 257]}),
        json!({"body":"Block", "points":[[0,0]]}),
        json!({"body":"Block", "points":[[0,"x",0]]}),
        json!({"body":"Block", "points":[[1e100,0,0]]}),
        json!({"body":"Block", "points":[[0,0,0]], "face":null}),
        json!({"body":"Block", "points":[[0,0,0]], "face":{}}),
        json!({"body":"Block", "points":[[0,0,0]], "face":"missing"}),
        json!({"body":"Block", "points":[[0,0,0]], "classes_only":"yes"}),
        json!({"body":"Block", "points":[[0,0,0]], "classes_only":null}),
        json!({"body":"Block", "points":[[0,2,5]], "classes_only":true, "face":[0,2,5]}),
    ];
    for mode in ParamCheck::ALL {
        let mut s = Session { param_check: mode, ..Session::default() };
        run(&mut s, "solid.box", json!({"length":10, "width":10, "height":10, "body_name":"Block"}));
        let before = s.doc.clone();
        for params in &bad {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.execute("inspect.classify_points", params)));
            assert!(result.is_ok_and(|r| matches!(r, Err(crate::EngineError::BadParams { .. }))), "{mode:?}: {params}");
        }
        assert_eq!(s.doc, before);
    }
}

/// A radius-4 through bore in a 20 mm cube. The point above the opening is 3 mm
/// radially and 4 mm vertically from the rim, so its closest distance is 5, not 4.
#[test]
fn distance_to_body_measures_material_void_and_trimmed_rims_in_order() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    run(&mut s, "solid.box", json!({"length":20, "width":20, "height":20, "body_name":"Block"}));
    run(&mut s, "solid.cylinder", json!({"radius":4, "height":20, "base":[10,10,0], "operation":"cut", "targets":["Block"]}));
    let before = s.doc.clone();
    let revision = s.design_token();
    let id = "inspect.distance_to_body";
    let r = run(&mut s, id, json!({"body":"Block", "points":[[10,15,10], [10,13,10], [10,14,10], [10,11,24], [23,24,10]]}));
    matches::<DistanceToBodyResult>(id, &r, false);
    assert_eq!(r["body"], "Block");
    let faces = listed_faces(&mut s, "Block");
    let expected = [(-1., [10., 14., 10.]), (1., [10., 14., 10.]), (0., [10., 14., 10.]), (5., [10., 14., 20.]), (5., [20., 20., 10.])];
    assert_eq!(r["results"].as_array().unwrap().len(), expected.len());
    for (i, (distance, closest)) in expected.into_iter().enumerate() {
        let row = &r["results"][i];
        assert!((num(&row["distance_mm"]) - distance).abs() < 1e-8, "{row}");
        let got = crate::params::vec3(&row["closest"]).unwrap();
        assert!((got - cad_values::Vec3::from(closest)).len() < 1e-8, "{row}");
        let face = faces.iter().find(|f| f["name"] == row["face"]).unwrap();
        if i < 3 {
            assert!((num(&face["cylinder"]["radius"]) - 4.0).abs() < 1e-9, "{row}");
        }
    }
    let warned = run(&mut s, id, json!({"body":"Block", "points":[[1,2,3]], "poins":[]}));
    matches::<DistanceToBodyResult>(id, &warned, true);
    assert_eq!(s.doc, before);
    assert_eq!(s.design_token(), revision);
}

#[test]
fn distance_to_body_uses_the_occurrence_in_world_space() {
    let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
    let part = run(&mut s, "component.create", json!({"name":"Part", "grounded":false}));
    run(&mut s, "solid.box", json!({"length":10, "width":20, "height":30, "body_name":"Box"}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "occurrence.copy", json!({"component":part["component"], "translate":[40,0,0]}));
    let body = "Box (Part:2)";
    let id = "inspect.distance_to_body";
    let r = run(&mut s, id, json!({"body":body, "points":[[37,6,6], [44,6,6]]}));
    matches::<DistanceToBodyResult>(id, &r, false);
    assert_eq!(r["body"], body);
    for (i, distance) in [3., -4.].into_iter().enumerate() {
        let row = &r["results"][i];
        assert!((num(&row["distance_mm"]) - distance).abs() < 1e-9, "{row}");
        let got = crate::params::vec3(&row["closest"]).unwrap();
        assert!((got - cad_values::Vec3::from([40., 6., 6.])).len() < 1e-9, "{row}");
    }
    let on = run(&mut s, "inspect.classify_points", json!({"body":body, "points":[[40,6,6]]}));
    for i in 0..2 {
        assert_eq!(r["results"][i]["face"], on["results"][0]["face"]);
    }
}

#[test]
fn distance_to_body_bounds_batches_and_refuses_invalid_points_in_every_mode() {
    let schema = input_schema_for::<DistanceToBodyParams>();
    assert_eq!(schema.as_value()["properties"]["points"]["maxItems"], 256);
    let id = "inspect.distance_to_body";
    let bad = [
        json!({}),
        json!({"body":"missing", "points":[[0,0,0]]}),
        json!({"body":"Block", "points":[]}),
        json!({"body":"Block", "points":vec![[0,0,0]; 257]}),
        json!({"body":"Block", "points":[[1,2,3], [0,0]]}),
        json!({"body":"Block", "points":[[0,"x",0]]}),
        json!({"body":"Block", "points":[[1e100,0,0]]}),
    ];
    for mode in ParamCheck::ALL {
        let mut s = Session { param_check: mode, ..Session::default() };
        run(&mut s, "solid.box", json!({"length":10, "width":10, "height":10, "body_name":"Block"}));
        for params in &bad {
            assert!(matches!(s.execute(id, params), Err(crate::EngineError::BadParams { .. })), "{mode:?}: {params}");
        }
    }
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10, "width":10, "height":10, "body_name":"Block"}));
    let tol = s.model.state().body("Block").unwrap().body.tolerance();
    let r = run(&mut s, id, json!({"body":"Block", "points":vec![[tol*0.25,2.,5.]; 256]}));
    let rows = r["results"].as_array().unwrap();
    assert_eq!(rows.len(), 256);
    assert!(rows.iter().all(|row| num(&row["distance_mm"]) == 0.0), "{}", rows[0]);
}

#[test]
fn distance_to_body_refuses_mesh_and_open_surface_bodies() {
    let id = "inspect.distance_to_body";
    let mut s = mesh_box_session();
    assert!(matches!(s.execute(id, &json!({"body":"Mesh", "points":[[0,0,0]]})), Err(crate::EngineError::BadParams { .. })));
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY", "name":"S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0], "p1":[10,10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch":"S", "body_name":"Sheet"}));
    assert!(matches!(s.execute(id, &json!({"body":"Sheet", "points":[[1,1,1]]})), Err(crate::EngineError::BadParams { .. })));
}

/// Read draft and curvature together and check the output schema.
fn value_at(s: &mut Session, body: &str, at: impl Into<[f64; 3]>, pull: Value) -> Value {
    let id = "inspect.value_at";
    let r = run(s, id, json!({"body": body, "at": at.into(), "values": ["draft", "curvature"], "pull": pull}));
    matches::<ValueAtResult>(id, &r, false);
    assert_eq!((r["body"].as_str(), r["exact"].as_bool()), (Some(body), Some(true)));
    r
}

/// The larger and the smaller principal curvature of a reply, and its smallest radius.
fn curvature(r: &Value) -> [f64; 3] {
    let c = &r["curvature"];
    [num(&c["max_per_mm"]), num(&c["min_per_mm"]), num(&c["min_radius_mm"])]
}

#[test]
fn value_at_measures_a_wall_and_uses_the_visible_build_plate() {
    let mut s = Session::default();
    let id = "inspect.value_at";
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":2,"body_name":"Plate"}));
    let params = json!({"body":"Plate","at":[5,5,-0.1],"values":["draft","curvature","thickness","overhang"]});
    let schema = input_schema_for::<ValueAtParams>();
    assert!(conforms(schema.as_value(), schema.as_value(), &params));
    let before = s.design_token();
    let r = run(&mut s, id, params.clone());
    matches::<ValueAtResult>(id, &r, false);
    assert!((num(&r["thickness_mm"]) - 2.0).abs() < 1e-6);
    assert_eq!(r["overhang_deg"], 90.0);
    assert_eq!(r["on_build_plate"], true);
    assert_eq!(r["overhang"], false);
    assert_eq!(r["draft_deg"], -90.0);
    assert_eq!(r["curvature"]["max_per_mm"], 0.0);
    assert!(r.get("note").is_none());
    let old = value_at(&mut s, "Plate", [5.0, 5.0, -0.1], json!("Z"));
    let mut original = r;
    for key in ["thickness_mm", "overhang_deg", "overhang", "on_build_plate"] {
        original.as_object_mut().unwrap().remove(key);
    }
    assert_eq!(old, original);
    assert_eq!(s.design_token(), before);

    // A lower, separate part moves the plate. The same underside now counts as overhanging.
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":1,"corner":[20,0,-5],"operation":"new","body_name":"Foot"}));
    let r = run(&mut s, id, params.clone());
    assert_eq!(r["on_build_plate"], false);
    assert_eq!(r["overhang"], true);
    run(&mut s, "inspect.overhang", json!({"direction":[0,0,-1],"angle":89,"angle_tolerance_deg":1}));
    let active = s.analysis;
    let r = run(&mut s, id, params.clone());
    assert_eq!(r["overhang_deg"], -90.0);
    assert_eq!(r["draft_deg"], -90.0);
    let mut query = params;
    query["direction"] = json!("Z");
    assert_eq!(run(&mut s, id, query.clone())["overhang"], false);
    query["angle_tolerance_deg"] = json!(0);
    assert_eq!(run(&mut s, id, query)["overhang"], true);
    assert_eq!(s.analysis, active);
}

#[test]
fn value_at_distinguishes_a_zero_from_an_excluded_or_open_wall() {
    let mut s = Session::default();
    let id = "inspect.value_at";
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":2,"body_name":"Plate"}));
    let side = run(&mut s, id, json!({"body":"Plate","at":[0,5,1],"values":["overhang"]}));
    assert_eq!(side["overhang_deg"], 0.0);
    assert!(side.get("thickness_mm").is_none());

    run(&mut s, "inspect.thickness", json!({"method":"ball","edge_margin":"0.2 mm"}));
    let active = s.analysis;
    let mut p = json!({"body":"Plate","at":[0,5,2],"values":["thickness"]});
    let r = run(&mut s, id, p.clone());
    matches::<ValueAtResult>(id, &r, false);
    assert!(r.get("thickness_mm").is_none());
    assert!(r["note"].as_str().unwrap().contains("edge_margin"));
    p["edge_margin"] = json!(0);
    let r = run(&mut s, id, p.clone());
    assert_eq!(r["thickness_mm"], 0.0);
    assert!(r.get("note").is_none());
    p["at"] = json!([5, 5, 2]);
    assert!((num(&run(&mut s, id, p.clone())["thickness_mm"]) - 2.0).abs() < 1e-6);
    p["method"] = json!("ray");
    p["edge_margin"] = json!("0.1 mm");
    assert!((num(&run(&mut s, id, p)["thickness_mm"]) - 2.0).abs() < 1e-6);
    assert_eq!(s.analysis, active);

    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch":"S","body_name":"Sheet"}));
    let r = run(&mut s, id, json!({"body":"Sheet","at":[5,5,0],"values":["thickness","overhang"]}));
    assert!(r.get("thickness_mm").is_none());
    assert!(r["note"].as_str().unwrap().contains("not closed"));
    assert!(r["overhang_deg"].is_number());
}

/// A cylinder of diameter 20 is bent by 1/10 round its axis and by 0 along it: R 10 at every
/// point. The middles of the display mesh's triangles lie up to a chord inside it, at each display
/// quality another one; every one is read on the exact face, with the same values. One fixed point
/// gives the same reply, to the last digit, whichever quality is set.
#[test]
fn value_at_reads_a_cylinder_between_mesh_corners_at_every_display_quality() {
    use solidcraft_doc::display_quality::{DisplayQuality, set_current};
    let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
    run(&mut s, "solid.cylinder", json!({"radius":10, "height":40, "body_name":"Shaft"}));
    let before = s.design_token();
    let mut deepest = 0.0_f64;
    let mut fixed = Vec::new();
    for quality in DisplayQuality::ALL {
        set_current(quality);
        fixed.push(value_at(&mut s, "Shaft", [7.0, 7.0, 13.0], json!([0, 0, 1])));
        let mesh = s.model.state().body("Shaft").unwrap().plan_mesh_at(quality).unwrap();
        let radius = |p: cad_values::Vec3| p.x.det_hypot(p.y);
        let middles = mesh.triangles.iter().map(|t| t.map(|i| mesh.positions[i as usize])).filter(|t| t[0].z != t[1].z || t[1].z != t[2].z);
        let middles: Vec<_> = middles.map(|[a, b, c]| (a + b + c) * (1.0 / 3.0)).collect();
        assert!(middles.len() >= 24, "{quality:?}: {} triangles on the side", middles.len());
        for p in middles.iter().step_by(middles.len().div_ceil(12)) {
            deepest = deepest.max(10.0 - radius(*p));
            let r = value_at(&mut s, "Shaft", *p, json!([0, 0, 1]));
            let [max, min, tightest] = curvature(&r);
            assert!((max - 0.1).abs() < 1e-9 && min.abs() < 1e-9 && (tightest - 10.0).abs() < 1e-7, "{quality:?}: {r}");
            let on = crate::params::vec3(&r["at"]).unwrap();
            // The nearest point of the cylinder is the one straight out from the axis.
            let out = 10.0 / radius(*p);
            assert!((on - cad_values::Vec3::new(p.x * out, p.y * out, p.z)).len() < 1e-7, "{r} from {p:?}");
            let normal = crate::params::vec3(&r["normal"]).unwrap();
            assert!((normal - cad_values::Vec3::new(on.x, on.y, 0.0) * 0.1).len() < 1e-7 && num(&r["draft_deg"]).abs() < 1e-7, "{r}");
        }
    }
    set_current(DisplayQuality::Normal);
    assert!(fixed.windows(2).all(|pair| pair[0] == pair[1]), "{fixed:?}");
    assert!(deepest > 0.01, "points off the face were read: {deepest}");
    assert_eq!(s.design_token(), before);
}

/// A ball of radius 10 is bent by 1/10 every way; a flat face is not bent and has no radius; the
/// wall of a bore of radius 4 is bent round the hole, away from the material, by -1/4.
#[test]
fn value_at_reads_a_ball_a_flat_face_and_a_bore() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    run(&mut s, "solid.sphere", json!({"radius":10, "center":[100,0,0], "body_name":"Ball"}));
    run(&mut s, "solid.box", json!({"length":20, "width":20, "height":20, "body_name":"Block"}));
    run(&mut s, "solid.cylinder", json!({"radius":4, "height":20, "base":[10,10,0], "operation":"cut", "targets":["Block"]}));
    for [x, y, z] in [[0.6, 0.0, 0.8], [-0.48, 0.64, 0.6], [0.0, -0.8, -0.6], [1.0, 0.0, 0.0]] {
        // Half a millimetre inside the ball.
        let r = value_at(&mut s, "Ball", [100.0 + 9.5 * x, 9.5 * y, 9.5 * z], json!("Z"));
        let [max, min, tightest] = curvature(&r);
        assert!((max - 0.1).abs() < 1e-9 && (min - 0.1).abs() < 1e-9 && (tightest - 10.0).abs() < 1e-7, "{r}");
        // The normal is the radius' direction, so its rise is the sine of the draft.
        assert!((num(&r["draft_deg"]) - z.det_asin().to_degrees()).abs() < 1e-7, "{r}");
    }
    let r = value_at(&mut s, "Block", [3, 4, 20].map(f64::from), json!([0, 0, 5]));
    assert_eq!(r["curvature"], json!({"max_per_mm": 0.0, "min_per_mm": 0.0, "min_radius_mm": null}));
    assert_eq!((&r["normal"], &r["at"]), (&json!([0.0, 0.0, 1.0]), &json!([3.0, 4.0, 20.0])), "{r}");
    assert!((num(&r["draft_deg"]) - 90.0).abs() < 1e-9, "{r}");
    let r = value_at(&mut s, "Block", [14, 10, 7].map(f64::from), json!("Z"));
    let [max, min, tightest] = curvature(&r);
    assert!(max.abs() < 1e-9 && (min + 0.25).abs() < 1e-9 && (tightest - 4.0).abs() < 1e-7, "{r}");
    let face = &listed_faces(&mut s, "Block")[r["face"].as_u64().unwrap() as usize];
    assert!((num(&face["cylinder"]["radius"]) - 4.0).abs() < 1e-9, "{face}");
    // Only what is asked for is read, and the pull is +Z when none is given.
    let id = "inspect.value_at";
    let r = run(&mut s, id, json!({"body":"Block", "at":[3,4,20], "values":["draft"], "pul":[1,0,0]}));
    matches::<ValueAtResult>(id, &r, true);
    assert!(r.get("curvature").is_none() && (num(&r["draft_deg"]) - 90.0).abs() < 1e-9, "{r}");
    let r = run(&mut s, id, json!({"body":"Block", "at":[3,4,20], "values":["curvature"]}));
    assert!(r.get("draft_deg").is_none() && r.get("note").is_none() && r["curvature"].is_object(), "{r}");
}

/// The walls of a 40 by 30 block drawn in by 3° as it rises have 3° of draft to +Z everywhere,
/// and -3° with the pull turned round; so has the placed copy, read where it is.
#[test]
fn value_at_reads_the_draft_of_a_tapered_wall_for_both_pulls() {
    let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
    let part = run(&mut s, "component.create", json!({"name":"Part", "grounded":false}));
    run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0], "p1":[40,30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Base", "distance":20, "taper":-3, "body_name":"Housing"}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "occurrence.copy", json!({"component":part["component"], "translate":[100,0,0]}));
    let slope = 3.0_f64.to_radians().det_tan();
    for (body, shift) in [("Housing", 0.0), ("Housing (Part:2)", 100.0)] {
        for z in [1.0, 10.0, 19.0] {
            let inset = z * slope;
            for at in [[shift + inset, 12.0, z], [shift + 40.0 - inset, 20.0, z], [shift + 7.0, inset, z], [shift + 33.0, 30.0 - inset, z]] {
                for (pull, draft) in [([0, 0, 1], 3.0), ([0, 0, -1], -3.0)] {
                    let r = value_at(&mut s, body, at, json!(pull));
                    assert!((num(&r["draft_deg"]) - draft).abs() < 1e-6, "{pull:?}: {r}");
                    assert_eq!(r["curvature"]["min_radius_mm"], Value::Null, "{r}");
                }
            }
        }
    }
}

/// The tip of a cone looks no way: no normal, no draft and no curvature there, and a note.
#[test]
fn value_at_says_where_a_face_has_no_direction() {
    let mut s = Session::default();
    run(&mut s, "solid.cone", json!({"radius":10, "height":15, "body_name":"Cone"}));
    let r = value_at(&mut s, "Cone", [0, 0, 15].map(f64::from), json!("Z"));
    assert!(r["normal"].is_null() && r.get("draft_deg").is_none() && r.get("curvature").is_none(), "{r}");
    assert!(r["note"].as_str().is_some_and(|why| why.contains("no normal")), "{r}");
    // Half way up, at radius 5: the wall leans in by the angle whose tangent is 10/15.
    let r = value_at(&mut s, "Cone", [5.0, 0.0, 7.5], json!("Z"));
    let half = (10.0_f64 / 15.0).det_atan();
    assert!((num(&r["draft_deg"]) - half.to_degrees()).abs() < 1e-7, "{r}");
    // Round the axis the radius along the normal is 5 / cos(half angle).
    assert!((curvature(&r)[2] - 5.0 / half.det_cos()).abs() < 1e-7, "{r}");
}

#[test]
fn value_at_refuses_what_it_cannot_read_with_a_reason_in_every_mode() {
    let id = "inspect.value_at";
    let refused = |s: &mut Session, params: &Value| match s.execute(id, params) {
        Err(crate::EngineError::BadParams { msg, .. }) => msg,
        other => panic!("{params}: {other:?}"),
    };
    let both = json!(["draft", "curvature"]);
    let bad = [
        (json!({"body":"Block", "at":[5,5,15], "values":both}), "5.000 mm"),
        (json!({"body":"Block", "at":[5,5,5], "values":both}), "5.000 mm"),
        (json!({"body":"Block", "at":[5,5,110], "values":both}), "100.000 mm"),
        (json!({"body":"Block", "at":[5,5,2010], "values":both}), "at least 2000 mm"),
        (json!({"body":"Block", "at":[0,0,-9e8], "values":both}), "at least 900000000 mm"),
        (json!({"body":"missing", "at":[5,5,10], "values":both}), "no body `missing`"),
        (json!({"body":"", "at":[5,5,10], "values":both}), "`body`"),
        (json!({"body":"Block", "at":[5,5,10], "values":["thicknes"]}), "thicknes"),
        (json!({"body":"Block", "at":[5,5,10], "values":["thickness"], "edge_margin":-1}), "edge_margin"),
        (json!({"body":"Block", "at":[5,5,10], "values":["overhang"], "angle":91}), "angle"),
        (json!({"body":"Block", "at":[5,5,10], "values":["overhang"], "angle_tolerance_deg":-1}), "angle_tolerance_deg"),
        (json!({"body":"Block", "at":[5,5,10], "values":[]}), "`values`"),
        (json!({"body":"Block", "at":[5,5,10]}), "`values`"),
        (json!({"body":"Block", "at":[5,5,10], "values":both, "pull":[0,0,0]}), "`pull` must be"),
        (json!({"body":"Block", "at":[5,5,10], "values":both, "pull":[1e300,0,0]}), "`pull` must be"),
        (json!({"body":"Block", "at":[5,5,10], "values":both, "pull":[f64::NAN,0,1]}), "`pull` must be"),
        (json!({"body":"Block", "at":[5,f64::NAN,10], "values":both}), "`at` must be a point"),
        (json!({"body":"Block", "at":[5,1e300,10], "values":both}), "`at` must be a point"),
        (json!({"body":"Block", "at":[5,5], "values":both}), "`at` must be a point"),
    ];
    for mode in ParamCheck::ALL {
        let mut s = Session { param_check: mode, ..Session::default() };
        run(&mut s, "solid.box", json!({"length":10, "width":10, "height":10, "body_name":"Block"}));
        let before = s.design_token();
        for (params, reason) in &bad {
            let message = refused(&mut s, params);
            assert!(message.contains(reason), "{mode:?}: {params}: {message}");
        }
        assert_eq!(s.design_token(), before);
    }
    let message = refused(&mut mesh_box_session(), &json!({"body":"Mesh", "at":[5,5,30], "values":both}));
    assert!(message.contains("mesh body"), "{message}");
}

/// An assembly inventory lists placements, not just definitions (#21797). The three boxes'
/// names, bounds and 6000 mm3 volumes follow from their authored sizes and transforms.
#[test]
fn document_inspection_lists_every_body_placement_without_changing_the_design() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let part = run(&mut s, "component.create", json!({"name":"Part", "grounded":false}));
    run(&mut s, "solid.box", json!({"corner":[0,0,0], "length":10, "width":20, "height":30, "body_name":"Box", "name":"MadeBox"}));
    run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Datum"}));
    run(&mut s, "sketch.circle.center", json!({"center":[1,2], "radius":1}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component":0}));
    let second = run(&mut s, "occurrence.copy", json!({"component":part["component"], "translate":[40,0,0]}))["occurrence"].clone();
    let third = run(&mut s, "occurrence.copy", json!({"component":part["component"], "translate":[0,50,0]}))["occurrence"].clone();
    run(&mut s, "component.activate", json!({"component":part["component"], "occurrence":part["occurrence"], "path":[part["occurrence"]]}));
    run(&mut s, "select.set", json!({"items":[{"type":"body", "name":"Box"}]}));
    let names = json!(["Box", "Box (Part:2)", "Box (Part:3)"]);
    let check_boxes = |rows: &Value, expected: &[(&str, [f64; 3], [f64; 3])]| {
        let rows = rows.as_array().unwrap();
        assert_eq!(rows.len(), 3, "{rows:?}");
        for (name, min, max) in expected {
            let row = rows.iter().find(|b| b["name"] == *name).unwrap();
            assert_eq!(row["closed"], true, "{row}");
            assert!((row["volume_mm3"].as_f64().unwrap() - 6000.0).abs() < 1e-6, "{row}");
            for k in 0..3 {
                assert!((row["bbox"]["min"][k].as_f64().unwrap() - min[k]).abs() < 1e-6, "{row}");
                assert!((row["bbox"]["max"][k].as_f64().unwrap() - max[k]).abs() < 1e-6, "{row}");
            }
        }
        assert!((rows.iter().map(|b| b["volume_mm3"].as_f64().unwrap()).sum::<f64>() - 18000.0).abs() < 1e-6);
    };
    let state = |s: &Session| {
        json!({"revision":s.revision, "undo":s.undo.len(), "redo":s.redo.len(), "dirty":s.is_dirty(),
        "marker":s.doc.marker, "selection":&s.selection, "active_component":s.active_component,
        "active_sketch":s.active_sketch, "active_path":&s.active_occurrence_path, "pending_moves":&s.pending_moves})
    };
    *s.world_cache.lock().unwrap() = None;
    for measure in [false, true] {
        let omitted = run(&mut s, "document.inspect", json!({"bodies":false, "measure":measure}));
        assert!(omitted.get("bodies").is_none());
        assert!(s.world_cache.lock().unwrap().is_none(), "omitting bodies must leave placements cold");
    }
    let before = state(&s);
    let doc = s.doc.clone();
    let model = s.model.state();
    let full = run(&mut s, "document.inspect", json!({"measure":true}));
    matches::<DocumentInspectResult>("document.inspect", &full, false);
    check_boxes(
        &full["bodies"],
        &[
            ("Box", [0.0, 0.0, 0.0], [10.0, 20.0, 30.0]),
            ("Box (Part:2)", [40.0, 0.0, 0.0], [50.0, 20.0, 30.0]),
            ("Box (Part:3)", [0.0, 50.0, 0.0], [10.0, 70.0, 30.0]),
        ],
    );
    assert_eq!(full["sketches"].as_array().unwrap().len(), 1, "the sketch definition is not repeated");
    assert_eq!(full["sketches"][0]["name"], "Datum");
    assert_eq!(full["timeline"].as_array().unwrap().len(), 2, "the two authored features are not repeated");
    for measure in [false, true] {
        let named = run(&mut s, "document.inspect", json!({"bodies":"names", "measure":measure}));
        matches::<DocumentInspectResult>("document.inspect", &named, false);
        assert_eq!(named["bodies"], names);
        let absent = run(&mut s, "document.inspect", json!({"bodies":false, "measure":measure}));
        assert!(absent.get("bodies").is_none());
        for reply in [&named, &absent] {
            for key in ["params", "sketches", "timeline", "marker", "selection", "undo", "redo", "revision", "dirty"] {
                assert_eq!(reply[key], full[key], "{key}: {reply}");
            }
        }
    }
    let listed = run(&mut s, "document.inspect", json!({"measure":false}));
    assert_eq!(listed["bodies"].as_array().unwrap().iter().map(|b| b["name"].clone()).collect::<Vec<_>>(), names.as_array().unwrap().clone());
    assert!(listed["bodies"].as_array().unwrap().iter().all(|b| b.get("volume_mm3").is_none()));
    assert_eq!(state(&s), before);
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc) && std::sync::Arc::ptr_eq(&model, &s.model.state()));

    // Visibility and an uncaptured quarter-turn/translation belong to a placement, not its definition.
    run(&mut s, "browser.visibility", json!({"paths":[[second]], "visible":false}));
    run(&mut s, "occurrence.move", json!({"occurrence":third, "to_matrix":[[0,-1,0,0],[1,0,0,50],[0,0,1,7]], "capture":false}));
    let before = state(&s);
    let doc = s.doc.clone();
    let moved = run(&mut s, "document.inspect", json!({"measure":true}));
    check_boxes(
        &moved["bodies"],
        &[
            ("Box", [0.0, 0.0, 0.0], [10.0, 20.0, 30.0]),
            ("Box (Part:2)", [40.0, 0.0, 0.0], [50.0, 20.0, 30.0]),
            ("Box (Part:3)", [-20.0, 50.0, 7.0], [0.0, 60.0, 37.0]),
        ],
    );
    for b in moved["bodies"].as_array().unwrap() {
        assert_eq!(b["visible"], b["name"] != "Box (Part:2)", "{b}");
    }
    assert_eq!(moved["sketches"], full["sketches"]);
    assert_eq!(moved["timeline"], full["timeline"]);
    assert_eq!(state(&s), before);
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc));
}

/// A measure reply with a body that could not be measured names it (`unmeasured_bodies`) and
/// warns, and matches the schema; a reply of bodies that all measured has neither key.
#[test]
fn measure_reply_names_an_unmeasured_body_and_is_unchanged_otherwise() {
    use super::{BodyFailure, BodyMeasurement, BodyOutcome, MeasureTotal, Measured, MeasuredBodies, MeasuredBody, UnmeasuredBody};
    let total = || MeasureTotal { open_bodies_skipped: 0, volume_mm3: 0.0, area_mm2: 0.0, mass_g: 0.0, faces: 0, edges: 0, vertices: 0, bbox: None };
    let body = MeasuredBody {
        measurement: BodyMeasurement {
            name: "Housing".into(),
            outcome: BodyOutcome::Failed(BodyFailure { error: "boom".into(), faces: None, edges: None, vertices: None }),
        },
        material: "Steel".into(),
        density_g_cm3: None,
        mass_g: None,
        sheet_metal: None,
    };
    let reported = MeasuredBodies {
        body_count: 1,
        bodies: vec![body],
        offset: None,
        truncated: None,
        total: total(),
        unmeasured_bodies: vec![UnmeasuredBody { body: "Housing".into(), reason: "boom".into() }],
        warnings: vec!["1 of 1 bodies could not be measured".into()],
    };
    let reply = serde_json::to_value(MeasureResult { measured: Measured::Bodies(reported), param_warnings: Vec::new() }).unwrap_or_default();
    assert_eq!(reply["unmeasured_bodies"], json!([{"body": "Housing", "reason": "boom"}]), "{reply}");
    assert_eq!(reply["total"]["open_bodies_skipped"], 0, "{reply}");
    assert!(reply.get("offset").is_none() && reply.get("truncated").is_none(), "{reply}");
    let schema = output_schema_for::<MeasureResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");

    let plain = MeasuredBodies {
        body_count: 0,
        bodies: Vec::new(),
        offset: None,
        truncated: None,
        total: total(),
        unmeasured_bodies: Vec::new(),
        warnings: Vec::new(),
    };
    let reply = serde_json::to_value(MeasureResult { measured: Measured::Bodies(plain), param_warnings: Vec::new() }).unwrap_or_default();
    assert!(reply.get("unmeasured_bodies").is_none() && reply.get("warnings").is_none(), "{reply}");
    assert!(reply.get("offset").is_none() && reply.get("truncated").is_none(), "{reply}");
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
}

/// #31762: `inspect.measure` counts (`count_only`) and pages (`limit`/`offset`) bodies, and
/// `document.inspect` pages bodies and timeline; without them the replies are as before.
#[test]
fn measure_and_document_inspect_count_and_page() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    for i in 0..12 {
        let corner = json!([(i % 4) * 10, (i / 4) * 10, 0]);
        run(
            &mut s,
            "solid.box",
            json!({"length": 4, "width": 4, "height": 4, "corner": corner, "operation": "new", "body_name": format!("Part{i}")}),
        );
    }
    let plain = run(&mut s, "inspect.measure", json!({}));
    assert!(plain["body_count"] == 12 && plain.get("offset").is_none() && plain.get("truncated").is_none(), "{plain}");
    assert_eq!(run(&mut s, "inspect.measure", json!({"count_only": true})), json!({"body_count": 12}));
    let within = json!({"count_only": true, "within": {"min": [0, 0, 0], "max": [24, 14, 5]}});
    assert_eq!(run(&mut s, "inspect.measure", within), json!({"body_count": 6}));

    for names_only in [false, true] {
        let m = run(&mut s, "inspect.measure", json!({"names_only": names_only, "limit": 5, "offset": 10}));
        matches::<MeasureResult>("inspect.measure", &m, false);
        let names: Vec<_> = m["bodies"].as_array().into_iter().flatten().map(|b| b["name"].clone()).collect();
        assert_eq!(names, [json!("Part10"), json!("Part11")], "{m}");
        assert!(m["body_count"] == 12 && m["offset"] == 10 && m["truncated"] == false, "{m}");
    }

    // A page of the timeline keeps each feature's rolled-back mark.
    run(&mut s, "timeline.rollback", json!({"position": 8}));
    let page = run(&mut s, "document.inspect", json!({"timeline": "summary", "bodies": "names", "limit": 3, "offset": 6}));
    matches::<DocumentInspectResult>("document.inspect", &page, false);
    assert_eq!(page["bodies"], json!(["Part6", "Part7"]), "{page}");
    let rolled: Vec<_> = page["timeline"].as_array().into_iter().flatten().map(|f| f.get("rolled_back").is_some()).collect();
    assert_eq!(rolled, [false, false, true], "{page}");
    for (key, want) in [("bodies_total", json!(8)), ("bodies_truncated", json!(false)), ("timeline_total", json!(12))] {
        assert_eq!(page[key], want, "{key}: {page}");
    }
    assert!(page["timeline_truncated"] == true && page["truncated"] == true && page["offset"] == 6, "{page}");
    let plain = run(&mut s, "document.inspect", json!({"measure": false}));
    for key in ["bodies_total", "bodies_truncated", "timeline_total", "timeline_truncated", "offset", "truncated"] {
        assert!(plain.get(key).is_none(), "{key}: {plain}");
    }

    let item = json!([{"type": "face", "body": "Part0", "index": 0}]);
    assert_strict_keeps_todays_errors(&[
        ("inspect.measure", json!({"limit": 0})),
        ("inspect.measure", json!({"offset": -1})),
        ("inspect.measure", json!({"items": item, "count_only": true})),
        ("document.inspect", json!({"limit": 0})),
        ("document.inspect", json!({"offset": 1.5})),
    ]);
}

/// A reader asks `document.inspect` which bodies are hidden, instead of working it out from the
/// hidden lists or by casting rays: `visible` takes in the body's own eye, the placements above it,
/// its Browser folder and an Isolate, for each placed copy, and reading changes nothing.
#[test]
fn document_inspect_says_which_bodies_are_hidden_whatever_hides_them() {
    let mut s = Session::default();
    let id = |r: &Value, key: &str| r[key].as_u64().unwrap();
    let assembly = run(&mut s, "component.create", json!({"name": "Asm"}));
    let part = run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 8, "width": 8, "height": 4, "body_name": "Box"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [50, 0, 0], "body_name": "Root", "operation": "new"}));
    let (asm, first) = (id(&assembly, "occurrence"), id(&part, "occurrence"));
    let copy = run(&mut s, "occurrence.copy", json!({"component": part["component"], "translate": [20, 0, 0], "parent": assembly["component"]}));
    let second = id(&copy, "occurrence");
    run(&mut s, "occurrence.copy", json!({"component": assembly["component"], "translate": [0, 30, 0]}));

    // The hidden bodies' names, sorted; what is read, twice, is the same design with the same history.
    let hidden = |s: &mut Session| -> Vec<String> {
        let r = run(s, "document.inspect", json!({"timeline": false}));
        matches::<DocumentInspectResult>("document.inspect", &r, false);
        assert_eq!(run(s, "document.inspect", json!({"timeline": false})), r, "a read changes nothing");
        let bodies = r["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 5, "{r}");
        let mut names: Vec<String> = bodies.iter().filter(|b| b["visible"] == false).map(|b| b["name"].as_str().unwrap().to_string()).collect();
        names.sort();
        names
    };
    let none: [&str; 0] = [];
    assert_eq!(hidden(&mut s), none);
    let copies = ["Box (Asm:1/Part:2)", "Box (Asm:2/Part:1)", "Box (Asm:2/Part:2)"];
    let show_all = json!({"visible": true, "unisolate": true});
    for (what, hide, show, expected) in [
        ("a body", json!({"items": ["Root"], "visible": false}), json!({"items": ["Root"], "visible": true}), vec!["Root"]),
        (
            "one of two copies",
            json!({"paths": [[asm, second]], "visible": false}),
            json!({"paths": [[asm, second]], "visible": true}),
            vec![copies[0]],
        ),
        ("a parent", json!({"paths": [[asm]], "visible": false}), json!({"paths": [[asm]], "visible": true}), vec!["Box", copies[0]]),
        ("an Isolate", json!({"paths": [[asm, first]], "visible": true, "isolate": true}), show_all, vec![copies[0], copies[1], copies[2], "Root"]),
        ("a folder", json!({"tree_folders": ["c0/bodies"], "visible": false}), json!({"tree_folders": ["c0/bodies"], "visible": true}), vec!["Root"]),
    ] {
        run(&mut s, "browser.visibility", hide);
        assert_eq!(hidden(&mut s), expected, "{what}");
        run(&mut s, "browser.visibility", show);
        assert_eq!(hidden(&mut s), none, "{what}, shown again");
    }
}

/// The JSON paths of every negative zero in a reply.
fn negative_zeros(v: &Value, at: &str, out: &mut Vec<String>) {
    match v {
        Value::Number(n) => {
            if n.as_f64().is_some_and(|f| f == 0.0 && f.is_sign_negative()) {
                out.push(at.to_string());
            }
        }
        Value::Array(a) => a.iter().enumerate().for_each(|(i, x)| negative_zeros(x, &format!("{at}[{i}]"), out)),
        Value::Object(m) => m.iter().for_each(|(k, x)| negative_zeros(x, &format!("{at}.{k}"), out)),
        _ => {}
    }
}

#[test]
fn totals_over_no_bodies_read_plain_zeros_not_negative_zero() {
    // An empty sum of floats is -0.0: a design with no bodies, or a placement holding none, totalled
    // area, volume and mass as "-0.0".
    let mut s = Session::default();
    let mut found = Vec::new();
    for (id, params) in [("inspect.measure", json!({})), ("inspect.overhang.report", json!({}))] {
        let reply = run(&mut s, id, params);
        negative_zeros(&reply, id, &mut found);
    }
    // The same when the design's bodies are all rolled out of the timeline.
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "timeline.roll_to_start", json!({}));
    for id in ["inspect.measure", "inspect.overhang.report"] {
        let reply = run(&mut s, id, json!({}));
        negative_zeros(&reply, &format!("rolled back: {id}"), &mut found);
    }
    // A placement that holds no bodies, measured together with one that does.
    let mut s = Session::default();
    for (name, boxed) in [("Plate", true), ("Empty", false)] {
        run(&mut s, "component.create", json!({"name": name}));
        if boxed {
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        }
        run(&mut s, "component.activate", json!({"component": "root"}));
    }
    let occurrence = |s: &Session, name: &str| s.doc.find_component(name).and_then(|c| s.doc.occurrence_of(c)).map(|o| o.id).unwrap_or(0);
    let (plate, empty) = (occurrence(&s, "Plate"), occurrence(&s, "Empty"));
    let reply = run(&mut s, "occurrence.properties", json!({"occurrence": plate, "with": [[empty]]}));
    assert!(reply["placements"].as_array().is_some_and(|rows| rows.len() == 2), "{reply}");
    negative_zeros(&reply, "occurrence.properties", &mut found);
    assert!(found.is_empty(), "negative zero in: {found:?}");
    // Nothing else changes: a design with a body still totals its real figures.
    let mut full = Session::default();
    run(&mut full, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let total = &run(&mut full, "inspect.measure", json!({}))["total"];
    assert_eq!(total["volume_mm3"].as_f64().map(f64::round), Some(1000.0), "{total}");
    assert_eq!(total["area_mm2"].as_f64().map(f64::round), Some(600.0), "{total}");
}

/// `inspect.check_body` over the whole design.
fn check_body(s: &mut Session, p: Value) -> Value {
    let r = run(s, "inspect.check_body", p);
    matches::<CheckBodyResult>("inspect.check_body", &r, false);
    r
}

/// The findings of `kind` on the first body.
fn findings<'a>(r: &'a Value, kind: &str) -> Vec<&'a Value> {
    r["bodies"][0]["findings"].as_array().unwrap().iter().filter(|f| f["kind"] == kind).collect()
}

/// The findings of `kind` on the first body: how many, and their lengths summed.
fn found(r: &Value, kind: &str) -> (usize, f64) {
    let lengths: Vec<f64> = findings(r, kind).iter().map(|f| num(&f["length_mm"])).collect();
    (lengths.len(), lengths.iter().sum())
}

/// #39289: a pad 0.01 mm thick joined to a block's front face leaves four edges 0.01 mm long, at
/// the pad's corners (x 10 and 15, z 10 and 15) and halfway through its thickness (y -0.005), and
/// between them its four sides, 0.01 mm wide and 5 mm long. They are notes: the body is usable.
/// Without the pad, or with a limit under 0.01 mm, it is sound.
#[test]
fn check_body_lists_the_short_edges_and_narrow_faces_of_a_pad_a_hundredth_thick() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    let block = json!({"body": "Block", "closed": true, "errors": 0, "notes": 0, "findings": []});
    let sound = json!({"verdict": "sound", "complete": true, "bodies": [block], "sampled": ["loose_edge"]});
    assert_eq!(check_body(&mut s, json!({})), sound);
    run(&mut s, "solid.box", json!({"length": 5, "width": 0.01, "height": 5, "corner": [10, -0.01, 10], "operation": "join", "targets": ["Block"]}));
    let (before, revision) = (s.doc.clone(), s.design_token());
    let r = check_body(&mut s, json!({"bodies": ["Block"], "tiny_mm": 0.05}));
    assert_eq!((&r["verdict"], &r["complete"]), (&json!("usable"), &json!(true)), "{r}");
    let body = &r["bodies"][0];
    assert_eq!((&body["closed"], &body["errors"], &body["notes"]), (&json!(true), &json!(0), &json!(8)), "{r}");
    let (count, total) = found(&r, "short_edge");
    assert_eq!(count, 4, "{r}");
    assert!(close(total, 0.04), "{r}");
    let edges = run(&mut s, "model.edges", json!({"body": "Block"}));
    let mut corners = Vec::new();
    for f in findings(&r, "short_edge") {
        assert!(close(num(&f["length_mm"]), 0.01), "{f}");
        assert_eq!((&f["severity"], &f["why"]), (&json!("note"), &json!("shorter than 0.05 mm")), "{f}");
        let at = triple(&f["at"]);
        assert!(close(at[1], -0.005), "{f}");
        corners.push([at[0].round() as i64, at[2].round() as i64]);
        // The index is the one `model.edges` lists the edge under.
        let listed = edges["edges"].as_array().unwrap().iter().find(|e| e["index"] == f["edge"]).unwrap();
        assert!(close(num(&listed["length"]), 0.01), "{listed}");
    }
    corners.sort_unstable();
    assert_eq!(corners, [[10, 10], [10, 15], [15, 10], [15, 15]], "{r}");
    let faces = run(&mut s, "model.faces", json!({"body": "Block"}));
    let mut middles = Vec::new();
    for f in findings(&r, "narrow_face") {
        assert!(close(num(&f["width_mm"]), 0.01) && close(num(&f["length_mm"]), 5.0), "{f}");
        assert_eq!((&f["severity"], &f["why"]), (&json!("note"), &json!("narrower than 0.05 mm")), "{f}");
        let at = triple(&f["at"]);
        assert!(close(at[1], -0.005), "{f}");
        middles.push([at[0], at[2]].map(|x| (10.0 * x).round() as i64));
        let listed = faces["faces"].as_array().unwrap().iter().find(|l| l["index"] == f["face"]).unwrap();
        assert!(close(num(&listed["area"]), 0.05), "{listed}");
    }
    middles.sort_unstable();
    assert_eq!(middles, [[100, 125], [125, 100], [125, 150], [150, 125]], "{r}");
    // The default limit is 0.05 mm; 0.005 mm lets the edges pass.
    assert_eq!(check_body(&mut s, json!({})), r);
    assert_eq!(check_body(&mut s, json!({"tiny_mm": 0.005})), sound);
    assert_eq!((&s.doc, s.design_token()), (&before, revision), "nothing is changed");
}

/// The largest circle that fits on a face decides, not its area: a rod's ends of 0.9 x 0.9 mm are
/// not narrow, the sides of a sheet, 0.01 x 100 mm, are, though they are larger. At a limit of 1 mm
/// the rod's six faces are, each 0.9 mm wide.
#[test]
fn check_body_goes_by_the_largest_circle_on_a_face_and_not_by_its_area() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 0.01, "height": 20, "body_name": "Sheet"}));
    run(&mut s, "solid.box", json!({"length": 0.9, "width": 0.9, "height": 30, "corner": [0, 10, 0], "body_name": "Rod"}));
    let r = check_body(&mut s, json!({"bodies": ["Sheet"]}));
    let mut sides: Vec<[f64; 2]> = findings(&r, "narrow_face").iter().map(|f| [num(&f["width_mm"]), num(&f["length_mm"])]).collect();
    sides.sort_by(|a, b| a[1].total_cmp(&b[1]));
    assert_eq!(sides.len(), 4, "{r}");
    for (side, length) in sides.iter().zip([20.0, 20.0, 100.0, 100.0]) {
        assert!(close(side[0], 0.01) && close(side[1], length), "{r}");
    }
    assert_eq!(check_body(&mut s, json!({"bodies": ["Rod"]}))["verdict"], "sound");
    let r = check_body(&mut s, json!({"bodies": ["Rod"], "tiny_mm": 1}));
    assert_eq!(findings(&r, "narrow_face").len(), 6, "{r}");
    assert!(findings(&r, "narrow_face").iter().all(|f| close(num(&f["width_mm"]), 0.9)), "{r}");
}

/// A face need not be flat to be narrow: the band round a disc 0.01 mm high and 20 mm across, as
/// long as the circle, and a round of radius 0.02 mm along an edge. Straight through space a circle
/// round the middle of that round reaches its sides an eighth of a turn away, 2 r sin(22.5°).
#[test]
fn check_body_finds_narrow_faces_that_are_round() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 0.01, "body_name": "Disc"}));
    let r = check_body(&mut s, json!({"bodies": ["Disc"]}));
    let [band] = findings(&r, "narrow_face")[..] else { panic!("one narrow face: {r}") };
    assert!(close(num(&band["width_mm"]), 0.01), "{band}");
    assert!((num(&band["length_mm"]) - 20.0 * std::f64::consts::PI).abs() < 1e-5, "{band}");
    let at = triple(&band["at"]);
    assert!(close(at[0].det_hypot(at[1]), 10.0) && close(at[2], 0.005), "{band}");

    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [50, 0, 0], "body_name": "Rounded"}));
    run(&mut s, "solid.fillet", json!({"edges": [[50, 0, 10]], "radius": 0.02}));
    let r = check_body(&mut s, json!({"bodies": ["Rounded"]}));
    let [round] = findings(&r, "narrow_face")[..] else { panic!("one narrow face: {r}") };
    let width = 4.0 * 0.02 * (std::f64::consts::PI / 8.0).det_sin();
    let area = 0.5 * std::f64::consts::PI * 0.02 * 20.0;
    assert!(close(num(&round["width_mm"]), width), "{round}");
    assert!((num(&round["length_mm"]) - area / width).abs() < 1e-5, "{round}");
}

/// A box whose top face stands 0.05 mm above its edges, within a tolerance of 0.1 mm the edges
/// carry: the four edges round it are loose, each by 0.05 mm, and the reply says that it sampled
/// them. A tolerance of 0.06 mm lets them pass.
#[cfg(feature = "solidcore")]
#[test]
fn check_body_lists_the_edges_that_lie_off_their_faces() {
    use solidcraft_kernel::api::record::brep::{Loop, Surface};
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Good"}));
    let mut record = s.model.state().bodies[0].body.record().clone();
    // The face whose own edges all lie at the top.
    let up = |e: u32| record.edges[e as usize].vertices.iter().all(|&v| close(record.vertices[v as usize].point[2], 10.0));
    let top =
        record.faces.iter().position(|f| f.loops.iter().all(|l| matches!(l, Loop::Edges { edges } if edges.iter().all(|u| up(u.edge))))).unwrap();
    match &mut record.faces[top].surface {
        Surface::Plane { origin, .. } => origin[2] += 0.05,
        Surface::PlaneThrough { origin, u_point, v_point } => [origin, u_point, v_point].into_iter().for_each(|p| p[2] += 0.05),
        other => panic!("a box has flat faces: {other:?}"),
    }
    let round: Vec<usize> = (0..record.edges.len()).filter(|&e| record.edges[e].uses.iter().any(|u| u.face as usize == top)).collect();
    assert_eq!(round.len(), 4);
    for &e in &round {
        record.edges[e].tolerance = 0.1;
    }
    put(&mut s, "Lifted", solidcraft_kernel::Body::from_record(record).unwrap());
    let r = check_body(&mut s, json!({"bodies": ["Lifted"]}));
    let loose = findings(&r, "loose_edge");
    assert_eq!(loose.iter().map(|f| f["edge"].as_u64().unwrap() as usize).collect::<Vec<_>>(), round, "{r}");
    for f in loose {
        assert!(close(num(&f["gap_mm"]), 0.05) && close(triple(&f["at"])[2], 10.0), "{f}");
        assert_eq!((&f["severity"], &f["face"]), (&json!("note"), &json!(top)), "{f}");
        assert_eq!(f["why"], "further than 0.01 mm from the face, sampled along the edge", "{f}");
    }
    assert_eq!(r["sampled"], json!(["loose_edge"]), "{r}");
    assert!(findings(&check_body(&mut s, json!({"bodies": ["Lifted"], "tolerance_mm": 0.06})), "loose_edge").is_empty());
    assert_eq!(check_body(&mut s, json!({"bodies": ["Good"]}))["verdict"], "sound");
}

/// A body with a seam, a pole or a rounded corner has nothing wrong with it.
#[test]
fn check_body_finds_the_plain_shapes_sound() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [50, 0, 0], "body_name": "Cylinder"}));
    run(&mut s, "solid.sphere", json!({"radius": 5, "center": [80, 0, 0], "body_name": "Sphere"}));
    run(&mut s, "solid.cone", json!({"radius": 5, "height": 10, "base": [110, 0, 0], "body_name": "Cone"}));
    run(&mut s, "solid.torus", json!({"major": 10, "minor": 2, "center": [150, 0, 0], "body_name": "Torus"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Rounded"}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 0, 20], [0, 10, 20], [0, 0, 10]], "radius": 2}));
    let r = check_body(&mut s, json!({}));
    assert_eq!((&r["verdict"], &r["complete"]), (&json!("sound"), &json!(true)), "{r}");
    assert_eq!(r["bodies"].as_array().unwrap().len(), 5, "{r}");
    assert!(r["bodies"].as_array().unwrap().iter().all(|b| b["closed"] == true), "{r}");
}

/// #39289: a 20 mm cube with its top face taken away is a surface body with four open edges round
/// the opening, 4 x 20 = 80 mm: notes. The same five faces read from a file that calls them a closed
/// solid should be closed, so the edges are errors.
#[test]
fn check_body_lists_open_edges_as_notes_or_errors() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Cube"}));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cube.step");
    run(&mut s, "file.export_step", json!({"path": path}));
    run(&mut s, "face.delete", json!({"body": "Cube", "faces": [[10, 10, 20]], "heal": false}));
    let r = check_body(&mut s, json!({}));
    assert_eq!((&r["verdict"], &r["complete"]), (&json!("usable"), &json!(true)), "{r}");
    let body = &r["bodies"][0];
    assert_eq!((&body["closed"], &body["errors"], &body["notes"]), (&json!(false), &json!(0), &json!(4)), "{r}");
    let (count, total) = found(&r, "open_edge");
    assert_eq!(count, 4, "{r}");
    assert!(close(total, 80.0), "{r}");
    assert!(body["findings"].as_array().unwrap().iter().all(|f| close(triple(&f["at"])[2], 20.0) && f["severity"] == "note"), "{r}");

    // The file's closed shell without its first face.
    let mut text = std::fs::read_to_string(&path).unwrap();
    let shell = text.find("CLOSED_SHELL").unwrap();
    let from = shell + text[shell..].find("(#").unwrap() + 1;
    let to = from + text[from..].find(',').unwrap() + 1;
    text.replace_range(from..to, "");
    std::fs::write(&path, text).unwrap();
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    let r = check_body(&mut s, json!({}));
    assert_eq!((&r["verdict"], &r["complete"]), (&json!("errors"), &json!(true)), "{r}");
    let body = &r["bodies"][0];
    assert_eq!((&body["closed"], &body["errors"], &body["notes"]), (&json!(false), &json!(4), &json!(0)), "{r}");
    let (count, total) = found(&r, "open_edge");
    assert_eq!(count, 4, "{r}");
    assert!(close(total, 80.0), "{r}");
}

/// `body` added to the design as `name`: one that no command makes.
#[cfg(feature = "solidcore")]
fn put(s: &mut Session, name: &str, body: solidcraft_kernel::Body) {
    let last = s.model.results.last_mut().unwrap();
    let mut next = (*last.state).clone();
    next.bodies.push(solidcraft_doc::ModelBody::new(name.into(), body, last.id));
    last.state = std::sync::Arc::new(next);
}

/// Three walls 10 mm long and 10 mm high that share the edge on the z axis: that edge is used three
/// times, and is one `crowded_edge` 10 mm long, no open one. The three other sides of each wall
/// are open, 9 x 10 = 90 mm.
#[cfg(feature = "solidcore")]
#[test]
fn check_body_tells_an_edge_of_three_faces_from_an_open_one() {
    use solidcraft_kernel::api::record::brep::{Loop, Region, Shell};
    let mut s = Session::default();
    for (i, end) in [[10.0, 0.0], [-10.0, 0.0], [0.0, 10.0]].into_iter().enumerate() {
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": format!("S{i}")}));
        let line = run(&mut s, "sketch.line", json!({"points": [[0, 0], end], "infer": false}))["curves"][0].clone();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": format!("S{i}"), "curves": [line], "distance": 10, "body_name": format!("W{i}")}));
    }
    // Stitch joins two of the walls along the axis and leaves the third one's edge on it open: the
    // record below puts the third wall on the shared edge.
    run(&mut s, "surface.stitch", json!({"bodies": ["W0", "W1", "W2"]}));
    let mut r = s.model.state().bodies[0].body.record().clone();
    let on_axis = |p: [f64; 3]| p[0].abs() < 1e-9 && p[1].abs() < 1e-9;
    let spines: Vec<usize> = (0..r.edges.len()).filter(|&e| r.edges[e].vertices.iter().all(|&v| on_axis(r.vertices[v as usize].point))).collect();
    let [keep, gone] = spines[..] else { panic!("the shared edge and the open one: {spines:?}") };
    assert_eq!((&r.edges[gone].curve, r.edges[gone].interval), (&r.edges[keep].curve, r.edges[keep].interval), "both run the same way");
    let moved = r.edges[gone].vertices;
    let onto = r.edges[keep].vertices;
    for edge in &mut r.edges {
        for v in &mut edge.vertices {
            *v = moved.iter().position(|m| m == v).map_or(*v, |i| onto[i]);
        }
    }
    for l in r.faces.iter_mut().flat_map(|f| &mut f.loops) {
        let Loop::Edges { edges } = l else { panic!("a wall has no loop of one vertex") };
        edges.iter_mut().filter(|u| u.edge as usize == gone).for_each(|u| u.edge = keep as u32);
    }
    let faces = r.shells.iter().flat_map(|shell| if let Shell::Faces { faces, .. } = shell { faces.clone() } else { Vec::new() }).collect();
    r.shells = vec![Shell::Faces { faces, wires: Vec::new() }];
    r.regions = vec![Region { shells: vec![0], void: false }];
    put(&mut s, "Tee", solidcraft_kernel::Body::from_record(r.canonical().unwrap().brep).unwrap());

    let r = check_body(&mut s, json!({"bodies": ["Tee"]}));
    let (crowded, open) = (found(&r, "crowded_edge"), found(&r, "open_edge"));
    assert_eq!((crowded.0, open.0), (1, 9), "{r}");
    assert!(close(crowded.1, 10.0) && close(open.1, 90.0), "{r}");
    let f = r["bodies"][0]["findings"].as_array().unwrap().iter().find(|f| f["kind"] == "crowded_edge").unwrap();
    assert!(close3(triple(&f["at"]), [0.0, 0.0, 5.0]) && f["severity"] == "note", "{f}");
}

/// A body the kernel's check refuses, one corner of a cube half a millimetre from its edges' ends,
/// has an error with the kernel's reason.
#[cfg(feature = "solidcore")]
#[test]
fn check_body_gives_the_kernels_reason_for_a_body_it_refuses() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Good"}));
    let mut record = s.model.state().bodies[0].body.record().clone();
    record.vertices[0].point[2] += 0.5;
    let refused = solidcraft_kernel::Body::from_record(record).unwrap();
    let why = solidcraft_kernel::validity(&refused).record.unwrap_err();
    assert!(why.starts_with("geometry: "), "{why}");
    put(&mut s, "Refused", refused);
    let r = check_body(&mut s, json!({}));
    assert_eq!(r["verdict"], "errors", "{r}");
    assert_eq!(r["bodies"][0], json!({"body": "Good", "closed": true, "errors": 0, "notes": 0, "findings": []}));
    assert_eq!(r["bodies"][1]["findings"][0], json!({"kind": "invalid", "severity": "error", "why": why}), "{r}");
}

/// A body the kernel cannot check (one edge's tolerance is 2 mm, over the kernel's 1 mm) is not
/// called sound: what could not be asked is listed with the kernel's reason.
#[cfg(feature = "solidcore")]
#[test]
fn check_body_never_calls_a_body_sound_that_the_kernel_cannot_check() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Good"}));
    let mut record = s.model.state().bodies[0].body.record().clone();
    record.edges[0].tolerance = 2.0;
    put(&mut s, "Loose", solidcraft_kernel::Body::from_record(record).unwrap());
    let r = check_body(&mut s, json!({}));
    assert_eq!((&r["verdict"], &r["complete"]), (&Value::Null, &json!(false)), "{r}");
    let missing: Vec<(&Value, &str)> =
        r["not_checked"].as_array().unwrap().iter().map(|m| (&m["body"], m["why"].as_str().unwrap().split(": ").next().unwrap())).collect();
    let loose = json!("Loose");
    let whys = [
        "how far from their faces could not be measured for its edges",
        "the kernel's own check could not run",
        "whether two of its faces cross could not be checked",
    ];
    assert_eq!(missing, whys.map(|why| (&loose, why)), "{r}");
    assert_eq!(check_body(&mut s, json!({"bodies": ["Good"]}))["verdict"], "sound");
}

/// A body another kernel holds and cannot give has nothing here to measure. It is not checked, with
/// that kernel's reason: neither sound nor at fault, and nothing is said of its edges.
#[cfg(feature = "solidcore")]
#[test]
fn check_body_never_calls_a_body_sound_that_its_kernel_cannot_give() {
    use solidcraft_kernel::api::{BackendError, BackendId, Exported, HeldBody};
    #[derive(Debug)]
    struct Unexported;
    impl HeldBody for Unexported {
        fn backend(&self) -> BackendId {
            BackendId("unexported")
        }
        fn export(&self) -> std::result::Result<Exported, BackendError> {
            Err(BackendError::Exchange("no record here".into()))
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Good"}));
    put(&mut s, "Elsewhere", solidcraft_kernel::Body::held(std::sync::Arc::new(Unexported)));
    let r = check_body(&mut s, json!({}));
    assert_eq!((&r["verdict"], &r["complete"]), (&Value::Null, &json!(false)), "{r}");
    assert_eq!(r["bodies"], json!([{"body": "Good", "closed": true, "errors": 0, "notes": 0, "findings": []}]));
    let missing = r["not_checked"].as_array().unwrap();
    assert_eq!((missing.len(), &missing[0]["body"]), (1, &json!("Elsewhere")), "{r}");
    assert!(missing[0]["why"].as_str().unwrap().contains("no record here"), "{r}");
}

/// A quarter-turned and translated scan, stored in the coordinates it was imported in.
fn scan_session(points: &[[f64; 3]], triangles: &[[u32; 3]]) -> Session {
    use solidcraft_doc::{FeatureKind, MeshData};
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    let mut doc = (*s.doc).clone();
    let scan = MeshData {
        name: "Scan".into(),
        positions: points.iter().flatten().copied().collect(),
        triangles: triangles.iter().flatten().copied().collect(),
        color: None,
        corner_normals: Default::default(),
        fan_diagonals: Default::default(),
    };
    doc.add_feature_in(
        FeatureKind::MeshImport { file: "scan.stl".into(), meshes: vec![scan] },
        Some("Imported mesh"),
        part["component"].as_u64().unwrap(),
    )
    .unwrap();
    let mut s = Session::new(doc);
    run(&mut s, "component.activate", json!({"component": 0}));
    // Quarter turn about Z, then translate. The original X axis now runs along Y.
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "to_matrix": [[0,-1,0,100],[1,0,0,50],[0,0,1,7]], "capture":false}));
    s
}

#[test]
fn check_body_finds_the_four_sides_of_a_missing_lid_in_world_coordinates() {
    let points = [[0., 0., 0.], [20., 0., 0.], [20., 20., 0.], [0., 20., 0.], [0., 0., 20.], [20., 0., 20.], [20., 20., 20.], [0., 20., 20.]];
    let triangles = [[0, 2, 1], [0, 3, 2], [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7]];
    let mut s = scan_session(&points, &triangles);
    let design = s.doc.to_json();
    let r = check_body(&mut s, json!({"bodies":"Scan"}));
    assert_eq!(found(&r, "open_edge"), (4, 80.0), "{r}");
    assert_eq!(r["bodies"][0]["mesh_edges"], json!({"open":4,"crowded":0}));
    assert_eq!(r["bodies"][0]["closed"], false);
    assert_eq!(r["sampled"], json!([]));
    let sides = findings(&r, "open_edge");
    for (f, at) in sides.iter().zip([[100., 60., 27.], [90., 50., 27.], [90., 70., 27.], [80., 60., 27.]]) {
        assert_eq!(triple(&f["at"]), at, "{f}");
        assert_eq!(f["mesh_edge"]["triangle_count"], 1);
        assert!(f.get("edge").is_none());
    }
    assert_eq!(sides[0]["mesh_edge"]["endpoints"], json!([[100.0, 50.0, 27.0], [100.0, 70.0, 27.0]]));
    assert_eq!(s.doc.to_json(), design);
}

#[test]
fn check_body_counts_both_kinds_of_mesh_edges_past_the_row_limit() {
    // 70 separate triangles, then three triangles with one common side.
    let mut points = Vec::new();
    let mut triangles = Vec::new();
    for i in 0..70_u32 {
        let x = 2.0 * f64::from(i);
        points.extend([[x, 0., 0.], [x + 1., 0., 0.], [x, 1., 0.]]);
        triangles.push([3 * i, 3 * i + 1, 3 * i + 2]);
    }
    points.extend([[0., 0., 1.], [2., 0., 1.], [0., 1., 1.], [0., -1., 1.], [0., 0., 2.]]);
    triangles.extend([[210, 211, 212], [211, 210, 213], [210, 211, 214]]);
    let mut s = scan_session(&points, &triangles);
    let r = check_body(&mut s, json!({}));
    let body = &r["bodies"][0];
    assert_eq!(body["mesh_edges"], json!({"open":216,"crowded":1}));
    assert_eq!(body["findings_total"], 217);
    assert_eq!(body["notes"], 217);
    assert_eq!(body["findings"].as_array().unwrap().len(), 200);
    let crowded = findings(&r, "crowded_edge");
    assert_eq!(crowded.len(), 1);
    assert_eq!(crowded[0]["mesh_edge"]["vertices"], json!([210, 211]));
    assert_eq!(crowded[0]["mesh_edge"]["triangle_count"], 3);
    assert_eq!(triple(&crowded[0]["at"]), [100., 51., 8.]);
    assert_eq!(r["verdict"], Value::Null);
    assert_eq!(r["complete"], false);
    let watch = std::sync::Arc::new(CancelledFrom { n: 20, asked: Default::default() });
    let stopped = solidcraft_kernel::watch::watching(watch, || check_body(&mut s, json!({})));
    assert_eq!(stopped["bodies"], json!([]));
    assert_eq!(stopped["not_checked"][0]["why"], "the check was cancelled");
    assert_eq!(stopped["verdict"], Value::Null);
    assert_eq!(stopped["complete"], false);
}

/// Even a closed mesh only gets an edge check. The exact box beside it can still be checked in full.
#[test]
fn check_body_never_calls_a_mesh_body_sound() {
    let mut s = mesh_box_session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [50, 0, 0], "body_name": "Block"}));
    let r = check_body(&mut s, json!({}));
    assert_eq!((&r["verdict"], &r["complete"]), (&Value::Null, &json!(false)), "{r}");
    assert_eq!(r["not_checked"], json!([{"body": "Mesh", "why": "only triangle edge use was checked on the mesh"}]));
    assert_eq!(
        r["bodies"],
        json!([
            {"body":"Mesh","closed":true,"mesh_edges":{"open":0,"crowded":0},"errors":0,"notes":0,"findings":[]},
            {"body":"Block","closed":true,"errors":0,"notes":0,"findings":[]}
        ])
    );
    assert_eq!(check_body(&mut s, json!({"bodies": "Block"}))["verdict"], "sound");
}

/// A placed part is checked where it stands: the pad's edges and sides (the middles of two of them
/// at x 12.5) of a copy 100 mm along X are listed there (in tenths of a mm).
#[test]
fn check_body_places_the_findings_in_the_world() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 0.01, "height": 5, "corner": [10, -0.01, 10], "operation": "join", "targets": ["Block"]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.copy", json!({"component": part["component"], "translate": [100, 0, 0]}));
    let r = check_body(&mut s, json!({"bodies": ["Block (Part:2)"]}));
    let mut x: Vec<i64> = r["bodies"][0]["findings"].as_array().unwrap().iter().map(|f| (10.0 * triple(&f["at"])[0]).round() as i64).collect();
    x.sort_unstable();
    assert_eq!(x, [1100, 1100, 1100, 1125, 1125, 1150, 1150, 1150], "{r}");
}

/// A prism on a circle's 100 points has 300 edges and 102 faces, all of them under a limit of a
/// kilometre: the first 200 are listed, and the number of all of them is given.
#[test]
fn check_body_cuts_a_long_list_and_says_how_long_it_is() {
    let mut s = Session::default();
    let points: Vec<[f64; 2]> = (0..100)
        .map(|i| {
            let a = f64::from(i) * std::f64::consts::TAU / 100.0;
            [50.0 * a.det_cos(), 50.0 * a.det_sin()]
        })
        .collect();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": points, "infer": false, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10}));
    let r = check_body(&mut s, json!({"tiny_mm": 1.0e6}));
    let body = &r["bodies"][0];
    assert_eq!((&r["verdict"], &body["notes"], &body["findings_total"]), (&json!("usable"), &json!(402), &json!(402)), "{r}");
    assert_eq!(body["findings"].as_array().unwrap().len(), 200);
}

/// A watch that says the work is cancelled from its `n`th question on.
struct CancelledFrom {
    n: usize,
    asked: std::sync::atomic::AtomicUsize,
}

impl solidcraft_kernel::watch::Watch for CancelledFrom {
    fn cancelled(&self) -> bool {
        self.asked.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= self.n
    }
    fn progress(&self, _stage: &'static str, _done: usize, _total: usize) {}
}

/// Cancelled at any point, the check never says `sound` or `usable`, and says that it was cancelled.
#[test]
fn check_body_cancelled_anywhere_is_not_complete() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    let (mut cancelled, mut n) = (0, 0);
    loop {
        let watch = std::sync::Arc::new(CancelledFrom { n, asked: Default::default() });
        let r = solidcraft_kernel::watch::watching(watch.clone(), || check_body(&mut s, json!({})));
        if watch.asked.load(std::sync::atomic::Ordering::Relaxed) <= n {
            assert_eq!((&r["verdict"], &r["complete"]), (&json!("sound"), &json!(true)), "{r}");
            break;
        }
        assert_eq!((&r["verdict"], &r["complete"]), (&Value::Null, &json!(false)), "from question {n}: {r}");
        assert_eq!(r["not_checked"], json!([{"body": "Block", "why": "the check was cancelled"}]), "from question {n}");
        cancelled += 1;
        // Every question at first, then further and further apart.
        n += 1 + n / 20;
    }
    assert!(cancelled > 12, "cancelled at each edge at least: {cancelled}");
}

/// A watch that cancels `progress`, as a window's Cancel does, at the `n`th question.
struct CancelsAt {
    n: usize,
    asked: std::sync::atomic::AtomicUsize,
    progress: std::sync::Arc<solidcraft_doc::progress::Progress>,
}

impl solidcraft_kernel::watch::Watch for CancelsAt {
    fn cancelled(&self) -> bool {
        if self.asked.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == self.n {
            self.progress.cancel();
        }
        self.progress.is_cancelled()
    }
    fn progress(&self, _stage: &'static str, _done: usize, _total: usize) {}
}

/// Cancelled at any point, the check answers with what it found until then and says that it was
/// cancelled. A pad a hundredth thick on a block gives four edges 0.01 mm long and four faces that
/// wide. The edges come first, then one face after the other.
#[test]
fn check_body_cancelled_keeps_what_it_found() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 0.01, "height": 5, "corner": [10, -0.01, 10], "operation": "join", "targets": ["Block"]}));
    let whole = check_body(&mut s, json!({}));
    let all = whole["bodies"][0]["findings"].as_array().unwrap().clone();
    assert_eq!(all.len(), 8, "{whole}");
    let (mut counts, mut n) = (Vec::new(), 0);
    loop {
        let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
        let watch = std::sync::Arc::new(CancelsAt { n, asked: Default::default(), progress: progress.clone() });
        let answer = || solidcraft_kernel::watch::watching(watch, || s.execute("inspect.check_body", &json!({})));
        let r = solidcraft_doc::progress::watch(progress.clone(), answer).unwrap_or_else(|e| panic!("from question {n}: {e}"));
        if !progress.is_cancelled() {
            assert_eq!(r, whole);
            break;
        }
        assert_eq!((&r["verdict"], &r["complete"]), (&Value::Null, &json!(false)), "from question {n}: {r}");
        assert_eq!(r["not_checked"], json!([{"body": "Block", "why": "the check was cancelled"}]), "from question {n}");
        let found = r["bodies"][0]["findings"].as_array().cloned().unwrap_or_default();
        assert_eq!(found, all[..found.len()], "from question {n}");
        counts.push(found.len());
        // Every question at first, then further and further apart.
        n += 1 + n / 50;
    }
    assert!(counts.is_sorted(), "{counts:?}");
    counts.dedup();
    assert_eq!(counts, [0, 1, 2, 3, 4, 5, 6, 7, 8]);
}

/// Measuring the faces and the edges of a body, stopped by the kernel's own token at any of its
/// checks, says that it was stopped, with the first of those it finds: never that a face or an edge
/// could not be measured, and never a part of the answer as if it were the whole.
#[test]
fn measuring_a_body_stopped_anywhere_is_not_a_failed_measurement() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 5, "width": 0.01, "height": 5, "body_name": "Sheet"}));
    let state = s.model.state();
    let body = &state.bodies[0].body;
    // How many are found, whether it was stopped, and all of the answer.
    type Answer = (usize, bool, String);
    fn read<T: std::fmt::Debug>(answer: Result<solidcraft_kernel::Measured<T>, String>) -> Result<Answer, String> {
        answer.map(|m| {
            assert!(m.failed.is_empty(), "{m:?}");
            (m.found.len(), m.stopped, m.found.iter().map(|f| format!("{f:?};")).collect())
        })
    }
    // The four sides of the sheet are 0.01 mm wide, and no edge lies off its faces.
    let faces = || read(solidcraft_kernel::narrow_faces(body, 0.05));
    let edges = || read(solidcraft_kernel::loose_edges(body, 0.01));
    let measures: [(&str, usize, &dyn Fn() -> Result<Answer, String>); 2] = [("the faces", 4, &faces), ("the edges", 0, &edges)];
    for (what, count, measure) in measures {
        let whole = measure().unwrap();
        assert_eq!((whole.0, whole.1), (count, false), "{whole:?}");
        let (mut stopped, mut n) = (Vec::new(), 1);
        loop {
            let (answer, spent) = solidcraft_kernel::within_polls(n, measure);
            let answer = answer.unwrap();
            if !spent {
                assert_eq!(answer, whole);
                break;
            }
            assert!(answer.1 && whole.2.starts_with(&answer.2), "{what}, at check {n}: {answer:?}");
            stopped.push(answer.0);
            // Every check at first, then further and further apart.
            n += 1 + n / 20;
        }
        assert!(stopped.len() > 20 && stopped.is_sorted(), "{what}: {stopped:?}");
        // One more after the other. All of them only where a face without a finding comes last: the one
        // it is stopped at is not among them.
        stopped.dedup();
        assert!(stopped.len() >= count.max(1) && stopped.iter().copied().eq(0..stopped.len()), "{what}: {stopped:?}");
    }
}

/// A round where two cylinders cross and the flanks of a cut thread are kept by their definition,
/// and what is measured is a net within a certified deviation of it. The faces are far wider than
/// the limit, also one not much larger than that deviation, so none is left unchecked.
#[cfg(feature = "solidcore")]
#[test]
fn check_body_measures_faces_known_by_a_definition() {
    use solidcraft_kernel::api::record::brep::{Surface, blend::BlendDefinition};
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "body_name": "Tee"}));
    run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 25, "base": [0, 0, 20], "axis": "X", "operation": "join", "targets": ["Tee"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 0, 26]], "radius": 1}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 12, "base": [40, 0, 0], "body_name": "Shaft"}));
    run(&mut s, "solid.thread", json!({"face": [45, 0, 6], "designation": "M10x1.5", "modeled": true}));
    let state = s.model.state();
    for name in ["Tee", "Shaft"] {
        let record = state.body(name).unwrap().body.record().clone();
        let deviations: Vec<f64> = (record.faces.iter())
            .filter_map(|f| match &f.surface {
                Surface::Blend { definition } => match definition.as_ref() {
                    BlendDefinition::Procedural(d) => Some(d.bound),
                    _ => None,
                },
                Surface::Sweep { definition } => Some(definition.bound),
                _ => None,
            })
            .collect();
        println!("{name}: {deviations:?}");
        assert!(!deviations.is_empty() && deviations.iter().all(|d| *d > 0.0 && *d < 1e-3), "{name}: {deviations:?}");
        for tiny in [0.05, 0.001] {
            let r = check_body(&mut s, json!({"bodies": [name], "tiny_mm": tiny}));
            assert_eq!((&r["complete"], findings(&r, "narrow_face").len()), (&json!(true), 0), "{name}: {r}");
        }
    }
}

#[test]
fn check_body_refuses_hostile_input_in_every_mode() {
    let id = "inspect.check_body";
    let bad = [
        json!({"bodies": ["missing"]}),
        json!({"bodies": ["Block", "missing"]}),
        json!({"bodies": 5}),
        json!({"tiny_mm": 0}),
        json!({"tiny_mm": -0.05}),
        json!({"tiny_mm": "NaN"}),
        json!({"tiny_mm": 1.1e6}),
        json!({"tiny_mm": 1.0e300}),
        json!({"tolerance_mm": 0}),
        json!({"tolerance_mm": -0.01}),
        json!({"tolerance_mm": "NaN"}),
        json!({"tolerance_mm": 1.1e6}),
        json!({"tiny_mm": 0.05, "tolerance_mm": 1.0e300}),
    ];
    for mode in ParamCheck::ALL {
        let mut s = Session { param_check: mode, ..Session::default() };
        assert!(matches!(s.execute(id, &json!({})), Err(crate::EngineError::BadParams { .. })), "{mode:?}: nothing to check");
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
        for params in &bad {
            assert!(matches!(s.execute(id, params), Err(crate::EngineError::BadParams { .. })), "{mode:?}: {params}");
        }
        for params in
            [json!({}), json!({"bodies": null, "tiny_mm": null, "tolerance_mm": null}), json!({"bodies": []}), json!({"bodies": ["Block", "Block"]})]
        {
            let r = run(&mut s, id, params);
            assert_eq!((&r["verdict"], r["bodies"].as_array().unwrap().len()), (&json!("sound"), 1), "{mode:?}: {r}");
        }
    }
}

#[test]
fn measure_summary_and_total_bbox_union_and_open_bodies() {
    let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
    // Empty design omits total.bbox in both full and summary forms.
    for params in [json!({}), json!({"summary": true})] {
        let m = run(&mut s, "inspect.measure", params.clone());
        matches::<MeasureResult>("inspect.measure", &m, false);
        assert_eq!(m["body_count"], 0, "{params}: {m}");
        assert!(m["total"].get("bbox").is_none(), "empty design must omit total.bbox: {params}: {m}");
    }
    // Two offset boxes: total.bbox is the exact union [0, -5, 0]..[30, 10, 15].
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 15, "corner": [20, -5, 0], "body_name": "B"}));
    for params in [json!({}), json!({"summary": true})] {
        let m = run(&mut s, "inspect.measure", params.clone());
        matches::<MeasureResult>("inspect.measure", &m, false);
        assert_eq!(m["body_count"], 2, "{params}: {m}");
        assert_eq!(m["total"]["volume_mm3"].as_f64().map(f64::round), Some(2500.0), "{params}: {m}");
        let min = m["total"]["bbox"]["min"].as_array().unwrap();
        let max = m["total"]["bbox"]["max"].as_array().unwrap();
        for (got, want) in min.iter().zip([0.0, -5.0, 0.0]).chain(max.iter().zip([30.0, 10.0, 15.0])) {
            assert!((got.as_f64().unwrap() - want).abs() < 1e-6, "{params}: {m}");
        }
    }
    // Open surface body preserves volume_mm3: null in summary mode (never fabricated 0.0).
    let mut open = Session { param_check: ParamCheck::Strict, ..Session::default() };
    run(&mut open, "sketch.create", json!({"plane": "XY"}));
    run(&mut open, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    run(&mut open, "sketch.finish", json!({}));
    run(&mut open, "surface.extrude", json!({"curves": ["l1"], "distance": 5}));
    let m = run(&mut open, "inspect.measure", json!({"summary": true}));
    matches::<MeasureResult>("inspect.measure", &m, false);
    assert_eq!(m["body_count"], 1, "{m}");
    assert_eq!(m["bodies"][0]["closed"], false, "{m}");
    assert!(m["bodies"][0]["volume_mm3"].is_null(), "open body volume must stay null: {m}");
    assert!(m["total"]["bbox"].is_object(), "{m}");
    // Non-boolean summary is refused under Strict.
    assert!(open.execute("inspect.measure", &json!({"summary": "yes"})).is_err());
}
