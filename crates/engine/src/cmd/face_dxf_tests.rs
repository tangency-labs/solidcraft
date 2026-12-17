//! `file.export_face_dxf`: the drawings read back and measured against sizes known by hand.

use cad_values::{Vec2, Vec3};
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::{Document, FeatureKind, MeshData};
use solidcraft_geom::prelude::*;
use solidcraft_io::Geom2;

use super::CMD;
use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// A 40 x 30 x 10 plate with a hole of radius 3 through it at (10, 8), nearer one corner than the
/// others so a mirrored drawing shows.
fn plate(s: &mut Session) {
    run(s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
    run(s, "solid.cylinder", json!({"radius": 3, "height": 10, "base": [10, 8, 0], "operation": "cut", "targets": ["Plate"]}));
}

fn drawing(s: &mut Session, body: &str, point: [f64; 3]) -> Vec<Geom2> {
    let out = run(s, CMD, json!({"body": body, "point": point}));
    let shapes = solidcraft_io::read_dxf(out["dxf"].as_str().unwrap()).unwrap();
    assert_eq!(out["entities"], shapes.len(), "{shapes:?}");
    shapes
}

fn circles(shapes: &[Geom2]) -> Vec<(Vec2, f64)> {
    shapes.iter().filter_map(|g| if let Geom2::Circle(c, r) = g { Some((*c, *r)) } else { None }).collect()
}

fn lines(shapes: &[Geom2]) -> Vec<(Vec2, Vec2)> {
    shapes.iter().filter_map(|g| if let Geom2::Line(a, b) = g { Some((*a, *b)) } else { None }).collect()
}

/// The lowest and highest x and y the lines reach.
fn bounds(lines: &[(Vec2, Vec2)]) -> [f64; 4] {
    lines
        .iter()
        .flat_map(|(a, b)| [a, b])
        .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |m, p| [m[0].min(p.x), m[1].min(p.y), m[2].max(p.x), m[3].max(p.y)])
}

fn close(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6)
}

/// The four sides and the one circle, each as itself, with `outline` as the sides' bounds and the
/// hole at `hole`.
fn assert_plate(shapes: &[Geom2], outline: [f64; 4], hole: [f64; 2]) {
    assert_eq!(shapes.len(), 5, "{shapes:?}");
    assert_eq!(lines(shapes).len(), 4, "{shapes:?}");
    assert!(close(&bounds(&lines(shapes)), &outline), "{shapes:?}");
    let round = circles(shapes);
    assert!(round.len() == 1 && close(&[round[0].0.x, round[0].0.y, round[0].1], &[hole[0], hole[1], 3.0]), "{shapes:?}");
}

#[test]
fn the_top_of_a_plate_is_its_outline_and_its_hole() {
    let mut s = Session::default();
    plate(&mut s);
    let before = s.doc.clone();
    assert_plate(&drawing(&mut s, "Plate", [30.0, 20.0, 10.0]), [0.0, 0.0, 40.0, 30.0], [10.0, 8.0]);
    assert!(std::sync::Arc::ptr_eq(&before, &s.doc), "the design is not changed");
}

/// Seen from below, x still runs along the model's X and y runs against its Y. A drawing made from
/// above would put the hole at y = 8 and the part cut from it would be the wrong hand.
#[test]
fn the_bottom_is_seen_from_below_and_not_mirrored() {
    let mut s = Session::default();
    plate(&mut s);
    assert_plate(&drawing(&mut s, "Plate", [30.0, 20.0, 0.0]), [0.0, -30.0, 40.0, 0.0], [10.0, -8.0]);
}

#[test]
fn a_side_face_stands_upright() {
    let mut s = Session::default();
    plate(&mut s);
    let shapes = drawing(&mut s, "Plate", [40.0, 15.0, 5.0]);
    assert_eq!((shapes.len(), lines(&shapes).len()), (4, 4), "{shapes:?}");
    assert!(close(&bounds(&lines(&shapes)), &[0.0, 0.0, 30.0, 10.0]), "{shapes:?}");
}

#[test]
fn rounded_corners_stay_arcs() {
    let mut s = Session::default();
    plate(&mut s);
    run(&mut s, "solid.fillet", json!({"body": "Plate", "radius": 5, "edges": [[40, 0, 5], [40, 30, 5]]}));
    let shapes = drawing(&mut s, "Plate", [30.0, 20.0, 10.0]);
    let radii: Vec<f64> = shapes.iter().filter_map(|g| if let Geom2::Arc { c, a, .. } = g { Some((*a - *c).len()) } else { None }).collect();
    assert!(close(&radii, &[5.0, 5.0]), "{shapes:?}");
    assert_eq!((lines(&shapes).len(), circles(&shapes).len()), (4, 1), "{shapes:?}");
}

