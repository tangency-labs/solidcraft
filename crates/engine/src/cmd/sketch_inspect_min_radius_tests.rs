//! `inspect.minimum_radius` with nothing picked measures every face of a body in one pass over
//! its mesh (#28127). These tests hold it to the scan of the whole mesh for each face that it
//! replaces: the same radius, the same place and the same choice between equal radii, bit for bit.
//! The bench prints the triangles read before and after:
//! `cargo test -p solidcraft-engine --lib cmd::sketch_inspect::min_radius_tests -- --ignored --nocapture`.

use std::cell::Cell;
use std::time::Instant;

use cad_values::Vec3;
use serde_json::json;
use solidcraft_geom::Mesh;
use solidcraft_geom::prelude::*;

use super::{TRIANGLES_READ, face_min_radius, listed_radii};
use crate::Session;

thread_local! {
    /// Triangles the old scan below has read on this thread.
    static OLD_TRIANGLES_READ: Cell<u64> = const { Cell::new(0) };
}

/// The old `face_min_radius`, as it was before #28127: a scan of the whole mesh for one face.
fn old_face_min_radius(m: &Mesh, face: u32) -> Option<(f64, Vec3)> {
    let mut best: Option<(f64, Vec3)> = None;
    for (ti, t) in m.triangles.iter().enumerate() {
        OLD_TRIANGLES_READ.with(|n| n.set(n.get() + 1));
        if m.tri_face.get(ti) != Some(&face) {
            continue;
        }
        for k in 0..3 {
            let (i, j) = (t[k] as usize, t[(k + 1) % 3] as usize);
            let (Some(pi), Some(pj), Some(ni), Some(nj)) = (m.positions.get(i), m.positions.get(j), m.normals.get(i), m.normals.get(j)) else {
                continue;
            };
            let d = *pj - *pi;
            let dd = d.dot(d);
            if dd < 1e-18 {
                continue;
            }
            let kappa = ((*nj - *ni).dot(d) / dd).abs();
            if kappa > 1e-6 && best.is_none_or(|b| 1.0 / kappa < b.0) {
                best = Some((1.0 / kappa, (*pi + *pj) * 0.5));
            }
        }
    }
    best
}

/// The faces `minimum_radius` measures on a body with nothing picked.
fn face_count(m: &Mesh) -> u32 {
    m.tri_face.iter().copied().max().map(|x| x + 1).unwrap_or(0).min(100_000)
}

/// The old every-face loop of `minimum_radius` on one body's mesh: one scan a face.
fn old_every_face(m: &Mesh) -> Vec<Option<(f64, Vec3)>> {
    (0..face_count(m)).map(|f| old_face_min_radius(m, f)).collect()
}

/// The every-face call `minimum_radius` makes now on one body's mesh.
fn new_every_face(m: &Mesh) -> Vec<Option<(f64, Vec3)>> {
    face_min_radius(m, 0, face_count(m))
}

/// A face's result as bits, so `-0.0`, NaN and the last bit all count.
fn bits(r: Option<(f64, Vec3)>) -> Option<[u64; 4]> {
    r.map(|(k, p)| [k.to_bits(), p.x.to_bits(), p.y.to_bits(), p.z.to_bits()])
}

fn all_bits(r: &[Option<(f64, Vec3)>]) -> Vec<Option<[u64; 4]>> {
    r.iter().copied().map(bits).collect()
}

/// The next of a seeded sequence (splitmix64).
fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// A whole number below `n` (`n` > 0).
fn below(state: &mut u64, n: u64) -> u64 {
    splitmix(state) % n
}

/// A coordinate: mostly on a coarse grid (so edges repeat, collapse and tie on their radius),
/// otherwise anywhere in ±10; with `hostile`, now and then NaN, ±inf, ±1e300 or -0.0.
fn coordinate(state: &mut u64, hostile: bool) -> f64 {
    if hostile && below(state, 20) == 0 {
        return [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300, -0.0][below(state, 6) as usize];
    }
    if below(state, 2) == 0 {
        return below(state, 3) as f64 - 1.0;
    }
    (splitmix(state) >> 11) as f64 / (1u64 << 53) as f64 * 20.0 - 10.0
}

