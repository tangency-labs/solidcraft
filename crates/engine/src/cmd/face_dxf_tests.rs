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

fn laid_out(s: &mut Session, options: Value) -> String {
    let mut p = json!({"body": "Plate", "point": [30, 20, 10]});
    p.as_object_mut().unwrap().extend(options.as_object().unwrap().clone());
    run(s, CMD, p)["dxf"].as_str().unwrap().to_string()
}

/// The file's unit code, and the layer and kind of each entity in the file's order.
fn entities(text: &str) -> (String, Vec<(String, String)>) {
    let pairs: Vec<(&str, &str)> = text.lines().map(str::trim).collect::<Vec<_>>().as_chunks::<2>().0.iter().map(|c| (c[0], c[1])).collect();
    let unit = pairs.iter().skip_while(|p| p.1 != "$INSUNITS").nth(1).unwrap().1.to_string();
    let mut out = Vec::new();
    for (code, value) in pairs.iter().skip_while(|p| **p != ("2", "ENTITIES")).skip(1).take_while(|p| **p != ("0", "ENDSEC")) {
        match *code {
            "0" => out.push((String::new(), value.to_string())),
            "8" => out.last_mut().unwrap().0 = value.to_string(),
            _ => {}
        }
    }
    (unit, out)
}

#[test]
fn the_defaults_given_are_the_file_without_them() {
    let mut s = Session::default();
    plate(&mut s);
    let plain = laid_out(&mut s, json!({}));
    for options in [
        json!({"units": "mm", "angle": 0, "mirror": false, "origin": "model", "layers": "single"}),
        json!({"angle": 360}),
        json!({"units": null, "angle": null, "mirror": null, "origin": null, "layers": null}),
    ] {
        assert_eq!(laid_out(&mut s, options.clone()), plain, "{options}");
    }
}

/// The plate turned and flipped by hand: its box, and where the hole at (10, 8) goes.
#[test]
fn turned_and_mirrored_the_hole_is_where_it_belongs() {
    let mut s = Session::default();
    plate(&mut s);
    for (options, outline, hole) in [
        (json!({"angle": 90}), [-30.0, 0.0, 0.0, 40.0], [-8.0, 10.0]),
        (json!({"angle": -90}), [0.0, -40.0, 30.0, 0.0], [8.0, -10.0]),
        (json!({"angle": 180}), [-40.0, -30.0, 0.0, 0.0], [-10.0, -8.0]),
        (json!({"mirror": true}), [-40.0, 0.0, 0.0, 30.0], [-10.0, 8.0]),
        // Mirrored first, then turned.
        (json!({"mirror": true, "angle": 90}), [-30.0, -40.0, 0.0, 0.0], [-8.0, -10.0]),
        (json!({"mirror": true, "angle": 90, "origin": "corner"}), [0.0, 0.0, 30.0, 40.0], [22.0, 30.0]),
        (json!({"origin": "Corner"}), [0.0, 0.0, 40.0, 30.0], [10.0, 8.0]),
    ] {
        let text = laid_out(&mut s, options.clone());
        assert_plate(&solidcraft_io::read_dxf(&text).unwrap(), outline, hole);
    }
}

/// Turned by any angle the part keeps its size, and the hole stays one circle.
#[test]
fn any_angle_keeps_the_size_and_the_circle() {
    let mut s = Session::default();
    plate(&mut s);
    let shapes = solidcraft_io::read_dxf(&laid_out(&mut s, json!({"angle": 30, "origin": "corner"}))).unwrap();
    let mut lengths: Vec<f64> = lines(&shapes).iter().map(|(a, b)| a.dist(*b)).collect();
    lengths.sort_by(f64::total_cmp);
    assert!(close(&lengths, &[30.0, 30.0, 40.0, 40.0]), "{shapes:?}");
    // Leaning left by 30 degrees, the plate's box is 40 cos 30 + 30 sin 30 wide and 40 sin 30 + 30 cos 30 high.
    let cos = 0.75f64.sqrt();
    assert!(close(&bounds(&lines(&shapes)), &[0.0, 0.0, 40.0 * cos + 15.0, 20.0 + 30.0 * cos]), "{shapes:?}");
    let [(hole, radius)] = circles(&shapes)[..] else { panic!("{shapes:?}") };
    // Its corner at the model origin is now 15 from the left, on the bottom.
    assert!(close(&[hole.x, hole.y, radius], &[15.0 + 10.0 * cos - 4.0, 5.0 + 8.0 * cos, 3.0]), "{hole:?}");
}

