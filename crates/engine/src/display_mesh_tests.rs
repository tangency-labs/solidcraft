//! What the application draws of a large sheet with small bends and holes, and that what
//! reads the same mesh (bounds, picks, inside tests) answers as before.

use solidcraft_geom::prelude::*;
use std::f64::consts::{FRAC_PI_2, TAU};

use serde_json::Value;
use solidcore_record::Vec3;
use solidcraft_derive::json;
use solidcraft_geom::Mesh;
use solidcraft_kernel::{DISPLAY_ANGLE, FaceSurface, face_surface};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

const HOLES: [[f64; 2]; 4] = [[30.0, 20.0], [1500.0, 20.0], [2970.0, 980.0], [30.0, 980.0]];

/// A 3000 x 1000 x 2 sheet with bend radius 1, four holes of diameter 4 and a 40 mm flange on
/// each long side.
fn large_sheet() -> Session {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "AL2", "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "1 mm", "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [3000, 1000]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Holes"}));
    for c in HOLES {
        run(&mut s, "sketch.circle.center", json!({"center": c, "diameter": 4}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Holes", "distance": 10, "through_all": true, "operation": "cut"}));
    run(&mut s, "sheet.flange", json!({"edges": [[1500, 0, 2], [1500, 1000, 2]], "height": 40}));
    s
}

/// The widest angle between neighbouring lines of vertices around a cylinder face, and how
/// many such steps the face has.
fn steps_around(m: &Mesh, face: usize, origin: Vec3, axis: Vec3) -> (usize, f64) {
    let u = axis.any_perp();
    let v = axis.cross(u);
    let mut a: Vec<f64> = m
        .triangles
        .iter()
        .zip(&m.tri_face)
        .filter(|(_, f)| **f as usize == face)
        .flat_map(|(t, _)| t.iter())
        .map(|k| m.positions[*k as usize] - origin)
        .map(|d| d.dot(v).atan2(d.dot(u)))
        .collect();
    a.sort_by(f64::total_cmp);
    a.dedup_by(|x, y| (*x - *y).abs() < 1e-7);
    // Leave out the widest gap: the part of the turn the face does not cover.
    let n = a.len();
    let mut gaps: Vec<f64> = (0..n).map(|i| (a[(i + 1) % n] - a[i]).rem_euclid(TAU)).collect();
    gaps.sort_by(f64::total_cmp);
    gaps.pop();
    (gaps.len(), gaps.last().copied().unwrap_or(0.0))
}

#[test]
fn a_large_sheet_shows_its_small_bends_and_holes_round() {
    let s = large_sheet();
    let st = s.world_state().unwrap();
    let b = &st.bodies[0];
    let m = b.mesh();
    assert!(b.body.size() * 1e-3 > 3.0, "the chord tolerance is more than any radius here");
    let (mut bends, mut walls) = (0, 0);
    for face in 0..b.body.face_count() {
        let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(&b.body, face) else { continue };
        let (steps, widest) = steps_around(&m, face, origin, *axis);
        assert!(widest <= DISPLAY_ANGLE * 1.001, "radius {radius}: a facet spans {} degrees", widest.to_degrees());
        if (radius - 2.0).abs() < 1e-6 {
            // Half of a hole's wall.
            walls += 1;
            assert!(steps >= (TAU / 2.0 / DISPLAY_ANGLE).ceil() as usize, "{steps} facets around half a hole");
        } else {
            // A bend's inner (1 mm) or outer (3 mm) side: a quarter turn.
            bends += 1;
            assert!((radius - 1.0).abs() < 1e-6 || (radius - 3.0).abs() < 1e-6, "radius {radius}");
            assert!(steps >= (FRAC_PI_2 / DISPLAY_ANGLE).ceil() as usize, "radius {radius}: {steps} facets across the bend");
        }
    }
    assert_eq!((bends, walls), (4, 8));
    // The edges the viewport draws: every hole's rim is round, on both sides of the sheet.
    for [x, y] in HOLES {
        for z in [0.0, 2.0] {
            let on = |p: &Vec3| (p.z - z).abs() < 1e-6 && ((p.x - x).hypot(p.y - y) - 2.0).abs() < 1e-6;
            let rim: Vec<&Vec<Vec3>> = m.edges.iter().filter(|e| e.iter().all(on)).collect();
            let segments: usize = rim.iter().map(|e| e.len() - 1).sum();
            assert!(segments >= (TAU / DISPLAY_ANGLE).ceil() as usize, "{segments} segments around the rim at {x}, {y}, {z}");
            let widest = rim.iter().flat_map(|e| e.windows(2)).map(|w| 2.0 * (w[0].dist(w[1]) / 4.0).asin()).fold(0.0, f64::max);
            assert!(widest <= DISPLAY_ANGLE * 1.001, "a rim segment spans {} degrees", widest.to_degrees());
        }
    }
    // And the scene the renderers take draws those same polylines.
    let scene = crate::view::scene(&s, &crate::view::home_camera(&s).unwrap()).unwrap();
    let drawn: usize =
        scene.lines.iter().filter(|l| l.points.iter().all(|p| ((p.x - 30.0).hypot(p.y - 20.0) - 2.0).abs() < 1e-6)).map(|l| l.points.len() - 1).sum();
    assert!(drawn >= 2 * (TAU / DISPLAY_ANGLE).ceil() as usize, "{drawn} rim segments in the scene");
}

#[test]
fn what_reads_the_display_mesh_of_a_large_sheet_answers_as_before() {
    let s = large_sheet();
    let st = s.world_state().unwrap();
    let b = &st.bodies[0];
    let m = b.mesh();
    let coarse = b.body.mesh(&solidcraft_kernel::MeshTolerance::chord((b.body.size() * 1e-3).max(1e-3))).unwrap();
    // Bounds: the sheet's box is set by flat faces, so the rounder bends move nothing.
    let (now, before) = (m.bounds(), coarse.bounds());
    assert!(now.min.dist(before.min) < 1e-9 && now.max.dist(before.max) < 1e-9, "{now:?} {before:?}");
    let exact = solidcraft_kernel::measure(&b.body).unwrap().bbox;
    assert!(now.min.dist(exact.min) < 1e-6 && now.max.dist(exact.max) < 1e-6, "{now:?} {exact:?}");
    // The cost: the sheet takes 2212 triangles against the chord mesh's 92 when measured, a factor of
    // 24; what grows is the number of round faces and the facets across each, not the size of the body.
    assert!(
        m.triangles.len() <= 30 * coarse.triangles.len() && m.triangles.len() < 4000,
        "{} triangles, {} at the chord tolerance",
        m.triangles.len(),
        coarse.triangles.len()
    );
    // The same faces and edges, in the same order, between the same faces, with the same ends.
    assert_eq!(m.edge_faces, coarse.edge_faces);
    assert_eq!(m.tri_face.iter().max(), coarse.tri_face.iter().max());
    assert_eq!(m.edges.len(), coarse.edges.len());
    for (fine, rough) in m.edges.iter().zip(&coarse.edges) {
        assert!(fine[0].dist(rough[0]) < 1e-9 && fine[fine.len() - 1].dist(rough[rough.len() - 1]) < 1e-9);
    }
    // Picks: a point on a round face (on the true cylinder, which a flat strip across a bend
    // misses by up to 0.9 mm) is found on that face, as is one in the middle of a flat face.
    let mut round = 0;
    for face in 0..b.body.face_count() {
        let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(&b.body, face) else { continue };
        let corners: Vec<Vec3> =
            m.triangles.iter().zip(&m.tri_face).filter(|(_, f)| **f as usize == face).flat_map(|(t, _)| t.map(|k| m.positions[k as usize])).collect();
        let middle = corners.iter().fold(Vec3::ZERO, |a, p| a + *p) / corners.len() as f64;
        // The middle of the face's corners, pushed out onto the cylinder.
        let along = origin + axis * (middle - origin).dot(axis);
        let p = along + (middle - along).normalized().unwrap() * radius;
        assert_eq!(solidcraft_doc::appearance::face_index_at(b, p), Some(face), "radius {radius} at {p:?}");
        round += 1;
    }
    assert_eq!(round, 12);
    let top = solidcraft_doc::appearance::face_index_at(b, Vec3::new(1500.0, 500.0, 2.0)).unwrap();
    assert!(matches!(face_surface(&b.body, top), Some(FaceSurface::Plane { normal, .. }) if normal.dist(Vec3::Z) < 1e-9));
    // Inside and outside: in the sheet, in a flange's wall, in a hole and above the sheet.
    assert!(m.contains(Vec3::new(1500.0, 500.0, 1.0)) && m.contains(Vec3::new(1500.0, now.min.y + 1.0, now.max.z - 10.0)));
    assert!(!m.contains(Vec3::new(30.0, 20.0, 1.0)) && !m.contains(Vec3::new(1500.0, 500.0, 3.0)));
}

/// #2662: both periodic seams of a translated torus must survive tessellation.
/// Check the exported binary STL's positions, winding and paired triangle sides.
#[test]
fn a_torus_exports_a_closed_oriented_mesh_at_both_seams() {
    use std::collections::BTreeMap;
    let mut s = Session::default();
    run(&mut s, "solid.torus", json!({"major":20,"minor":2,"center":[100,-40,30],"body_name":"Ring"}));
    let path = std::env::temp_dir().join(format!("solidcraft-torus-seams-{}.stl", std::process::id()));
    run(&mut s, "file.export", json!({"path":path.to_string_lossy()}));
    let bytes = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    let count = u32::from_le_bytes(bytes[80..84].try_into().unwrap()) as usize;
    assert!(count > 0);
    assert_eq!(bytes.len(), 84 + count * 50);
    let mut edges = BTreeMap::<([u32; 3], [u32; 3]), (usize, i32)>::new();
    // Use the existing analytic surface and mesh measurement APIs on the raw STL
    // coordinates. Do not import through mesh_body: it can repair the winding.
    let surface = FaceSurface::Torus { center: Vec3::new(100.0, -40.0, 30.0), axis: solidcraft_geom::UnitVec3::Z, major: 20.0, minor: 2.0 };
    let mut mesh = Mesh::default();
    let mut facet = Mesh { positions: vec![Vec3::ZERO; 3], triangles: vec![[0, 1, 2]], ..Mesh::default() };
    for tri in bytes[84..].as_chunks::<50>().0 {
        let mut points = [Vec3::ZERO; 3];
        let mut keys = [[0u32; 3]; 3];
        for i in 0..3 {
            let xyz: [f32; 3] = std::array::from_fn(|j| {
                let offset = 12 + 12 * i + 4 * j;
                f32::from_le_bytes(tri[offset..offset + 4].try_into().unwrap())
            });
            keys[i] = xyz.map(|x| if x == 0.0 { 0 } else { x.to_bits() });
            let p = Vec3::new(xyz[0] as f64, xyz[1] as f64, xyz[2] as f64);
            points[i] = p;
            let nearest = surface.nearest(p).expect("nearest torus point");
            assert!(solidcraft_kernel::points::points_meet(p.into(), nearest.into(), 1e-5).unwrap(), "{p:?}");
        }
        facet.positions.copy_from_slice(&points);
        assert!(facet.measure().area > 0.0, "{points:?}");
        let base = u32::try_from(mesh.positions.len()).unwrap();
        mesh.positions.extend(points);
        mesh.triangles.push([base, base + 1, base + 2]);
        for i in 0..3 {
            let (a, b) = (keys[i], keys[(i + 1) % 3]);
            assert_ne!(a, b);
            let (key, sign) = if a < b { ((a, b), 1) } else { ((b, a), -1) };
            let entry = edges.entry(key).or_default();
            entry.0 += 1;
            entry.1 += sign;
        }
    }
    assert!(edges.values().all(|&edge| edge == (2, 0)), "every triangle side has one oppositely oriented neighbour");
    // Independent analytic volume 2π²Rr², with R = 20 and r = 2 mm.
    let expected = 1579.1367041742972;
    let volume = mesh.measure().volume;
    assert!((volume - expected).abs() < 0.01 * expected, "{volume} vs {expected}");
}

#[test]
fn a_small_round_on_a_large_part_is_not_reported_as_a_chord() {
    // #25524: the R 1 quarter circles of a 190 mm box came out as one straight segment.
    let mut s = crate::Session::default();
    s.execute("solid.box", &solidcraft_derive::json!({"length": 190, "width": 100, "height": 20})).expect("box");
    s.execute("solid.fillet", &solidcraft_derive::json!({"edges": [[190, 100, 10]], "radius": 1})).expect("fillet");
    let edges = s.execute("model.edges", &solidcraft_derive::json!({"body": "Body1"})).expect("edges");
    let arcs: Vec<f64> = edges["edges"].as_array().into_iter().flatten().filter_map(|e| e["length"].as_f64()).filter(|l| *l < 2.0).collect();
    assert_eq!(arcs.len(), 2, "{edges}");
    for length in arcs {
        assert!((length - std::f64::consts::FRAC_PI_2).abs() < 0.01, "{length}");
    }
}