fn point(state: &mut u64, hostile: bool) -> Vec3 {
    Vec3::new(coordinate(state, hostile), coordinate(state, hostile), coordinate(state, hostile))
}

/// A random mesh of `faces` faces. With `hostile`, some vertices have no normal, some triangle
/// corners name no vertex, values are not finite, and `tri_face` is shorter or longer than
/// `triangles`.
fn random_mesh(seed: u64, vertices: u64, triangles: u64, faces: u32, hostile: bool) -> Mesh {
    let mut state = seed;
    let positions: Vec<Vec3> = (0..vertices).map(|_| point(&mut state, hostile)).collect();
    let normal_count = if hostile { vertices.saturating_sub(below(&mut state, 3)) } else { vertices };
    let normals: Vec<Vec3> = (0..normal_count).map(|_| point(&mut state, hostile)).collect();
    let corner = |state: &mut u64| {
        let past = if hostile { 2 } else { 0 };
        below(state, vertices + past) as u32
    };
    let triangles: Vec<[u32; 3]> = (0..triangles).map(|_| [corner(&mut state), corner(&mut state), corner(&mut state)]).collect();
    let mut tri_face: Vec<u32> = (0..triangles.len()).map(|_| below(&mut state, u64::from(faces)) as u32).collect();
    if hostile {
        match below(&mut state, 3) {
            0 => tri_face.truncate(tri_face.len().saturating_sub(5)),
            1 => tri_face.extend([faces + 3, 0, faces + 1]),
            _ => {}
        }
    }
    Mesh { positions, normals, triangles, tri_face, ..Default::default() }
}

/// Every face of random meshes, plain and hostile, gives the old scan's result bit for bit.
#[test]
fn every_face_matches_the_old_scan_on_random_meshes() {
    for seed in 0..300u64 {
        let hostile = seed % 3 == 0;
        let mut state = seed;
        let (vertices, triangles, faces) = (1 + below(&mut state, 40), below(&mut state, 120), 1 + below(&mut state, 25) as u32);
        let m = random_mesh(seed, vertices, triangles, faces, hostile);
        let (old, new) = (old_every_face(&m), new_every_face(&m));
        assert_eq!(old.len(), new.len(), "seed {seed}");
        assert_eq!(all_bits(&old), all_bits(&new), "seed {seed}");
    }
}

/// One picked face, any face id (one no triangle has, the largest), gives the old scan's result.
#[test]
fn one_picked_face_matches_the_old_scan() {
    for seed in 1000..1200u64 {
        let m = random_mesh(seed, 30, 80, 12, seed % 2 == 0);
        for face in (0..15).chain([99_999, 100_000, u32::MAX - 1, u32::MAX]) {
            let new = face_min_radius(&m, face, 1);
            assert_eq!(new.len(), 1);
            assert_eq!(bits(new[0]), bits(old_face_min_radius(&m, face)), "seed {seed}, face {face}");
        }
    }
}

/// A run of faces that does not start at 0 gives each face the old scan's result.
#[test]
fn a_run_of_faces_from_any_first_matches_the_old_scan() {
    for seed in 2000..2100u64 {
        let m = random_mesh(seed, 25, 60, 10, seed % 2 == 1);
        for (first, count) in [(0, 0), (3, 4), (9, 5), (12, 3), (u32::MAX, 1), (u32::MAX - 2, 3)] {
            let old: Vec<Option<(f64, Vec3)>> = (0..count).map(|i| old_face_min_radius(&m, first + i)).collect();
            assert_eq!(all_bits(&face_min_radius(&m, first, count)), all_bits(&old), "seed {seed}, faces {first} + {count}");
        }
    }
}

/// No triangles, no faces: nothing to measure, as before.
#[test]
fn an_empty_mesh_has_no_faces() {
    let m = Mesh::default();
    assert!(new_every_face(&m).is_empty());
    assert!(old_every_face(&m).is_empty());
    assert_eq!(face_min_radius(&m, 0, 1), vec![None]);
    assert_eq!(old_face_min_radius(&m, 0), None);
}