/// A component moved and turned in the assembly: its face is found where the design shows it and
/// its drawing has the part's own size.
#[test]
fn a_turned_components_face_keeps_its_size() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part"}));
    plate(&mut s);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": "Part:1", "translate": [100, 20, 30], "axis": [1, 0, 0], "angle": "30 deg", "move_grounded": true}),
    );
    let world = s.world_state().unwrap();
    let body = world.bodies.first().unwrap();
    let up = Vec3::new(0.0, -0.5, 0.75f64.sqrt());
    let top = (0..body.body.face_count()).find(|&i| body.body.planar_face(i).is_some_and(|f| f.normal().dist(up) < 1e-6)).unwrap();
    let mesh = body.mesh();
    let triangle = mesh.triangles.iter().zip(&mesh.tri_face).find(|(_, f)| **f as usize == top).unwrap().0;
    let [a, b, c] = mesh.tri(triangle).unwrap();
    let at = (a + b + c) / 3.0;
    let name = body.name.clone();
    let shapes = drawing(&mut s, &name, [at.x, at.y, at.z]);
    let [x0, y0, x1, y1] = bounds(&lines(&shapes));
    assert!(close(&[x1 - x0, y1 - y0], &[40.0, 30.0]), "{shapes:?}");
    assert_plate(&shapes, [x0, y0, x1, y1], [x0 + 10.0, y0 + 8.0]);
}

#[test]
fn a_path_writes_the_file_and_no_path_returns_the_same_drawing() {
    let mut s = Session::default();
    plate(&mut s);
    let path = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-face-dxf-{}.dxf", std::process::id()));
    let shown = path.to_string_lossy().to_string();
    let text = run(&mut s, CMD, json!({"body": "Plate", "point": [30, 20, 10], "path": " "}));
    let written = run(&mut s, CMD, json!({"body": "Plate", "point": [30, 20, 10], "path": shown}));
    let file = std::fs::read_to_string(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    assert_eq!((&written["path"], &written["entities"]), (&json!(shown), &json!(5)), "{written}");
    assert_eq!(text["dxf"], file);
    let header: Vec<&str> = file.lines().map(str::trim).skip_while(|l| *l != "$INSUNITS").take(3).collect();
    assert_eq!(header, ["$INSUNITS", "70", "4"], "millimetres");
}

/// A point on an edge or a corner lies on several faces: none of them is picked silently. A point
/// given in rounded numbers still finds its face.
#[test]
fn a_point_on_an_edge_is_refused_and_a_rounded_point_is_not() {
    let mut s = Session::default();
    plate(&mut s);
    for point in [[40.0, 15.0, 10.0], [40.0, 30.0, 10.0], [13.0, 8.0, 10.0]] {
        let e = s.execute(CMD, &json!({"body": "Plate", "point": point})).unwrap_err().to_string();
        assert!(e.contains("several faces"), "{point:?}: {e}");
    }
    assert_plate(&drawing(&mut s, "Plate", [30.0, 20.0, 10.001]), [0.0, 0.0, 40.0, 30.0], [10.0, 8.0]);
}

/// A box with a face taken off is a surface body: its flat faces are not a solid's. Closed again,
/// it is a solid and exports.
#[test]
fn a_surface_body_is_refused_until_it_is_a_solid_again() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}));
    run(&mut s, "face.delete", json!({"faces": [[5, 5, 10]], "heal": false}));
    let e = s.execute(CMD, &json!({"body": "Box", "point": [5, 5, 0]})).unwrap_err().to_string();
    assert!(e.contains("surface body"), "{e}");
    run(&mut s, "surface.patch", json!({"edges": [[5, 0, 10], [10, 5, 10], [5, 10, 10], [0, 5, 10]], "body": "Box", "body_name": "Lid"}));
    run(&mut s, "surface.stitch", json!({"bodies": ["Box", "Lid"]}));
    assert_eq!(drawing(&mut s, "Box", [5.0, 5.0, 0.0]).len(), 4);
}

/// A curved face, a point off the body and a mesh body are refused, and no file is left behind.
#[test]
fn what_has_no_flat_face_there_is_refused_without_a_file() {
    let path = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-face-dxf-refused-{}.dxf", std::process::id()));
    let mut s = Session::default();
    plate(&mut s);
    let mesh = s.world_state().unwrap().body("Plate").unwrap().mesh().clone();
    let mut doc = Document::default();
    let data = MeshData {
        name: "Scan".into(),
        positions: mesh.positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect::<Vec<_>>().into(),
        triangles: mesh.triangles.iter().flatten().copied().collect::<Vec<_>>().into(),
        color: None,
        corner_normals: Default::default(),
        fan_diagonals: Default::default(),
        placement: None,
    };
    doc.add_feature(FeatureKind::MeshImport { file: "scan.stl".into(), meshes: vec![data] }, None).unwrap();
    let mut scan = Session::new(doc);
    for (session, body, point, says) in [(&mut s, "Plate", [13, 8, 5], "flat face"), (&mut scan, "Scan", [30, 20, 10], "mesh body")] {
        let e = session.execute(CMD, &json!({"body": body, "point": point, "path": path.to_string_lossy()})).unwrap_err().to_string();
        assert!(e.contains(says), "{e}");
    }
    let e = s.execute(CMD, &json!({"body": "Plate", "point": [500, 0, 0], "path": path.to_string_lossy()})).unwrap_err().to_string();
    assert!(e.contains("no face"), "{e}");
    assert!(!path.exists());
}