/// The corner is the outline's own, not that of its end points: a disc has none.
#[test]
fn a_discs_corner_is_the_box_around_the_circle() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 2, "base": [50, 50, 0], "body_name": "Disc"}));
    for angle in [0.0, 37.5] {
        let p = json!({"body": "Disc", "point": [50, 50, 2], "origin": "corner", "angle": angle});
        let shapes = solidcraft_io::read_dxf(run(&mut s, CMD, p.clone())["dxf"].as_str().unwrap()).unwrap();
        let [(centre, radius)] = circles(&shapes)[..] else { panic!("{shapes:?}") };
        assert!(close(&[centre.x, centre.y, radius], &[20.0, 20.0, 20.0]), "{angle}: {shapes:?}");
        let shown = super::face_drawing(&s, &p).unwrap();
        assert!(close(&[shown.bounds.min.x, shown.bounds.min.y, shown.bounds.max.x, shown.bounds.max.y], &[0.0, 0.0, 40.0, 40.0]), "{shown:?}");
    }
}

#[test]
fn inches_are_written_as_inches() {
    let mut s = Session::default();
    plate(&mut s);
    let text = laid_out(&mut s, json!({"units": "inches"}));
    assert_eq!(entities(&text).0, "1", "inches");
    assert!(text.lines().any(|l| l.trim().starts_with("1.5748")), "40 mm: {text}");
    // Read back by its unit, the part has its size.
    assert_plate(&solidcraft_io::read_dxf(&text).unwrap(), [0.0, 0.0, 40.0, 30.0], [10.0, 8.0]);
}

/// Round, square and blind: whatever opens the face goes on CUT, before the outline.
#[test]
fn every_opening_is_on_its_own_layer_before_the_outline() {
    let mut s = Session::default();
    plate(&mut s);
    run(&mut s, "solid.box", json!({"length": 6, "width": 4, "height": 10, "corner": [20, 5, 0], "operation": "cut", "targets": ["Plate"]}));
    run(&mut s, "solid.box", json!({"length": 6, "width": 4, "height": 5, "corner": [20, 22, 5], "operation": "cut", "targets": ["Plate"]}));
    let (_, got) = entities(&laid_out(&mut s, json!({"layers": "roles"})));
    let layers: Vec<&str> = got.iter().map(|e| e.0.as_str()).collect();
    assert_eq!(layers, [["CUT"; 9].as_slice(), &["OUTLINE"; 4]].concat(), "{got:?}");
    assert_eq!(got.iter().filter(|e| e.1 == "CIRCLE").count(), 1, "{got:?}");
    let shown = super::face_drawing(&s, &json!({"body": "Plate", "point": [30, 20, 10], "layers": "roles"})).unwrap();
    assert_eq!(shown.curves.iter().filter(|c| c.opening).count(), 9, "{shown:?}");
}

/// A profile search cut short could miss an opening and write it as the outline: refused instead.
#[test]
fn openings_from_a_search_cut_short_are_refused() {
    let mut s = Session::default();
    plate(&mut s);
    let face = json!({"body": "Plate", "point": [30, 20, 10]});
    let (sketch, _) = super::outline(&s, &face).unwrap();
    let whole = solidcraft_sketch::find_profiles_checked(&sketch);
    assert_eq!(super::openings_found(&sketch, whole.clone()).unwrap().iter().filter(|o| **o).count(), 1);
    let cut_short = solidcraft_sketch::ProfileSearch { incomplete: true, ..whole };
    let refused = super::openings_found(&sketch, cut_short).unwrap_err().to_string();
    assert!(refused.contains("too many edges"), "{refused}");
}