/// Two triangles of one face with the same radius: the first one's place is kept, before and
/// after; the same triangle again on a second face gives that face its radius too; a face whose
/// triangles do not bend (or collapse) has no radius.
#[test]
fn equal_radii_keep_the_first_place() {
    let p = |x: f64, y: f64| Vec3::new(x, y, 0.0);
    let up = Vec3::new(0.0, 0.0, 1.0);
    let positions = vec![p(0.0, 0.0), p(1.0, 0.0), p(0.0, 1.0), p(5.0, 0.0), p(6.0, 0.0), p(5.0, 1.0), p(9.0, 9.0)];
    // The normals turn by 1 along x over a length of 1: radius 1 on the triangles' x sides.
    let normals = vec![up, up + Vec3::new(1.0, 0.0, 0.0), up, up, up + Vec3::new(1.0, 0.0, 0.0), up, up];
    let triangles = vec![[0, 1, 2], [3, 4, 5], [0, 1, 2], [6, 6, 6], [2, 0, 6]];
    let tri_face = vec![0, 0, 1, 1, 2];
    let m = Mesh { positions, normals, triangles, tri_face, ..Default::default() };
    let new = new_every_face(&m);
    assert_eq!(all_bits(&new), all_bits(&old_every_face(&m)));
    // Face 0: the first triangle's x side, not the second's (the same radius, further on).
    assert_eq!(new[0], Some((1.0, p(0.5, 0.0))));
    assert_eq!(new[1], Some((1.0, p(0.5, 0.0))));
    // Face 2: no side whose normals turn, and one collapsed triangle on face 1 changed nothing.
    assert_eq!(new[2], None);
}

/// Non-finite and huge values give the old results: NaN radii are never kept, infinite ones are.
#[test]
fn non_finite_values_match_the_old_scan() {
    let v = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
    let positions = vec![v(0.0, 0.0, 0.0), v(f64::NAN, 0.0, 0.0), v(f64::INFINITY, 1.0, 0.0), v(1e300, -1e300, 0.0), v(-0.0, 1e-200, 0.0)];
    let normals = vec![v(0.0, 0.0, 1.0), v(1.0, f64::NAN, 1.0), v(f64::NEG_INFINITY, 0.0, 1.0), v(1e300, 0.0, 1.0), v(-0.0, 0.0, 1.0)];
    let triangles = vec![[0, 1, 2], [0, 3, 4], [2, 3, 4], [4, 0, 3], [1, 1, 1], [0, 4, 2]];
    for tri_face in [vec![0, 1, 2, 0, 1, 2], vec![2, 2, 2, 2, 2, 2], vec![0, 1], vec![5, 4, 3, 2, 1, 0, 7]] {
        let m = Mesh { positions: positions.clone(), normals: normals.clone(), triangles: triangles.clone(), tri_face, ..Default::default() };
        assert_eq!(all_bits(&new_every_face(&m)), all_bits(&old_every_face(&m)), "{:?}", m.tri_face);
    }
}

/// Face ids past the 100 000 faces measured are left out, as before: the result stops at the
/// cap, whatever larger ids the triangles carry.
#[test]
fn faces_past_the_cap_are_left_out() {
    let mut m = random_mesh(7, 20, 40, 5, false);
    m.tri_face[3] = 100_000;
    m.tri_face[11] = 150_000;
    m.tri_face[20] = 99_999;
    let (old, new) = (old_every_face(&m), new_every_face(&m));
    assert_eq!(new.len(), 100_000);
    assert_eq!(all_bits(&old), all_bits(&new));
}

/// Every face of a mesh reads each triangle once, where the old scan read every triangle once a
/// face: `faces` times as many. This fails on the old code, whose counter rose by that much.
#[test]
fn every_face_reads_each_triangle_once() {
    let (triangles, faces) = (3000u64, 60u32);
    let mut m = random_mesh(11, 500, triangles, faces, false);
    m.tri_face = (0..triangles).map(|i| (i % u64::from(faces)) as u32).collect();
    TRIANGLES_READ.with(|n| n.set(0));
    OLD_TRIANGLES_READ.with(|n| n.set(0));
    let new = new_every_face(&m);
    let old = old_every_face(&m);
    let (after, before) = (TRIANGLES_READ.with(Cell::get), OLD_TRIANGLES_READ.with(Cell::get));
    assert_eq!(all_bits(&old), all_bits(&new));
    assert_eq!(after, triangles, "one pass over the triangles");
    assert_eq!(before, triangles * u64::from(faces), "the old scan: one pass a face");
    assert!(before >= 50 * after, "{before} before, {after} after");
}

/// A plate with a 5 × 5 grid of holes and a cylinder beside it.
fn plate_with_holes() -> Session {
    let mut s = Session::default();
    let plate = s.execute("sketch.create", &json!({"plane": "XY", "name": "Plate"})).unwrap()["sketch"].as_u64().unwrap();
    s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [100, 100]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.extrude", &json!({"sketch": plate, "distance": 6})).unwrap();
    s.execute("sketch.create", &json!({"plane": "XY", "name": "HolePts", "offset": 6})).unwrap();
    for i in 0..5 {
        for j in 0..5 {
            s.execute("sketch.point", &json!({"point": [10 + 20 * i, 10 + 20 * j]})).unwrap();
        }
    }
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.hole", &json!({"sketch": "HolePts", "diameter": 3, "name": "Holes"})).unwrap();
    s.execute("solid.cylinder", &json!({"base": [150, 0, 0], "radius": 8, "height": 10})).unwrap();
    s
}

/// The command on a real design with nothing picked: every face of its B-rep bodies from the
/// face's exact surface, and no mesh read (#32050). The holes are 3 mm across and the cylinder
/// 8 mm in radius, so each bore reads 1.5 mm, the cylinder's side 8 mm and the flat faces none.
#[test]
fn the_command_reads_each_faces_exact_radius_and_no_mesh() {
    let mut s = plate_with_holes();
    TRIANGLES_READ.with(|n| n.set(0));
    let r = s.execute("inspect.minimum_radius", &json!({})).unwrap();
    assert_eq!(TRIANGLES_READ.with(Cell::get), 0, "no display mesh is read");
    let radii: Vec<f64> = r["items"].as_array().unwrap().iter().filter_map(|i| i["min_radius"].as_f64()).collect();
    let near = |x: f64, want: f64| (x - want).abs() < 1e-9;
    assert!(radii.iter().all(|x| near(*x, 1.5) || near(*x, 8.0)), "only the bores and the cylinder bend: {radii:?}");
    assert!(radii.iter().filter(|x| near(**x, 1.5)).count() >= 25, "each of the 25 bores: {radii:?}");
    assert!(radii.iter().any(|x| near(*x, 8.0)), "the cylinder's side: {radii:?}");
    assert!(r["min_radius"].as_f64().is_some_and(|x| near(x, 1.5)), "{r}");
}

/// The side of a closed fit-point spline extruded 20 mm reads the same smallest radius as its
/// top edge, the profile curve's own (#32050): the face's exact surface, not its display mesh,
/// which read 3.9 % too large.
#[test]
fn a_spline_faces_radius_is_its_profiles() {
    let mut s = Session::default();
    s.execute("sketch.create", &json!({"plane": "XY", "name": "nC"})).unwrap();
    s.execute("sketch.spline.fit_point", &json!({"points": [[60, 0], [70, 8], [80, 0], [70, -8]], "periodic": true})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.extrude", &json!({"sketch": "nC", "distance": 20, "body_name": "Px", "name": "Px"})).unwrap();
    let face = s.execute("inspect.minimum_radius", &json!({"faces": [[70, -8, 10]]})).unwrap();
    let edge = s.execute("inspect.minimum_radius", &json!({"edges": [[70, -8, 20]]})).unwrap();
    let (f, e) = (face["min_radius"].as_f64().unwrap(), edge["min_radius"].as_f64().unwrap());
    assert!((e - 4.8).abs() < 1e-6, "the profile's exact smallest radius: {edge}");
    assert!((f - e).abs() < 1e-6, "the face reads its profile's radius: face {f}, edge {e}");
    // Where: on the profile's sharp end at x = 60 or x = 80, y = 0.
    let at = face["at"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect::<Vec<_>>();
    assert!(((at[0] - 60.0).abs() < 1e-3 || (at[0] - 80.0).abs() < 1e-3) && at[1].abs() < 1e-3, "{face}");
}

/// A round along a curved edge reads the round's radius: a blend face is read on its
/// definition, the face's exact surface, not on the net that only comes within a distance of it
/// (#32050). A rolling ball's round bends across at the ball's radius everywhere.
#[test]
fn a_rounds_radius_is_its_definitions() {
    let mut s = Session::default();
    s.execute("sketch.create", &json!({"plane": "XY", "name": "nC"})).unwrap();
    s.execute("sketch.spline.fit_point", &json!({"points": [[60, 0], [70, 8], [80, 0], [70, -8]], "periodic": true})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.extrude", &json!({"sketch": "nC", "distance": 20, "body_name": "Px", "name": "Px"})).unwrap();
    s.execute("solid.fillet", &json!({"edges": [[70, -8, 20]], "radius": 1})).unwrap();
    let r = s.execute("inspect.minimum_radius", &json!({})).unwrap();
    assert!(r["min_radius"].as_f64().is_some_and(|x| (x - 1.0).abs() < 1e-9), "{r}");
}

/// In the listing, a face whose exact reading is refused gets no radius and the faces after it
/// are still listed. Only the refused face carries a note; a flat reading has none.
#[test]
fn a_refused_face_in_the_listing_leaves_the_others_listed() {
    let readings: [Result<Option<(f64, Vec3)>, &str>; 4] =
        [Ok(Some((2.0, Vec3::ZERO))), Err("a surface the kernel cannot read"), Ok(None), Ok(Some((0.5, Vec3::new(1.0, 2.0, 3.0))))];
    let listed = listed_radii("Part", readings);
    assert_eq!(listed.len(), 4);
    assert_eq!(listed[0], (Some((2.0, Vec3::ZERO)), None));
    assert_eq!(listed[1], (None, Some("Part:face1: a surface the kernel cannot read".into())));
    assert_eq!(listed[2], (None, None), "a flat face has no refusal note");
    assert_eq!(listed[3], (Some((0.5, Vec3::new(1.0, 2.0, 3.0))), None));
}

/// A box cap is planar (both principal curvatures zero), hence has no finite radius.
/// A coarse cylinder chord joining (1.9, +/-sqrt(4 - 1.9*1.9), z) passes
/// through the pick, making the old mesh selection choose the cylinder. Refining
/// it towards the exact wall puts it 0.1 mm away, beyond the cap at 0.01 mm.
/// The exact cylinder radius is 2 mm (k = 1/2), but the nearer cap stays flat.
#[test]
fn minimum_radius_picks_exact_faces_between_display_chords() {
    let mut s = Session::default();
    s.execute("solid.cylinder", &json!({"radius": 2, "height": 4})).unwrap();
    s.execute("solid.box", &json!({"corner": [1.89, -0.01, 2.01], "length": 0.02, "width": 0.02, "height": 1})).unwrap();
    let r = s.execute("inspect.minimum_radius", &json!({"faces": [[1.9, 0, 2]]})).unwrap();
    // The box cap is 0.01 mm away, the exact cylinder wall 0.1 mm away.
    assert_eq!(r["min_radius"], serde_json::Value::Null, "{r}");
}

/// A pick 0.8 mm off a small cylinder's side still finds the side, as the mesh pick did (within
/// 1 mm), though the body's own pick tolerance (5 % of its size) is smaller.
#[test]
fn a_pick_reaches_a_millimetre_off_a_small_face() {
    let mut s = Session::default();
    s.execute("solid.cylinder", &json!({"base": [0, 0, 0], "radius": 2, "height": 4})).unwrap();
    let r = s.execute("inspect.minimum_radius", &json!({"faces": [[2.8, 0, 2]]})).unwrap();
    assert!(r["min_radius"].as_f64().is_some_and(|x| (x - 2.0).abs() < 1e-9), "{r}");
}

/// The mesh is picked on its cylinder wall at x = 2; the box starts at x = 2.5,
/// so its nearest face is 0.5 mm away. At x = 2.5 the box wins instead. Its
/// planar face has zero principal curvatures and therefore no finite radius.
#[test]
fn minimum_radius_compares_mesh_and_exact_face_distances() {
    use solidcraft_doc::{Document, FeatureKind, MeshData};

    let mut source = Session::default();
    source.execute("solid.cylinder", &json!({"radius": 2, "height": 4})).unwrap();
    let mesh = source.model.state().bodies[0].mesh();
    let positions = mesh.positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect::<Vec<_>>();
    let triangles = mesh.triangles.iter().flatten().copied().collect::<Vec<_>>();
    let corner_normals = mesh
        .triangles
        .iter()
        .flatten()
        .flat_map(|i| {
            let n = mesh.normals[*i as usize];
            [n.x, n.y, n.z]
        })
        .collect::<Vec<_>>();
    let mut doc = Document::default();
    doc.add_feature(
        FeatureKind::MeshImport {
            file: "radius-cylinder.stl".into(),
            meshes: vec![MeshData {
                name: "Mesh".into(),
                positions: positions.into(),
                triangles: triangles.into(),
                corner_normals: corner_normals.into(),
                fan_diagonals: Default::default(),
                color: None,
                placement: None,
            }],
        },
        Some("Imported mesh"),
    )
    .unwrap();
    let mut s = Session::new(doc);
    let pick = json!({"faces": [[2, 0, 2]]});
    let mesh_only = s.execute("inspect.minimum_radius", &pick).unwrap();
    assert!(mesh_only["min_radius"].as_f64().is_some(), "{mesh_only}");
    s.execute("solid.box", &json!({"corner": [2.5, -1, 1], "length": 1, "width": 2, "height": 2})).unwrap();
    let mixed = s.execute("inspect.minimum_radius", &pick).unwrap();
    assert_eq!(mixed, mesh_only, "the nearer mesh keeps its reading");
    let box_pick = s.execute("inspect.minimum_radius", &json!({"faces": [[2.5, 0, 2]]})).unwrap();
    assert_eq!(box_pick["min_radius"], serde_json::Value::Null, "{box_pick}");
}

/// Triangles read and time taken before and after on a mesh, after checking the results agree.
fn bench_row(name: &str, m: &Mesh) {
    OLD_TRIANGLES_READ.with(|n| n.set(0));
    let t = Instant::now();
    let old = old_every_face(m);
    let old_ms = t.elapsed().as_secs_f64() * 1000.0;
    TRIANGLES_READ.with(|n| n.set(0));
    let t = Instant::now();
    let new = new_every_face(m);
    let new_ms = t.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(all_bits(&old), all_bits(&new), "{name}");
    let (before, after) = (OLD_TRIANGLES_READ.with(Cell::get), TRIANGLES_READ.with(Cell::get));
    let speedup = before as f64 / after.max(1) as f64;
    println!("| {name} | {before} | {after} | {speedup:.0}× |");
    println!("|   time (ms, indicative) | {old_ms:.1} | {new_ms:.2} | {:.0}× |", old_ms / new_ms.max(1e-6));
}

/// Triangles read to measure every face, before and after (counts, the proof; times indicative).
#[test]
#[ignore = "bench: prints the counts"]
fn bench_every_face_min_radius() {
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (faces, triangles) in [(200u32, 20_000u64), (2_000, 100_000)] {
        let mut m = random_mesh(42, triangles / 2, triangles, faces, false);
        m.tri_face = (0..triangles).map(|i| (i % u64::from(faces)) as u32).collect();
        bench_row(&format!("{faces} faces, {triangles} triangles"), &m);
    }
    let s = plate_with_holes();
    let st = s.model.state();
    for b in &st.bodies {
        let m = b.mesh();
        bench_row(&format!("{} ({} faces, {} triangles)", b.name, face_count(&m), m.triangles.len()), &m);
    }
}

/// Kernel refusals are injected on real visible bodies so the reply policy is deterministic.
#[test]
fn min_radius_skips_a_failed_body_query_but_reports_it_when_no_face_wins() {
    let mut s = Session::default();
    s.execute("solid.cylinder", &json!({"radius": 2, "height": 4})).unwrap();
    s.execute("solid.cylinder", &json!({"base": [20, 0, 0], "radius": 3, "height": 4})).unwrap();
    let calls = Cell::new(0_u32);
    let query = |body: &crate::kernel::Body, at, reach| {
        let call = calls.get();
        calls.set(call + 1);
        if call.is_multiple_of(2) { Err(crate::EngineError::Other("face at point: refused".into())) } else { Ok(body.faces_within(at, reach)?) }
    };
    let read = |body: &crate::kernel::Body, face| Ok(crate::kernel::face_min_radius(body, face)?);
    let r = super::minimum_radius_with(&mut s, &json!({"faces": [[23, 0, 2]]}), query, read).unwrap();
    assert_eq!(calls.get(), 2, "both visible bodies were queried");
    // The exact surface query evaluates curvature numerically; allow 1e-12 relative round-off.
    assert!((r["items"][0]["min_radius"].as_f64().unwrap() - 3.0).abs() <= 3.0e-12, "{r}");
    let error = super::minimum_radius_with(&mut s, &json!({"faces": [[100, 0, 2]]}), query, read).unwrap_err();
    assert!(error.to_string().contains("face at point: refused"), "{error}");
}

#[test]
fn min_radius_a_refused_picked_face_keeps_the_other_picks_and_names_the_face() {
    let mut s = Session::default();
    s.execute("solid.cylinder", &json!({"radius": 2, "height": 4})).unwrap();
    s.execute("solid.cylinder", &json!({"base": [20, 0, 0], "radius": 3, "height": 4})).unwrap();
    let calls = Cell::new(0_u32);
    let r = super::minimum_radius_with(
        &mut s,
        &json!({"faces": [[2, 0, 2], [23, 0, 2]]}),
        |body, at, reach| Ok(body.faces_within(at, reach)?),
        |body, face| {
            calls.set(calls.get() + 1);
            if calls.get() == 1 {
                Err(crate::EngineError::Other("minimum radius: refused".into()))
            } else {
                Ok(crate::kernel::face_min_radius(body, face)?)
            }
        },
    )
    .unwrap();
    assert_eq!(r["items"].as_array().unwrap().len(), 2);
    assert!(r["items"][0]["min_radius"].is_null(), "{r}");
    let note = r["items"][0]["note"].as_str().unwrap();
    assert!(note.contains(":face") && note.contains("minimum radius: refused"), "{r}");
    // The exact surface query evaluates curvature numerically; allow 1e-12 relative round-off.
    assert!((r["items"][1]["min_radius"].as_f64().unwrap() - 3.0).abs() <= 3.0e-12, "{r}");
    assert!(r["items"][1].get("note").is_none(), "{r}");
    assert_eq!(r["min_radius"], r["items"][1]["min_radius"]);
    assert_eq!(r["unmeasured"], 1, "the smallest radius leaves the refused face out and says so: {r}");
}

/// A sphere reads its own radius wherever it stands. Its surface's partials vanish at its poles,
/// and the curvature worked out there was rounding noise that the search climbed into: a sphere
/// of radius 10 centred at (100, 0, 0) read 0.85, one at (0, 0, 50) read 0.15.
#[test]
fn a_sphere_reads_its_radius_wherever_it_stands() {
    for (center, radius) in [([0, 0, 0], 10), ([100, 0, 0], 10), ([0, 0, 50], 10), ([100, 100, 100], 10), ([100, 100, 100], 3)] {
        let mut s = Session::default();
        s.execute("solid.sphere", &json!({"radius": radius, "center": center})).unwrap();
        let r = s.execute("inspect.minimum_radius", &json!({})).unwrap();
        let read = r["min_radius"].as_f64().unwrap();
        assert!((read - f64::from(radius)).abs() <= f64::from(radius) * 1e-9, "sphere of radius {radius} at {center:?}: {r}");
    }
}

/// The same for a dome, a sphere cut through its centre, whose pole stays in the face's trims, and
/// for a sphere in an inch design: the radius is reported in mm.
#[test]
fn a_dome_and_an_inch_sphere_read_their_radius() {
    let mut s = Session::default();
    s.execute("solid.sphere", &json!({"radius": 10, "center": [100, 0, 50], "body_name": "Ball"})).unwrap();
    s.execute("solid.box", &json!({"length": 40, "width": 40, "height": 20, "corner": [80, -20, 30], "operation": "cut", "body": "Ball"})).unwrap();
    let r = s.execute("inspect.minimum_radius", &json!({})).unwrap();
    assert!((r["min_radius"].as_f64().unwrap() - 10.0).abs() <= 1e-8, "dome: {r}");

    let mut s = Session::default();
    s.execute("document.units", &json!({"units": "in"})).unwrap();
    s.execute("solid.sphere", &json!({"radius": 1, "center": [100, 0, 0]})).unwrap();
    let r = s.execute("inspect.minimum_radius", &json!({})).unwrap();
    assert!((r["min_radius"].as_f64().unwrap() - 25.4).abs() <= 25.4e-9, "1 in sphere: {r}");
}

/// Two bends in one profile, a control point spline of 64 unit knot spans with its points 2 mm
/// apart along x: one point 2 mm off the line bends it at `2 · 2 / 2² = 1` per mm, one 4/3 mm off
/// at 2/3 per mm, each at its own top and less everywhere else (a cubic's second derivative is
/// linear between its knots). The extruded side reads the tighter one, 1 mm, where it is (#36107):
/// a search from the sharpest of 32 even stations alone read 1.5 mm.
#[test]
fn a_face_with_two_bends_reads_the_tighter() {
    let mut s = Session::default();
    let y = |i: usize| {
        if i == 22 {
            2.0
        } else if i == 45 {
            4.0 / 3.0
        } else {
            0.0
        }
    };
    // The end points of a clamped cubic closer together keep its speed even: x = 2 u.
    let x = |i: usize| match i {
        0 => 0.0,
        1 => 2.0 / 3.0,
        65 => 128.0 - 2.0 / 3.0,
        66 => 128.0,
        i => 2.0 * (i as f64 - 1.0),
    };
    let points: Vec<[f64; 2]> = (0..67).map(|i| [x(i), y(i)]).collect();
    let sketch = s.execute("sketch.create", &json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    s.execute("sketch.spline.control_point", &json!({"points": points})).unwrap();
    s.execute("sketch.line", &json!({"points": [[128, 0], [128, -10], [0, -10], [0, 0]]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.extrude", &json!({"sketch": sketch, "distance": 20})).unwrap();
    let r = s.execute("inspect.minimum_radius", &json!({"faces": [[64, 0, 10]]})).unwrap();
    assert!(r["min_radius"].as_f64().is_some_and(|x| (x - 1.0).abs() < 1e-6), "{r}");
    // The top: two thirds of the control point's height, at its x.
    let at = r["at"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect::<Vec<_>>();
    assert!((at[0] - 42.0).abs() < 1e-3 && (at[1] - 4.0 / 3.0).abs() < 1e-3, "{r}");
}

/// The inside wall of a shelled part, 1 mm in from its spline side, reads the side's radius less
/// that 1 mm (#36576): an offset by `d` along the normal takes a radius of `r` to `r - d`, so the
/// inner wall is read against the outer one. A design builds with "Certify geometry" off, whose
/// stated bound for the wall's net a proof refuses; the reading does not depend on that bound.
#[test]
fn the_inside_wall_of_a_shelled_spline_part_reads_its_radius() {
    let mut s = Session::default();
    s.execute("sketch.create", &json!({"plane": "XY", "name": "A"})).unwrap();
    let points = json!([[0, 0], [20, 6], [40, -3], [45, 20], [20, 30], [-5, 20]]);
    s.execute("sketch.spline.fit_point", &json!({"points": points, "periodic": true})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    let whole = solidcraft_kernel::rigor::following_designs(|| {
        s.execute("solid.extrude", &json!({"distance": 10})).unwrap();
        s.execute("solid.shell", &json!({"faces": [[20, 15, 10]], "thickness": 1})).unwrap();
        s.execute("inspect.minimum_radius", &json!({})).unwrap()
    });
    let radius = |r: &serde_json::Value| r["min_radius"].as_f64().unwrap_or_else(|| panic!("no radius: {r}"));
    let outer = s.execute("inspect.minimum_radius", &json!({"faces": [[40, -3, 5]]})).unwrap();
    let inner = s.execute("inspect.minimum_radius", &json!({"faces": [[40, -2, 5]]})).unwrap();
    assert!((radius(&inner) - (radius(&outer) - 1.0)).abs() < 1e-6, "inner {inner}, outer {outer}");
    assert!((radius(&whole) - radius(&inner)).abs() < 1e-9, "the body's tightest bend is on the inner wall: {whole}");
    assert!(whole.get("unmeasured").is_none(), "every face was read: {whole}");
}
